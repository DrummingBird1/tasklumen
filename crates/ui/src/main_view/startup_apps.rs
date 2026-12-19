//! The page Startup apps (`system-pages.md` 2.2): a title, the head, then the apps that start with
//! Windows and those that do not, each with its switch.

use super::{MainView, pages::M};
use crate::{
    details::Cell,
    startup_apps::{self, Page as Shown, Row},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
    component::{h_flex, tooltip::Tooltip, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use tasklumen_core::model::{Consumer, Query};

const PAGES: f32 = 184.;
const R: f32 = 40.;
const ROW: f32 = 32.;
/// The columns after the name at 1120 (`system-pages.md` 2.2).
const IMPACT: f32 = 116.;
const PUBLISHER: f32 = 180.;
const STARTS: f32 = 116.;
/// The name keeps at least this much.
const NAME: f32 = 246.;

fn words(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

/// A cell of words, cut with "…"; a dash has its reason as tooltip.
pub(super) fn cell(
    id: (&'static str, usize),
    cell: &Cell,
    width: f32,
    body: TypeRole,
    palette: &Palette,
) -> AnyElement {
    let face = words(body)
        .id(id)
        .w(px(width))
        .flex_none()
        .pl(px(16.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(if cell.why.is_some() {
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
    /// Asks for the list again. What was there stays until the answer comes.
    pub(super) fn ask_startup(&mut self) {
        if let Some(id) = self.startup.id.take() {
            self.source.cancel(id);
        }
        self.startup.id = Some(self.source.request(Consumer::Window, Query::StartupItems));
    }

    /// Keeps the answers that came. Called whenever the source has news.
    pub(super) fn take_answers(&mut self) {
        if let Some(id) = self.startup.id
            && let Some(answer) = self.source.take(id)
        {
            self.startup.take(answer);
        }
    }

    pub(super) fn startup_page(
        &self,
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
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let page = v_flex()
            .relative()
            .size_full()
            .items_start()
            .key_context(super::TABLE)
            .track_focus(&self.table_focus)
            .on_action(cx.listener(|this, _: &crate::Up, _, cx| this.step_startup(-1, cx)))
            .on_action(cx.listener(|this, _: &crate::Down, _, cx| this.step_startup(1, cx)))
            .on_action(cx.listener(|this, _: &crate::First, _, cx| {
                this.step_startup(isize::MIN / 2, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::Last, _, cx| {
                this.step_startup(isize::MAX / 2, cx);
            }));
        let heading = |text: String| {
            words(title)
                .w_full()
                .pl(px(M))
                .pr(px(R))
                .pt(px(24.))
                .pb(px(24.))
                .child(text)
        };
        let (heading_text, count, groups) = match startup_apps::page(&self.startup, &self.texts) {
            Shown::Reading(text) | Shown::Failed(text) | Shown::Nothing(text) => {
                return page.child(heading(text)).into_any_element();
            }
            Shown::Table {
                title,
                count,
                groups,
            } => (title, count, groups),
        };

        let room = f32::from(window.viewport_size().width) - PAGES - M - R - NAME - STARTS;
        // Slows the start goes first, then the publisher.
        let publisher = room >= PUBLISHER;
        let impact = room >= PUBLISHER + IMPACT;
        let head = |label: String, width: f32| {
            words(small)
                .w(px(width))
                .flex_none()
                .pl(px(16.))
                .text_color(palette.ink_2)
                .child(label)
        };
        let heads = h_flex()
            .w_full()
            .h(px(56.))
            .pl(px(M))
            .pr(px(R))
            .items_start()
            .pt(px(8.))
            .border_b_1()
            .border_color(palette.rule_strong)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        words(small)
                            .text_color(palette.ink_2)
                            .child(word("startup-name")),
                    )
                    .child(words(value).text_color(palette.ink_2).child(count)),
            )
            .when(impact, |row| {
                row.child(head(word("startup-impact"), IMPACT))
            })
            .when(publisher, |row| {
                row.child(head(word("startup-publisher"), PUBLISHER))
            })
            .child(head(word("startup-starts"), STARTS));

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut at = 0;
        for group in &groups {
            rows.push(
                h_flex()
                    .w_full()
                    .h(px(48.))
                    .pt(px(12.))
                    .pl(px(M))
                    .pr(px(R))
                    .gap(px(8.))
                    .child(
                        words(body)
                            .font_weight(body.strong)
                            .child(group.title.clone()),
                    )
                    .child(
                        words(small)
                            .text_color(palette.ink_2)
                            .child(group.rows.len().to_string()),
                    )
                    .into_any_element(),
            );
            for row in &group.rows {
                rows.push(self.startup_row(at, row, impact, publisher, palette, cx));
                at += 1;
            }
        }

        page.child(heading(heading_text))
            .child(heads)
            .child(
                v_flex()
                    .id("startup")
                    .w_full()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }

    fn startup_row(
        &self,
        at: usize,
        row: &Row,
        impact: bool,
        publisher: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::get();
        let (body, small) = (tokens.role("body"), tokens.role("small"));
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let key = row.key.clone();
        let off = row.on == Some(false);
        // The switch shows the state. Switching comes later, so it is drawn off and says why.
        let mut why = word("startup-later");
        if row.shield {
            why = format!("{why} {}", word("startup-admin"));
        }
        let on = row.on == Some(true);
        let switch = h_flex()
            .id(("startup-switch", at))
            .w(px(STARTS))
            .flex_none()
            .pl(px(16.))
            .gap(px(10.))
            .child(
                h_flex()
                    .w(px(40.))
                    .h(px(20.))
                    .flex_none()
                    .rounded(px(10.))
                    .px(px(4.))
                    .when(on, |track| track.justify_end().bg(palette.ink_off))
                    .when(!on, |track| {
                        track
                            .justify_start()
                            .border_1()
                            .border_color(palette.ink_off)
                    })
                    .child(div().size(px(12.)).rounded(px(6.)).bg(if on {
                        palette.layer
                    } else {
                        palette.ink_off
                    })),
            )
            .child(words(body).text_color(palette.ink_2).child(match row.on {
                Some(true) => word("startup-is-on"),
                Some(false) => word("startup-is-off"),
                None => crate::now::MISSING.to_owned(),
            }))
            .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx));
        h_flex()
            .id(("startup-row", at))
            .w_full()
            .h(px(ROW))
            .pl(px(M))
            .pr(px(R))
            .cursor_pointer()
            .when(row.selected, |line| line.bg(palette.raise))
            .hover(|style| style.bg(palette.hover))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.))
                    .child(
                        words(body)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(if off { palette.ink_2 } else { palette.ink })
                            .child(row.name.clone()),
                    )
                    .children(row.kind.clone().map(|kind| {
                        words(small)
                            .flex_none()
                            .text_color(palette.ink_2)
                            .child(kind)
                    })),
            )
            .when(impact, |line| {
                line.child(cell(("impact", at), &row.impact, IMPACT, body, palette))
            })
            .when(publisher, |line| {
                line.child(cell(
                    ("publisher", at),
                    &row.publisher,
                    PUBLISHER,
                    body,
                    palette,
                ))
            })
            .child(switch)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.table_focus, cx);
                this.startup.selected = Some(key.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn step_startup(&mut self, by: isize, cx: &mut Context<Self>) {
        let keys = startup_apps::keys(&self.startup, &self.texts);
        if keys.is_empty() {
            return;
        }
        let now = self
            .startup
            .selected
            .as_ref()
            .and_then(|selected| keys.iter().position(|key| key == selected));
        let last = keys.len() as isize - 1;
        let next = match now {
            Some(at) => (at as isize).saturating_add(by),
            None if by < 0 => last,
            None => 0,
        }
        .clamp(0, last) as usize;
        self.startup.selected = Some(keys[next].clone());
        cx.notify();
    }
}
