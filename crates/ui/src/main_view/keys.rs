//! The keys of the window (`system.md` 14). Each one does what a click on the same thing does.

use super::{
    MainView,
    pages::{PAGES, same},
};
use crate::{
    Cancel, Confirm, Copy, Down, EndTask, First, Last, NextPage, Open, PageDown, PageUp,
    PreviousPage, Shut, Up, processes,
};
use gpui_kit::{
    ClipboardItem, Context, KeyDownEvent, ScrollStrategy, Window, base::LayoutDirection,
};
use tasklumen_core::model::{Page, RowRef};

/// How far Page up and Page down move, in rows.
const PAGE: isize = 10;

impl MainView {
    fn current_table(&self) -> Option<processes::Table> {
        processes::table(self.source.latest().as_deref(), &self.table, &self.texts)
    }

    /// Moves the selection by this many rows that can be selected, and keeps it in view.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        let Some(table) = self.current_table() else {
            return;
        };
        let rows: Vec<(usize, RowRef)> = table
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| row.id.map(|id| (at, id)))
            .collect();
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let now = self
            .table
            .selected
            .and_then(|selected| rows.iter().position(|(_, id)| *id == selected));
        let next = match now {
            Some(now) => now.saturating_add_signed(by).min(last),
            None if by < 0 => last,
            None => 0,
        };
        self.select(Some(rows[next].1));
        self.scroll
            .scroll_to_item(rows[next].0, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    pub(super) fn first(&mut self, _: &First, _: &mut Window, cx: &mut Context<Self>) {
        self.step(isize::MIN, cx);
    }

    pub(super) fn last(&mut self, _: &Last, _: &mut Window, cx: &mut Context<Self>) {
        self.step(isize::MAX, cx);
    }

    pub(super) fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-PAGE, cx);
    }

    pub(super) fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step(PAGE, cx);
    }

    /// The arrow to the end side: opens an app; on an open app, goes to its first process.
    pub(super) fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        if LayoutDirection::global(cx).is_rtl() {
            self.close_or_up(cx);
        } else {
            self.open_or_down(cx);
        }
    }

    /// The arrow to the start side: closes an app; on a process, goes to its app.
    pub(super) fn shut(&mut self, _: &Shut, _: &mut Window, cx: &mut Context<Self>) {
        if LayoutDirection::global(cx).is_rtl() {
            self.open_or_down(cx);
        } else {
            self.close_or_up(cx);
        }
    }

    fn open_or_down(&mut self, cx: &mut Context<Self>) {
        let Some(RowRef::App(group)) = self.table.selected.filter(|_| self.question.is_none())
        else {
            return;
        };
        if !self.table.filter.trim().is_empty() {
            return;
        }
        if self.table.open.insert(group) {
            self.demand();
            cx.notify();
        } else {
            self.step(1, cx);
        }
    }

    fn close_or_up(&mut self, cx: &mut Context<Self>) {
        match self.table.selected.filter(|_| self.question.is_none()) {
            Some(RowRef::App(group)) if self.table.open.remove(&group) => {
                self.demand();
                cx.notify();
            }
            Some(RowRef::Process(id)) => {
                let group = self
                    .source
                    .latest()
                    .and_then(|snapshot| snapshot.procs.data.value()?.get(id).map(|row| row.group));
                if let Some(group) = group {
                    self.select(Some(RowRef::App(group)));
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// Delete opens the question, it never ends a task at once (`system.md` 10.2). For a part of
    /// Windows the question warns, as from the menu.
    pub(super) fn end_task(&mut self, _: &EndTask, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.source.latest();
        let target = self
            .table
            .selected
            .and_then(|selected| processes::target(snapshot.as_deref(), selected, &self.texts));
        if let Some(target) = target {
            self.ask_before_end(target, window, cx);
        }
    }

    /// Ctrl+C: the name and the PID, as text with a tab between them.
    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.source.latest();
        let offer = self
            .table
            .selected
            .and_then(|selected| processes::offer(snapshot.as_deref(), selected, &self.texts));
        if let Some(offer) = offer {
            cx.write_to_clipboard(ClipboardItem::new_string(offer.copy));
        }
    }

    /// Enter in the question: its main button, the one that loses nothing. Before a deletion that
    /// is "Cancel".
    pub(super) fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_ask.is_some() {
            self.answer_about_history(false, window, cx);
        } else if let Some(target) = self.question.take() {
            if target.closable {
                self.ask_to_close(&target);
            }
            window.focus(&self.table_focus, cx);
            cx.notify();
        }
    }

    /// Esc closes the menu or the question, then clears the filter, then goes back from Look back. It
    /// never closes the window.
    pub(super) fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_menu(window, cx) {
        } else if self.history_ask.is_some() {
            self.answer_about_history(false, window, cx);
        } else if self.question.take().is_some() {
            window.focus(&self.table_focus, cx);
            cx.notify();
        } else if !self.table.filter.is_empty() {
            self.search
                .update(cx, |search, cx| search.clean(window, cx));
        } else {
            self.leave_look_back(window, cx);
        }
    }

    pub(super) fn next_page(&mut self, _: &NextPage, window: &mut Window, cx: &mut Context<Self>) {
        self.turn(1, window, cx);
    }

    pub(super) fn previous_page(
        &mut self,
        _: &PreviousPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.turn(-1, window, cx);
    }

    fn turn(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.question.is_some() || self.history_ask.is_some() {
            return;
        }
        // Settings stands apart at the end of the list, and comes last.
        let pages: Vec<Page> = PAGES
            .iter()
            .map(|(page, _)| *page)
            .chain([Page::Settings])
            .collect();
        let now = pages
            .iter()
            .position(|page| same(*page, self.page))
            .unwrap_or(0);
        let next = (now as isize + by).rem_euclid(pages.len() as isize) as usize;
        self.open_page(self.entry_page(pages[next]), window, cx);
    }

    /// Letters and digits typed in the table start the filter (`system.md` 10.7).
    pub(super) fn type_into_filter(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        let modifiers = keys.modifiers;
        if self.question.is_some() || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let Some(letter) = keys
            .key_char
            .as_deref()
            .filter(|text| text.chars().all(char::is_alphanumeric) && !text.is_empty())
        else {
            return;
        };
        let value = format!("{}{letter}", self.table.filter);
        self.search.update(cx, |search, cx| {
            search.set_value(value.clone(), window, cx);
            search.focus(window, cx);
        });
        self.filter(value, cx);
        cx.stop_propagation();
    }
}
