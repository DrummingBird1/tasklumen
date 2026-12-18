//! The windows of all programs: which one is in front, and which ones do not respond.

use super::{Collect, Entry};
use crate::{
    jobs::Source,
    rounds::Turn,
    shared::Role,
    win::{
        Apartment, OrWhy,
        desktop::{Window, is_debugged},
    },
};
use std::{collections::HashMap, iter::successors, sync::Arc};
use tasklumen_core::model::{
    Collector, Row, SignalId, SignalSet, Why, WindowFlags,
    raw::{RawFront, RawHungWindow, RawTick, RawTopWindow, RawWindows},
};

pub(crate) const ENTRY: Entry = Entry {
    collector: Collector::Windows,
    role: Role::Watch,
    rows: &[Row::Windows],
    signals: SignalSet::of(&[SignalId::WinHung, SignalId::WinFocus]),
    changes: &[],
    early: false,
    on_bell: false,
    make: &|| Box::<Windows>::default(),
};

/// See [`front`].
pub(crate) const FRONT: Source = Source::part(Collector::Windows, 1);
const LIST: Source = Source::part(Collector::Windows, 2);

#[derive(Default)]
struct Windows {
    /// `None` before the first turn. It also stays if it does not work, and then no window has a
    /// name.
    com: Option<Result<Apartment, Why>>,
    /// What was found out about a window earlier.
    known: HashMap<isize, Known>,
}

#[derive(Clone, Debug)]
struct Known {
    /// The owner of the window itself. The number of a closed window can come back.
    pid: u32,
    /// For the frame of a packaged app: the app in it. A frame that is minimized does not say it.
    app: Option<u32>,
    app_id: Option<Arc<str>>,
    /// How often the name was read. Some programs give it only after the window is there.
    reads: u8,
}

/// So often the name of a window is read. After that it does not change any more.
const READS: u8 = 3;

impl Collect for Windows {
    fn collect(&mut self, turn: &Turn<'_>) {
        turn.put(RawTick {
            front: turn.run(FRONT, front),
            windows: turn.run(LIST, || self.read()),
            ..RawTick::default()
        });
    }
}

impl Windows {
    fn read(&mut self) -> Result<RawWindows, Why> {
        let named = self
            .com
            .get_or_insert_with(|| Apartment::enter().or_why())
            .is_ok();
        let own = std::process::id();
        let mut windows = RawWindows::default();
        let mut known = HashMap::new();
        for window in Window::all()? {
            let Some(pid) = window.pid().filter(|pid| *pid != own) else {
                continue;
            };
            if !window.is_shown() {
                continue;
            }
            let class = window.class();
            // A window that hangs is hidden, and a copy that belongs to Windows stands in its place.
            let (window, pid, flags, is_ghost) = if class == GHOST {
                let Some(real) = window.behind_ghost() else {
                    continue;
                };
                let Some(pid) = real.pid() else { continue };
                let minimized = window.flags().minimized;
                (
                    real,
                    pid,
                    WindowFlags {
                        minimized,
                        ..real.flags()
                    },
                    true,
                )
            } else {
                (window, pid, window.flags(), false)
            };
            let number = window.number();
            let before = self.known.remove(&number).filter(|it| it.pid == pid);
            let mut it = before.unwrap_or(Known {
                pid,
                app: None,
                app_id: None,
                reads: 0,
            });
            if named && it.reads < READS {
                it.reads = it.reads.saturating_add(1);
                it.app_id = window.app_id().map(Arc::from);
            }
            let app = if class == FRAME {
                it.app = window.app_in_frame().or(it.app);
                it.app
            } else {
                Some(pid)
            };
            if let Some(pid) = app {
                let title = window.title();
                if is_ghost || (window.is_hung() && !title.is_empty()) {
                    windows.hung.push(RawHungWindow {
                        hwnd: number,
                        pid,
                        debugged: is_debugged(pid).into(),
                        minimized: flags.minimized,
                    });
                }
                if !title.is_empty() {
                    windows.tops.push(RawTopWindow {
                        hwnd: number,
                        pid,
                        title: title.into(),
                        flags,
                        app_id: it.app_id.clone(),
                    });
                }
            }
            known.insert(number, it);
        }
        // Whoever is not in it has closed.
        self.known = known;
        Ok(windows)
    }
}

/// The copy of a window that hangs.
const GHOST: &str = "Ghost";
/// The frame around a packaged app. It belongs to Windows.
const FRAME: &str = "ApplicationFrameWindow";
/// The desktop and the taskbar.
const SHELL: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// Which app the user works with. It waits for no other program, so every thread can call it. For
/// the first snapshot the sampler does, and before a window opens the app does.
pub(crate) fn front() -> Result<RawFront, Why> {
    /// Windows can change places while somebody walks down from one to the next.
    const STEPS: usize = 64;
    let own = std::process::id();
    let Some(front) = Window::in_front() else {
        return Ok(RawFront::default());
    };
    let pid = app_of(front);
    let below = || {
        successors(front.below(), |window| window.below())
            .take(STEPS)
            .filter(|window| window.is_shown() && !window.title().is_empty())
            .find_map(|window| app_of(window).filter(|pid| *pid != own))
    };
    Ok(RawFront {
        pid,
        below: if pid == Some(own) { below() } else { None },
    })
}

/// The process behind a window. `None` for the desktop and the taskbar.
fn app_of(window: Window) -> Option<u32> {
    match window.class().as_str() {
        GHOST => window.behind_ghost()?.pid(),
        // The frame alone says nothing about the app, and whoever reads this knows that.
        FRAME => window.app_in_frame().or_else(|| window.pid()),
        class if SHELL.contains(&class) => None,
        _ => window.pid(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machines of GitHub have a desktop, but perhaps no window on it.
    #[test]
    fn the_windows_of_this_desktop_belong_to_somebody() {
        let mut windows = Windows::default();
        for _ in 0..2 {
            let now = windows.read().unwrap();
            for top in &now.tops {
                assert!(top.pid != std::process::id() && !top.title.is_empty());
                assert!(windows.known.contains_key(&top.hwnd));
            }
        }
        front().unwrap();
    }
}
