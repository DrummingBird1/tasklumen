//! What is open on the screen: windows that do not react, and the app that the user works with.

use super::{super::*, identity};
use crate::model::{
    GroupId, HungWindow, Pace, Sig, WindowFlags, WindowSample,
    raw::{RawFront, RawHungWindow, RawProc, RawProcs, RawTopWindow, RawWindows},
};
use std::time::Duration;

const TASKLUMEN: u32 = 4;
const EDITOR: u32 = 8;
const PLAYER: u32 = 12;
const START_MENU: u32 = 16;
const IMPOSTOR: u32 = 20;

/// Some programs, and everything that is read about them, once in a second.
struct Desk {
    deriver: Deriver,
    table: Timetable,
    second: u64,
    /// With the number of the process that started it, and its file.
    programs: Vec<(ProcId, u32, &'static str)>,
}

impl Desk {
    fn new() -> Self {
        let programs = [
            (TASKLUMEN, r"C:\Apps\Tasklumen\tasklumen.exe"),
            (EDITOR, r"C:\Apps\Editor\editor.exe"),
            (PLAYER, r"C:\Apps\Player\player.exe"),
            (START_MENU, r"C:\Windows\Start\StartMenuExperienceHost.exe"),
            (IMPOSTOR, r"C:\Apps\Impostor\StartMenuExperienceHost.exe"),
        ];
        let programs = programs.map(|(pid, path)| (ProcId { pid, start: 0 }, 0, path));
        let mut table = Timetable::idle(Mono(0));
        for row in [Row::Sweep, Row::Windows] {
            table.set(Mono(0), row, Pace::Every(Duration::from_secs(1)));
        }
        Self {
            deriver: Deriver::new(Facts {
                own: programs[0].0,
                session: 1,
                system_root: r"C:\Windows".into(),
                shared_folders: vec![r"C:\Apps".into()],
            }),
            table,
            second: 0,
            programs: programs.into(),
        }
    }

    /// Reads the processes, and these things about the windows.
    fn read(
        &mut self,
        windows: Option<Result<RawWindows, Why>>,
        front: Option<Result<RawFront, Why>>,
    ) -> Option<WindowSample> {
        self.second += 1;
        let at = Mono(self.second * 1000);
        let rows = self.programs.iter().map(|(id, parent_pid, path)| RawProc {
            parent_pid: *parent_pid,
            name: path.rsplit('\\').next().unwrap().into(),
            ..processes::tests::raw_proc(*id)
        });
        let procs = RawProcs {
            rows: rows.collect(),
            ..Default::default()
        };
        let identities = self.programs.iter().map(|(id, _, path)| {
            let identity = identity(Some(path));
            (*id, Arc::new(identity))
        });
        let raw = RawTick {
            filetime: at.0 * 10_000,
            procs: Some(Reading {
                at,
                data: Ok(Arc::new(procs)),
            }),
            identities: identities.collect(),
            windows: windows.map(|data| Reading { at, data }),
            front: front.map(|data| Reading { at, data }),
            ..Default::default()
        };
        let snapshot = self.deriver.tick(at, &raw, &self.table);
        snapshot.windows.get().cloned()
    }

    /// The windows with these handles do not react. Gives back their processes, and the second
    /// since when each of them has been like this.
    fn hung(&mut self, windows: &[(isize, u32)]) -> Vec<(u32, u64)> {
        let window = |(hwnd, pid): &(isize, u32)| RawHungWindow {
            hwnd: *hwnd,
            pid: *pid,
            debugged: Sig::Value(false),
            minimized: false,
        };
        let windows = RawWindows {
            tops: Vec::new(),
            hung: windows.iter().map(window).collect(),
        };
        let sample = self.read(Some(Ok(windows)), None).unwrap();
        let shown = |window: &HungWindow| (window.id.pid, window.since.0 / 1000);
        sample.hung.iter().map(shown).collect()
    }

    /// With a window of this process in front. Gives back the app with which the user works, the
    /// second in which it was last in front, and whether it is there now.
    fn front(&mut self, pid: impl Into<Option<u32>>) -> Option<(u32, u64, bool)> {
        let front = RawFront {
            pid: pid.into(),
            below: None,
        };
        self.focus(Some(Ok(front)))
    }

    fn focus(&mut self, front: Option<Result<RawFront, Why>>) -> Option<(u32, u64, bool)> {
        let focus = self
            .read(Some(Ok(RawWindows::default())), front)
            .unwrap()
            .focus?;
        Some((focus.proc.pid, focus.last_front.0 / 1000, focus.in_front))
    }

