//! The windows of setup: what it is doing, what it has to ask, and what came of it.

use super::dialog::{Handler, Page, Window, show};
use crate::message::{self, Asking, Icon, Message, Task};
use crate::system::{Doing, Question};
use crate::texts::Texts;
use crate::ui::Ui;
use std::cell::Cell;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use tasklumen_ipc::win::error::Result;
use tasklumen_ipc::win::shell::open_inbox;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

/// In the language in which this user sees Windows.
pub fn texts() -> &'static Texts {
    // SAFETY: the call has no conditions.
    Texts::of(unsafe { GetUserDefaultUILanguage() })
}

/// What the work says to its window.
enum News {
    Doing(Doing),
    Ask(Asking, Sender<bool>),
    /// The last thing that the window shows.
    End(Message),
}

/// Does the work, and shows meanwhile what it is doing. The window stays until the user has read
/// the message, if there is one.
///
/// The window has a thread of its own. If it cannot be opened, the work goes on without it, and
/// then the answer to every question is no.
pub fn show_while<T>(
    texts: &'static Texts,
    task: Task,
    work: impl FnOnce(&dyn Ui) -> (T, Option<Message>),
) -> T {
    let (to_window, news) = mpsc::channel();
    thread::scope(|scope| {
        let window = move || busy(texts, task, news);
        // Without the thread there is no window, as above.
        let _ = thread::Builder::new().spawn_scoped(scope, window);
        let ui = Shown { texts, to_window };
        let (result, message) = work(&ui);
        if let Some(message) = message {
            ui.tell(News::End(message));
        }
        // Here `ui` goes, and without a message the window goes with it.
        result
    })
}

/// The end of the channel at which the work is.
struct Shown {
    texts: &'static Texts,
    to_window: Sender<News>,
}

impl Shown {
    fn tell(&self, news: News) {
        // An error means that there is no window.
        let _ = self.to_window.send(news);
    }
}

impl Ui for Shown {
    fn is_silent(&self) -> bool {
        false
    }

    fn doing(&self, what: Doing) {
        self.tell(News::Doing(what));
    }

    fn ask(&self, question: Question) -> bool {
        let (answer, answered) = mpsc::channel();
        let asking = message::question(self.texts, question);
        self.tell(News::Ask(asking, answer));
        answered.recv().unwrap_or(false)
    }
}

fn busy(texts: &'static Texts, task: Task, news: Receiver<News>) -> Result<()> {
    let page = Page {
        is_busy: true,
        ..Page::new(texts, task.name(texts), " ")
    };
    let busy = Busy {
        texts,
        news,
        is_occupied: Cell::new(false),
    };
    show(None, &page, &busy).map(drop)
}

struct Busy {
    texts: &'static Texts,
    news: Receiver<News>,
    /// A question is open, or the end has been shown.
    is_occupied: Cell<bool>,
}

impl Handler for Busy {
    fn tick(&self, window: Window) {
        // While a question is open Windows goes on calling this.
        if self.is_occupied.replace(true) {
            return;
        }
        loop {
            match self.news.try_recv() {
                Ok(News::Doing(what)) => window.set_text(message::doing(self.texts, what)),
                Ok(News::Ask(asking, answer)) => {
                    let _ = answer.send(ask(self.texts, Some(window), &asking));
                }
                Ok(News::End(message)) => {
                    let text = message.paragraphs();
                    if window.go_to(&page_of(self.texts, &message, &text)).is_err() {
                        window.close();
                    }
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    window.close();
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        self.is_occupied.set(false);
    }
}

/// Shows a message in a window of its own.
pub fn tell(texts: &'static Texts, message: &Message) -> Result<()> {
    let text = message.paragraphs();
    show(None, &page_of(texts, message, &text), &()).map(drop)
}

fn page_of<'a>(texts: &'static Texts, message: &'a Message, text: &'a str) -> Page<'a> {
    Page {
        icon: message.icon,
        details: message.details.as_deref(),
        is_wide: message.command.is_some(),
        ..Page::new(texts, &message.head, text)
    }
}

fn ask(texts: &'static Texts, owner: Option<Window>, asking: &Asking) -> bool {
    const YES: usize = 0;
    let mut buttons = vec![asking.yes.to_owned()];
    if asking.offers_task_manager {
        buttons.push(texts.open_task_manager.to_owned());
    }
    buttons.push(asking.no.to_owned());
    let page = Page {
        icon: Icon::Warning,
        buttons: &buttons,
        ..Page::new(texts, asking.head, &asking.text)
    };
    let asked = Asked {
        task_manager: asking.offers_task_manager.then_some(1),
    };
    show(owner, &page, &asked) == Ok(Some(YES))
}

struct Asked {
    /// The button that opens Windows Task Manager.
    task_manager: Option<usize>,
}

impl Handler for Asked {
    fn pressed(&self, _: Window, button: usize) -> bool {
        if Some(button) != self.task_manager {
            return true;
        }
        // This takes some seconds, and the window must not hang meanwhile.
        let _ = thread::Builder::new().spawn(|| {
            if let Ok(opened) = open_inbox() {
                opened.wait();
            }
        });
        false
    }
}
