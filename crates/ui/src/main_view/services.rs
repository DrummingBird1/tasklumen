//! The page Services (`system-pages.md` 2.5): a title about the selection, the commands, the head and
//! one row for each service.

use super::{
    MainView,
    pages::{M, button},
};
use crate::{
    services::{self, Cell, Columns, List, Row},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Window,
    component::{h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, uniform_list,
};
use std::rc::Rc;
use tasklumen_core::model::Snapshot;

/// The width of the list of pages, the end margin and a row (`system.md` 5.4, 10.5).
const PAGES: f32 = 184.;
const R: f32 = 40.;
const ROW: f32 = 32.;
/// Between two columns of words.
const GAP: f32 = 20.;

fn words(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

/// A cell of words, cut with "…" if it is too long; a dash has its reason as tooltip.
fn cell(
    id: &'static str,
    cell: &Cell,
    role: TypeRole,
    explains: bool,
    palette: &Palette,
) -> AnyElement {
    let face = words(role)
        .id(id)
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(if explains || cell.why.is_some() {
            palette.ink_2
        } else {
            palette.ink
        })
        .child(cell.text.clone());
    match &cell.why {
        Some(why) => {
            let why = why.clone();
            face.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
                .into_any_element()
        }
        None => face.into_any_element(),
    }
}

impl MainView {
    pub(super) fn services_page(
        &self,
        snapshot: Option<&Snapshot>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::get();
        let (title, small, body, value) = (
            tokens.role("title"),
            tokens.role("small"),
            tokens.role("body"),
            tokens.role("value"),
        );
        let list = services::list(snapshot, self.service.as_deref(), &self.texts);
        let (heading, count, rows) = match list {
            List::Reading(heading) => (heading, None, Vec::new()),
            List::Failed { title, text } => {
                return v_flex()
                    .size_full()
                    .pl(px(M))
                    .pr(px(R))
                    .pt(px(24.))
                    .child(words(title_role()).child(title))
                    .child(
                        words(body)
                            .mt(px(12.))
                            .max_w(px(480.))
                            .text_color(palette.ink_2)
                            .child(text),
                    )
                    .into_any_element();
            }
            List::Rows { title, count, rows } => (title, Some(count), rows),
        };
        let width = f32::from(window.viewport_size().width) - PAGES - M - R;
        let columns = Columns::fit(width);
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());

        // Start, Stop and Restart need the service of Tasklumen, which is not connected yet.
        let need = word("services-need");
        let commands = h_flex()
            .w_full()
            .pl(px(M))
            .pr(px(R))
            .pt(px(12.))
            .pb(px(16.))
            .gap(px(8.))
            .children(
                [
                    ("service-start", "services-start"),
                    ("service-stop", "services-stop"),
                    ("service-restart", "services-restart"),
                ]
                .map(|(id, label)| {
                    let need = need.clone();
                    button(id, word(label), false, false, palette)
                        .tooltip(move |window, cx| Tooltip::new(need.clone()).build(window, cx))
                }),
            );

        let head = |label: String, w: Option<f32>, end: bool| {
            let face = words(small).text_color(palette.ink_2).child(label);
            let face = if end { face.text_right() } else { face };
            match w {
                Some(w) => face.w(px(w)).flex_none(),
                None => face.flex_1().min_w_0(),
            }
        };
        let heads = h_flex()
            .w_full()
            .h(px(56.))
            .pl(px(M))
            .pr(px(R))
            .items_start()
            .border_b_1()
            .border_color(palette.rule_strong)
            .child(
                v_flex()
                    .pt(px(8.))
                    .w(px(services::NAME))
                    .flex_none()
                    .when_what(!columns.what)
                    .child(
                        words(small)
                            .text_color(palette.ink_2)
                            .font_weight(small.strong)
                            .child(format!("{} ↑", word("services-name"))),
                    )
                    .child(words(value).child(count.unwrap_or_default())),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .pt(px(8.))
                    .when(columns.what, |row| {
                        row.child(head(word("services-what"), None, false).pl(px(GAP)))
                    })
                    .child(head(word("services-state"), Some(services::STATE), false).pl(px(GAP)))
                    .when(columns.starts, |row| {
                        row.child(
                            head(word("services-starts"), Some(services::STARTS), false)
                                .pl(px(GAP)),
                        )
                    })
                    .when(columns.pid, |row| {
                        row.child(head(word("services-pid"), Some(services::PID), true))
                    }),
            );

        let rows = Rc::new(rows);
        let shown = rows.clone();
        let view = cx.entity().downgrade();
        let colours = palette.clone();
        let list =
            uniform_list("services", rows.len(), move |range, _, _| {
                let palette = &colours;
                range
                    .map(|at| {
                        let row: &Row = &shown[at];
                        let key = row.key.clone();
                        let view = view.clone();
                        let mark = div()
                            .w(px(6.))
                            .h(px(12.))
                            .flex_none()
                            .rounded(px(1.))
                            .when_running(row.running, palette);
                        h_flex()
                            .id(at)
                            .w_full()
                            .h(px(ROW))
                            .pl(px(M))
                            .pr(px(R))
                            .when(row.selected, |row| row.bg(palette.raise))
                            .hover(|style| style.bg(palette.hover))
                            .child(
                                words(body)
                                    .w(px(services::NAME))
                                    .flex_none()
                                    .when_what(!columns.what)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_weight(if row.selected {
                                        body.strong
                                    } else {
                                        body.weight
                                    })
                                    .child(row.name.clone()),
                            )
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .when(columns.what, |line| {
                                        line.child(
                                            div().flex_1().min_w_0().pl(px(GAP)).child(cell(
                                                "what", &row.what, body, true, palette,
                                            )),
                                        )
                                    })
                                    .child(
                                        h_flex()
                                            .w(px(services::STATE))
                                            .flex_none()
                                            .pl(px(GAP))
                                            .gap(px(8.))
                                            .child(mark)
                                            .child(words(body).child(row.state.clone())),
                                    )
                                    .when(columns.starts, |line| {
                                        line.child(
                                            div()
                                                .w(px(services::STARTS))
                                                .flex_none()
                                                .pl(px(GAP))
                                                .child(cell(
                                                    "starts",
                                                    &row.starts,
                                                    body,
                                                    false,
                                                    palette,
                                                )),
                                        )
                                    })
                                    .when(columns.pid, |line| {
                                        line.child(
                                            h_flex()
                                                .w(px(services::PID))
                                                .flex_none()
                                                .justify_end()
                                                .child(cell("pid", &row.pid, body, false, palette)),
                                        )
                                    }),
                            )
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    window.focus(&this.table_focus, cx);
                                    this.service = Some(key.clone());
                                    cx.notify();
                                });
                            })
                    })
                    .collect()
            })
            .track_scroll(&self.service_scroll)
            .w_full()
            .flex_1();

        v_flex()
            .size_full()
            .items_start()
            .key_context(super::TABLE)
            .track_focus(&self.table_focus)
            .on_action(cx.listener(|this, _: &crate::Up, _, cx| this.step_service(-1, cx)))
            .on_action(cx.listener(|this, _: &crate::Down, _, cx| this.step_service(1, cx)))
            .on_action(cx.listener(|this, _: &crate::PageUp, _, cx| this.step_service(-10, cx)))
            .on_action(cx.listener(|this, _: &crate::PageDown, _, cx| this.step_service(10, cx)))
            .on_action(cx.listener(|this, _: &crate::First, _, cx| {
                this.step_service(isize::MIN / 2, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::Last, _, cx| {
                this.step_service(isize::MAX / 2, cx);
            }))
            .child(
                words(title)
                    .w_full()
                    .pl(px(M))
                    .pr(px(R))
                    .pt(px(24.))
                    .child(heading),
            )
            .child(commands)
            .children(count_rows(rows.len()).then_some(heads))
            .child(list)
            .into_any_element()
    }

    /// Moves the selection by this many rows, and keeps it in view.
    fn step_service(&mut self, by: isize, cx: &mut Context<Self>) {
        let list = services::list(
            self.source.latest().as_deref(),
            self.service.as_deref(),
            &self.texts,
        );
        let List::Rows { rows, .. } = list else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let now = rows.iter().position(|row| row.selected);
        let next = match now {
            Some(at) => (at as isize).saturating_add(by),
            None if by < 0 => rows.len() as isize - 1,
            None => 0,
        }
        .clamp(0, rows.len() as isize - 1) as usize;
        self.service = Some(rows[next].key.clone());
        self.service_scroll
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }
}

fn title_role() -> TypeRole {
    Tokens::get().role("title")
}

/// The head stands only over rows.
fn count_rows(rows: usize) -> bool {
    rows > 0
}

trait Marks: Sized {
    fn when_running(self, running: bool, palette: &Palette) -> Self;
    /// Without the column "What it does", the name takes its place.
    fn when_what(self, grows: bool) -> Self;
}

impl<E: gpui_kit::Styled> Marks for E {
    fn when_running(self, running: bool, palette: &Palette) -> Self {
        if running {
            self.bg(palette.column)
        } else {
            self.border_1().border_color(palette.control_edge)
        }
    }

    fn when_what(self, grows: bool) -> Self {
        if grows { self.flex_1().min_w_0() } else { self }
    }
}