    fn end(&mut self, pid: u32) {
        self.programs.retain(|(id, ..)| id.pid != pid);
    }
}

#[test]
fn a_window_hangs_since_it_was_first_seen_like_this() {
    let mut desk = Desk::new();
    assert_eq!(desk.hung(&[(1, EDITOR)]), [(EDITOR, 1)]);
    assert_eq!(
        desk.hung(&[(2, PLAYER), (1, EDITOR)]),
        [(EDITOR, 1), (PLAYER, 2)]
    );
    // A reading that failed does not say that it works again.
    assert_eq!(desk.read(Some(Err(Why::SourceFailed)), None), None);
    assert_eq!(desk.hung(&[(1, EDITOR)]), [(EDITOR, 1)]);
    assert!(desk.hung(&[]).is_empty());
    assert_eq!(desk.hung(&[(1, EDITOR)]), [(EDITOR, 6)]);
    // The handle of a closed window can come back at another program.
    assert_eq!(desk.hung(&[(1, PLAYER)]), [(PLAYER, 7)]);
}

#[test]
fn nobody_waited_for_a_window_while_the_pc_slept() {
    let mut desk = Desk::new();
    assert_eq!(desk.hung(&[(1, EDITOR)]), [(EDITOR, 1)]);
    desk.deriver.slept();
    desk.second += 8 * 3600;
    assert_eq!(desk.hung(&[(1, EDITOR)]), [(EDITOR, 2 + 8 * 3600)]);
}

#[test]
fn a_window_goes_with_its_process() {
    let mut desk = Desk::new();
    let top = |pid| RawTopWindow {
        hwnd: 1,
        pid,
        title: "A window".into(),
        flags: WindowFlags::default(),
        app_id: None,
    };
    let windows = RawWindows {
        tops: vec![top(PLAYER), top(EDITOR)],
        hung: Vec::new(),
    };
    let pids = |sample: Option<WindowSample>| -> Vec<u32> {
        sample.unwrap().tops.iter().map(|top| top.id.pid).collect()
    };
    // The one in front stays the first one.
    assert_eq!(pids(desk.read(Some(Ok(windows)), None)), [PLAYER, EDITOR]);
    // The windows are read less often than the processes. Somebody new has the number already.
    desk.end(PLAYER);
    let young = ProcId {
        pid: PLAYER,
        start: 15_000_000,
    };
    desk.programs.push((young, 0, r"C:\Apps\Other\other.exe"));
    assert_eq!(pids(desk.read(None, None)), [EDITOR]);
}

#[test]
fn what_only_covers_an_app_does_not_take_its_place() {
    let mut desk = Desk::new();
    assert_eq!(desk.front(START_MENU), None);
    assert_eq!(desk.front(EDITOR), Some((EDITOR, 2, true)));
    for cover in [Some(TASKLUMEN), Some(START_MENU), None] {
        let focus = desk.front(cover);
        assert_eq!(focus, Some((EDITOR, 2, false)), "{cover:?}");
    }
    assert_eq!(desk.front(EDITOR), Some((EDITOR, 6, true)));
    assert_eq!(desk.front(PLAYER), Some((PLAYER, 7, true)));
    // Anybody can call a program like a part of Windows.
    assert_eq!(desk.front(IMPOSTOR), Some((IMPOSTOR, 8, true)));
}

#[test]
fn every_process_of_tasklumen_is_tasklumen() {
    let mut desk = Desk::new();
    let second = ProcId { pid: 24, start: 1 };
    desk.programs
        .push((second, TASKLUMEN, r"C:\Apps\Tasklumen\tasklumen.exe"));
    let mut group = |pid| {
        desk.front(pid);
        let windows = desk.read(Some(Ok(RawWindows::default())), None).unwrap();
        windows.focus.map(|focus| focus.group)
    };
    assert_eq!(group(24), None::<GroupId>);
    assert!(group(EDITOR).is_some());
}

#[test]
fn nobody_knows_for_long_what_the_user_means() {
    let mut desk = Desk::new();
    desk.front(EDITOR);
    desk.second = 600;
    assert_eq!(desk.front(TASKLUMEN), Some((EDITOR, 1, false)));
    assert_eq!(desk.front(TASKLUMEN), None);
    desk.front(PLAYER);
    desk.end(PLAYER);
    assert_eq!(desk.front(TASKLUMEN), None);
}

#[test]
fn the_window_below_counts_only_while_no_app_was_in_front() {
    let mut desk = Desk::new();
    let over = |below| {
        Some(Ok(RawFront {
            pid: Some(TASKLUMEN),
            below: Some(below),
        }))
    };
    assert_eq!(desk.focus(over(START_MENU)), None);
    assert_eq!(desk.focus(over(EDITOR)), Some((EDITOR, 2, false)));
    assert_eq!(desk.focus(over(PLAYER)), Some((EDITOR, 2, false)));
}

#[test]
fn without_a_reading_nothing_is_in_front() {
    let mut desk = Desk::new();
    assert_eq!(desk.front(EDITOR), Some((EDITOR, 1, true)));
    assert_eq!(
        desk.focus(Some(Err(Why::SourceFailed))),
        Some((EDITOR, 1, false))
    );
    assert_eq!(desk.front(EDITOR), Some((EDITOR, 3, true)));
    // Nobody reads it any more. It counts for three periods.
    let states = [(); 4].map(|()| desk.focus(None).map(|(_, _, in_front)| in_front));
    assert_eq!(states, [Some(true), Some(true), Some(true), Some(false)]);
}
