//! The application log of Windows: what the service and setup have done, for an administrator.
//!
//! Every signed-in user can read it. So neither a command line nor a path belongs in it.

use super::error::{Context, Result};
use super::sid::Sid;
use super::wide::Wide;
use crate::names::PRODUCT;
use crate::names::event::{Event, Level};
use std::fmt::Display;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::EventLog::{
    DeregisterEventSource, EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE, EVENTLOG_WARNING_TYPE,
    RegisterEventSourceW, ReportEventW,
};
use windows::core::PCWSTR;

/// More characters Windows does not take.
const MAX_TEXT: usize = 31_839;

#[derive(Debug)]
pub struct EventLog(HANDLE);

impl EventLog {
    pub fn open() -> Result<Self> {
        let source = Wide::new(PRODUCT)?;
        // SAFETY: the name ends with a 0. Null stands for this PC.
        let log = unsafe { RegisterEventSourceW(PCWSTR::null(), source.pcwstr()) };
        log.context("open the event log").map(Self)
    }

    /// Writes one line for each pair: our name for something, and its value. The value may come
    /// from outside, such as the name of a program. `user` is the one who caused it.
    pub fn write(
        &self,
        event: Event,
        lines: &[(&str, &dyn Display)],
        user: Option<&Sid>,
    ) -> Result<()> {
        let kind = match event.level() {
            Level::Information => EVENTLOG_INFORMATION_TYPE,
            Level::Warning => EVENTLOG_WARNING_TYPE,
            Level::Error => EVENTLOG_ERROR_TYPE,
        };
        let text = Wide::new(text(lines))?;
        // SAFETY: the log is open. The text ends with a 0 and outlives the call, and so does the
        // user. There is no other data.
        unsafe {
            ReportEventW(
                self.0,
                kind,
                0,
                event as u32,
                user.map(Sid::psid),
                0,
                Some(&[text.pcwstr()]),
                None,
            )
        }
        .context("write to the event log")
    }
}

impl Drop for EventLog {
    fn drop(&mut self) {
        // SAFETY: the log is ours alone and is closed only here.
        let _ = unsafe { DeregisterEventSource(self.0) };
    }
}

// SAFETY: the handle is a number for the whole process, and each of these functions may be called
// from any thread.
unsafe impl Send for EventLog {}
// SAFETY: as above, also for calls at the same time.
unsafe impl Sync for EventLog {}

fn text(lines: &[(&str, &dyn Display)]) -> String {
    let mut text = String::new();
    let mut length = 0_usize;
    for (name, value) in lines {
        let value = value.to_string();
        let plain = name.chars().chain(": ".chars());
        let line = plain
            .map(|unit| (unit, false))
            .chain(value.chars().map(|unit| (unit, is_special(unit))))
            .chain("\r\n".chars().map(|unit| (unit, false)));
        for (unit, special) in line {
            let before = text.len();
            if special {
                text.extend(unit.escape_unicode());
            } else {
                text.push(unit);
            }
            let added = text.get(before..).unwrap_or_default();
            length = length.saturating_add(added.encode_utf16().count());
            if length > MAX_TEXT.saturating_sub(1) {
                text.truncate(before);
                text.push('…');
                return text;
            }
        }
    }
    text
}

/// What a reader does not see, or could take for something else: the end of a line, a change of
/// the direction of writing, or a place where Windows puts in a text of its own (`%1`).
fn is_special(unit: char) -> bool {
    unit.is_control()
        || matches!(unit,
            '%' | '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{event, registry};
    use crate::win::folders;
    use crate::win::registry::{Hive, Lasting, Registry, Value};
    use crate::win::testing;
    use crate::win::wide::from_units;
    use std::process::Command;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::Diagnostics::Debug::{
        FORMAT_MESSAGE_FROM_HMODULE, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
    };
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
    };
    use windows::core::PWSTR;

    const ALL: [Event; 8] = [
        Event::Grant,
        Event::GrantEnded,
        Event::GrantRefused,
        Event::Action,
        Event::ActionRefused,
        Event::Protocol,
        Event::Degraded,
        Event::Failed,
    ];

    #[test]
    fn a_name_from_outside_cannot_pretend_anything() {
        let name = "a.exe\r\nresult: ok\u{202e}exe.%1 שלום";
        let found = text(&[("target", &name), ("result", &5)]);
        let expected = concat!(
            r"target: a.exe\u{d}\u{a}result: ok\u{202e}exe.\u{25}1 שלום",
            "\r\nresult: 5\r\n"
        );
        assert_eq!(found, expected);
    }

    #[test]
    fn a_long_text_is_cut_and_shows_it() {
        for (unit, size) in [("a", 1), ("\u{1f980}", 2)] {
            let found = text(&[("n", &unit.repeat(40_000)), ("lost", &1)]);
            let length = found.encode_utf16().count();
            assert!((MAX_TEXT - size..=MAX_TEXT).contains(&length), "{length}");
            assert!(found.ends_with('…'));
        }
    }

    #[test]
    fn windows_has_a_text_for_each_of_our_events() {
        assert!(event::MESSAGE_FILE.ends_with(r"\System32\EventCreate.exe"));
        let file = Wide::new(folders::system32().unwrap().join("EventCreate.exe")).unwrap();
        let how = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
        // SAFETY: the path ends with a 0. Nothing of the file runs, it is only data.
        let library = unsafe { LoadLibraryExW(file.pcwstr(), None, how) }.unwrap();
        for event in ALL {
            let mut text = [0_u16; 64];
            // SAFETY: the file is open, and Windows may write as many characters as the buffer
            // has.
            let length = unsafe {
                FormatMessageW(
                    FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS,
                    Some(library.0),
                    event as u32,
                    0,
                    PWSTR(text.as_mut_ptr()),
                    text.len() as u32,
                    None,
                )
            };
            assert_ne!(length, 0, "{event:?}");
            let text = from_units(&text).into_string().unwrap();
            assert_eq!(text.trim_end(), "%1", "{event:?}");
        }
        // SAFETY: the file was opened above and is not used any more.
        unsafe { FreeLibrary(library) }.unwrap();
    }

    #[test]
    #[ignore = "changes the PC"]
    fn an_administrator_can_read_what_happened() {
        testing::only_on_a_disposable_machine();
        let machine = Hive::machine();
        let file = Value {
            kind: windows::Win32::System::Registry::REG_EXPAND_SZ.0,
            ..Value::from_text(event::MESSAGE_FILE)
        };
        machine
            .create_key(registry::EVENT_SOURCE, Lasting::Always)
            .unwrap();
        machine
            .write(registry::EVENT_SOURCE, registry::EVENT_MESSAGE_FILE, &file)
            .unwrap();
        let user = Sid::SYSTEM;
        let mark = crate::hex::encode(&crate::win::random::bytes::<8>().unwrap());
        EventLog::open()
            .unwrap()
            .write(Event::Grant, &[("requester", &user), ("mark", &mark)], None)
            .unwrap();
        let query = format!(
            "/q:*[System[Provider[@Name='{PRODUCT}'] and (EventID={})]]",
            Event::Grant as u32
        );
        let found = Command::new(folders::system32().unwrap().join("wevtutil.exe"))
            .args(["qe", "Application", &query, "/c:1", "/rd:true", "/f:text"])
            .output()
            .unwrap();
        let found = String::from_utf8_lossy(&found.stdout).into_owned();
        assert!(found.contains("requester: S-1-5-18"), "{found}");
        assert!(found.contains(&format!("mark: {mark}")), "{found}");
    }
}
