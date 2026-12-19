//! The page Look back (`system-surfaces.md` 2.2): the title with how often, the range, the picture of
//! the strain in columns with its gaps, the list of findings and gaps, and what was said about the
//! chosen finding. It stands behind Now and has no entry of its own in the list of pages.

use super::{
    MainView,
    pages::M,
    paragraph,
    settings::{segment, segments},
};
use crate::{
    Down, Open, Shut, Up,
    look_back::{self, AppNow, Row, Shown},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton,
    NavigationDirection, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    component::{Icon, h_flex, v_flex},
    div, px,
};
use tasklumen_core::model::{Page, RowRef, Snapshot};

const PAGES: f32 = 184.;
const R: f32 = 40.;
/// The list, and the room that "What was said" needs beside it; with less it goes below.
const LIST: f32 = 344.;
const SAID_GAP: f32 = 72.;
const SAID: f32 = 452.;
/// The height of the picture: as drawn, in a large window, in a low one.
const HEIGHT: f32 = 132.;
const LARGE: f32 = 220.;
const LOW: f32 = 96.;
/// The smallest plot of the last hour on Now: five small lines less 8.
const HOUR_LOW: f32 = 72.;
/// The band of the chosen column reaches this far above the picture.
const BAND_TOP: f32 = 6.;
/// Words in a gap need at least this much room.
const GAP_WORDS: f32 = 90.;
/// The labels under the picture, and the room each needs.
const LABEL: f32 = 72.;
/// While the page is open, it asks again after so many seconds: the time goes on.
const AGAIN_S: i64 = 60;

fn words(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

/// What asks the history: the page Look back, or the last hour on the calm page Now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Back,
    Hour,
}

impl MainView {
    fn asked(&mut self, look: Look) -> &mut look_back::Asked {
        match look {
            Look::Back => &mut self.look_back,
            Look::Hour => &mut self.now_hour,
        }
    }

    /// Whether it is on the screen: the page, or the calm page Now.
    fn looking(&self, look: Look) -> bool {
        match look {
            Look::Back => self.page == Page::LookBack,
            Look::Hour => {
                let snapshot = self.source.latest();
                self.page == Page::Now
                    && crate::now::verdict(snapshot.as_deref()).state
                        == tasklumen_core::rules::VerdictState::Calm
            }
        }
    }

    /// Asks the history for the time of the chosen range, from a thread of its own, once the start
    /// is settled and while it is on the screen. It asks again when a minute has passed, and when a
    /// deletion is done. An answer to an older question is dropped.
    pub(super) fn ask_look(&mut self, look: Look, cx: &mut Context<Self>) {
        // The history is never read before the start is settled.
        if self.settled.is_some() || !self.history.state().keep || !self.looking(look) {
            return;
        }
        let Some(now) = self.source.latest().map(|snapshot| snapshot.unix_s) else {
            return;
        };
        let erasing = self.history.state().erasing;
        let utc_offset = (self.utc_offset)();
        let asked = self.asked(look);
        let stale = asked
            .asked_at
            .is_none_or(|at| !(at..at + AGAIN_S).contains(&now));
        if !asked.wanted && !stale && asked.erasing == erasing {
            return;
        }
        asked.wanted = false;
        asked.erasing = erasing;
        asked.asked += 1;
        asked.asked_at = Some(now);
        let range = look_back::RANGES[asked.range.min(look_back::RANGES.len() - 1)];
        let (number, time) = (asked.asked, range.time(now, utc_offset));
        let history = self.history.clone();
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_spawn(async move { history.look_back(time) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let asked = this.asked(look);
                if asked.asked != number {
                    return;
                }
                // Without a store yet, in the first moments, there is nothing to show: ask again
                // with the next news instead of a picture of nothing.
                if answer.step_s == 0 {
                    asked.wanted = true;
                    return;
                }
                asked.answer = Some((time, answer));
                cx.notify();
            });
        })
        .detach();
    }

    /// Another range: the picture is empty until its answer comes. The newest finding is chosen.
    fn choose_look_range(&mut self, range: usize, cx: &mut Context<Self>) {
        let asked = &mut self.look_back;
        if asked.range == range {
            return;
        }
        asked.range = range;
        asked.answer = None;
        asked.chosen = None;
        asked.wanted = true;
        self.ask_look(Look::Back, cx);
        cx.notify();
    }

    /// From the last hour on Now: Look back over this range, with this finding chosen or the newest.
    pub(super) fn open_look_back(
        &mut self,
        range: usize,
        chosen: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.look_back.range != range {
            self.look_back.range = range;
            self.look_back.answer = None;
        }
        self.look_back.chosen = chosen;
        self.open_page(Page::LookBack, window, cx);
    }

    fn choose_finding(&mut self, at: i64, cx: &mut Context<Self>) {
        self.look_back.chosen = Some(at);
        cx.notify();
    }

    /// The finding before or after the chosen one, in time: Left and Right also in Hebrew, because
    /// time runs from left to right in the picture.
    fn step_finding(&mut self, later: bool, cx: &mut Context<Self>) {
        let Some(shown) = self.shown_look_back() else {
            return;
        };
        let place = shown
            .chosen
            .and_then(|at| shown.findings.iter().position(|one| *one == at));
        let next = match place {
            Some(place) if later => place + 1,
            Some(place) => place.wrapping_sub(1),
            None => shown.findings.len().wrapping_sub(1),
        };
        if let Some(at) = shown.findings.get(next) {
            self.choose_finding(*at, cx);
        }
    }

    fn look_earlier(&mut self, _: &Shut, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finding(false, cx);
    }

    fn look_later(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finding(true, cx);
    }

    /// Up in the list, whose newest row is on top, is later in time.
    fn look_up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finding(true, cx);
    }

    fn look_down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finding(false, cx);
    }

    /// Back to Now: the icon, Alt+Left, Esc and the back button of the mouse.
    pub(super) fn leave_look_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::LookBack {
            self.open_page(Page::Now, window, cx);
        }
    }

    pub(super) fn shown_look_back(&self) -> Option<Shown> {
        let snapshot = self.source.latest()?;
        let state = self.history.state();
        Some(look_back::page(
            &self.look_back,
            state.keep,
            state.keep_days,
            (self.utc_offset)(),
            &snapshot,
            &self.texts,
        ))
    }

    pub(super) fn look_back_page(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::get();
        let (title, body) = (tokens.role("title"), tokens.role("body"));
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width) - PAGES - M - R;
        let shown = self.shown_look_back().unwrap_or_default();

        let back = div()
            .id("look-back-back")
            .absolute()
            .left(px(M - 40.))
            .top(px(24.))
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover))
            .child(
                Icon::new(IconName::ArrowLeft)
                    .size(px(16.))
                    .text_color(palette.ink),
            )
            .on_click(cx.listener(|this, _, window, cx| this.leave_look_back(window, cx)));
        let heading = words(title).w_full().pt(px(24.)).children(
            shown
                .title
                .paragraphs
                .iter()
                .map(|spans| div().child(paragraph(spans, title.strong, palette.rule_strong))),
        );

        let mut column = v_flex()
            .w_full()
            .items_start()
            .pl(px(M))
            .pr(px(R))
            .pb(px(24.))
            .child(heading);
        if shown.off {
            column = column.child(
                words(body)
                    .id("look-back-settings")
                    .mt(px(12.))
                    .text_color(palette.accent)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .child(word("look-open-settings"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_page(Page::Settings, window, cx);
                    })),
            );
        } else {
            let ranges =
                segments(palette)
                    .mt(px(12.))
                    .children(shown.ranges.iter().enumerate().map(
                        |(at, (name, chosen, usable))| {
                            let face = segment(
                                ("look-range", at),
                                name.clone(),
                                *chosen,
                                *usable,
                                palette,
                            );
                            if *chosen || !*usable {
                                face
                            } else {
                                face.on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.choose_look_range(at, cx)
                                    }),
                                )
                            }
                        },
                    ));
            let count =
                look_back::RANGES[self.look_back.range.min(look_back::RANGES.len() - 1)].columns();
            let height = match f32::from(viewport.height) {
                tall if tall >= 900. => LARGE,
                low if low < 600. => LOW,
                _ => HEIGHT,
            };
            column = column
                .child(ranges)
                .child(self.look_picture(&shown, count, width, height, true, window, palette, cx));
            let list = self.look_list(&shown, palette, cx);
            let said = self.look_said(&shown, palette, cx);
            // Beside the list if there is room for both, else below it.
            column = if width >= LIST + SAID_GAP + SAID {
                column.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .mt(px(28.))
                        .child(list)
                        .children(
                            said.map(|said| div().flex_1().min_w_0().pl(px(SAID_GAP)).child(said)),
                        ),
                )
            } else {
                column
                    .child(div().mt(px(28.)).child(list))
                    .children(said.map(|said| div().mt(px(28.)).child(said)))
            };
        }

        div()
            .id("look-back")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .key_context(super::TABLE)
            .track_focus(&self.table_focus)
            .on_action(cx.listener(Self::look_earlier))
            .on_action(cx.listener(Self::look_later))
            .on_action(cx.listener(Self::look_up))
            .on_action(cx.listener(Self::look_down))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| this.leave_look_back(window, cx)),
            )
            .child(column)
            .child(back)
            .into_any_element()
    }

    /// Form H: one column of 2 for each part of the time, from the line on in `column`; the gaps
    /// without column and ground, with their words; the times under it. On Look back also the band
    /// of the chosen column, and a click on a column chooses its finding.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn look_picture(
        &self,
        shown: &Shown,
        count: usize,
        width: f32,
        height: f32,
        choosing: bool,
        window: &Window,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let small = Tokens::get().role("small");
        // The largest distance that is whole in device pixels; what is left stays free at the end.
        let scale = window.scale_factor();
        let pitch = ((width.max(0.) * scale / count as f32).floor() / scale).max(2.);
        let ground = BAND_TOP + height;
        let x = |at: usize| at as f32 * pitch;
        let mut picture = div()
            .relative()
            .mt(px(24.))
            .w(px(pitch * count as f32))
            .h(px(ground + 1. + 3. + 4. + f32::from(small.line)));

        // The band of the chosen column, and the accent under the ground.
        if let Some(chosen) = shown.chosen_column.filter(|_| choosing) {
            let left = x(chosen) + pitch / 2. - 5.;
            picture = picture
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top_0()
                        .w(px(10.))
                        .h(px(ground))
                        .bg(palette.well),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(ground + 1.))
                        .w(px(10.))
                        .h(px(3.))
                        .bg(palette.accent),
                );
        }

        // The ground, under measured columns only.
        let measured: Vec<bool> = (0..count)
            .map(|at| {
                !shown
                    .holes
                    .iter()
                    .any(|hole| (hole.first..hole.first + hole.count).contains(&at))
            })
            .collect();
        let mut at = 0;
        while at < count {
            let run = measured[at..]
                .iter()
                .take_while(|one| **one == measured[at])
                .count();
            if measured[at] && !shown.columns.is_empty() {
                picture = picture.child(
                    div()
                        .absolute()
                        .left(px(x(at)))
                        .top(px(ground))
                        .w(px(run as f32 * pitch))
                        .h(px(1.))
                        .bg(palette.rule_strong),
                );
            }
            at += run;
        }

        // The line at 1, with its words.
        let line_at = ground - height / look_back::TOP;
        picture = picture.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(line_at))
                .border_t_1()
                .border_color(palette.ink_2)
                .child(
                    words(small)
                        .absolute()
                        .bottom(px(3.))
                        .left_0()
                        .pr(px(4.))
                        .bg(palette.layer)
                        .text_color(palette.ink_2)
                        .child(self.texts.text("now-hour-line", &[]).unwrap_or_default()),
                ),
        );

        // The columns, each with the room around it to click.
        for (at, column) in shown.columns.iter().enumerate() {
            let Some(share) = column.height else {
                continue;
            };
            let tall = (height * share).max(1.);
            let mut slot = div()
                .id(("look-column", at))
                .absolute()
                .left(px(x(at)))
                .top(px(BAND_TOP))
                .w(px(pitch))
                .h(px(height))
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .child(div().w(px(2.)).h(px(tall)).bg(if column.above {
                    palette.column
                } else {
                    palette.column_2
                }));
            if let Some(finding) = column.finding.filter(|_| choosing) {
                slot = slot
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_finding(finding, cx)));
            }
            picture = picture.child(slot);
        }

        // The words of a gap, in its middle, if there is room.
        for hole in &shown.holes {
            let room = hole.count as f32 * pitch;
            if room < GAP_WORDS {
                continue;
            }
            picture = picture.child(
                h_flex()
                    .absolute()
                    .left(px(x(hole.first)))
                    .top(px(BAND_TOP + height / 2. - f32::from(small.line) / 2.))
                    .w(px(room))
                    .justify_center()
                    .child(
                        words(small)
                            .px(px(4.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(palette.ink_2)
                            .child(hole.words.clone()),
                    ),
            );
        }

        // The times: both ends first; a tick in between keeps its mark, and its words if they fit.
        let labels_top = ground + 1. + 3. + 4.;
        let total = pitch * count as f32;
        let label = |text: String, left: f32| {
            words(small)
                .absolute()
                .top(px(labels_top))
                .left(px(left))
                .whitespace_nowrap()
                .text_color(palette.ink_2)
                .child(text)
        };
        picture = picture.child(label(shown.from.clone(), 0.)).child(
            words(small)
                .absolute()
                .top(px(labels_top))
                .right_0()
                .whitespace_nowrap()
                .text_color(palette.ink_2)
                .child(shown.to.clone()),
        );
        for (place, text) in &shown.ticks {
            let left = place * pitch;
            if !shown.columns.is_empty() {
                picture = picture.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(ground + 1.))
                        .w(px(1.))
                        .h(px(4.))
                        .bg(palette.rule_strong),
                );
            }
            if left - LABEL / 2. >= LABEL && left + LABEL / 2. <= total - LABEL {
                picture = picture.child(label(text.clone(), left - 16.));
            }
        }
        picture.into_any_element()
    }

    /// The list, the newest first: the time, the short title with the app, the length; the days as
    /// headings; long gaps as quiet rows.
    fn look_list(&self, shown: &Shown, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let tokens = Tokens::get();
        let (body, small, value) = (
            tokens.role("body"),
            tokens.role("small"),
            tokens.role("value"),
        );
        let row_height = f32::from(body.line).max(20.) + 12.;
        let rows = shown.rows.iter().enumerate().map(|(at, row)| match row {
            Row::Day(day) => words(small)
                .pt(px(12.))
                .pb(px(4.))
                .font_weight(small.strong)
                .text_color(palette.ink_2)
                .child(day.clone())
                .into_any_element(),
            Row::Finding {
                at: start,
                time,
                title,
                length,
                chosen,
            } => {
                let start = *start;
                h_flex()
                    .id(("look-row", at))
                    .w_full()
                    .h(px(row_height.max(32.)))
                    .px(px(8.))
                    .gap(px(12.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when_chosen(*chosen, palette)
                    .hover(|style| style.bg(palette.hover))
                    .child(words(value).w(px(44.)).flex_none().child(time.clone()))
                    .child(
                        words(body)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title.clone()),
                    )
                    .child(
                        words(small)
                            .flex_none()
                            .text_color(palette.ink_2)
                            .child(length.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_finding(start, cx)))
                    .into_any_element()
            }
            Row::Gap {
                times,
                words: what,
                length,
            } => h_flex()
                .w_full()
                .min_h(px(row_height.max(32.)))
                .px(px(8.))
                .gap(px(12.))
                .text_color(palette.ink_2)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(words(value).child(times.clone()))
                        .child(words(small).child(what.clone())),
                )
                .child(words(small).flex_none().child(length.clone()))
                .into_any_element(),
        });
        v_flex().w(px(LIST)).children(rows).into_any_element()
    }

    /// What Tasklumen said about the chosen finding: the line above it, the sentence as it was, when
    /// and how long, and the app now. No button: the finding is over.
    fn look_said(
        &self,
        shown: &Shown,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let said = shown.said.as_ref()?;
        let tokens = Tokens::get();
        let (body, small, sentence) = (
            tokens.role("body"),
            tokens.role("small"),
            tokens.role("sentence-24"),
        );
        let app = said.app.as_ref().map(|app| match app {
            AppNow::Runs(link, group) => {
                let group = *group;
                words(body)
                    .id("look-show-app")
                    .text_color(palette.accent)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .child(link.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_page(Page::Processes, window, cx);
                        this.select(Some(RowRef::App(group)));
                        cx.notify();
                    }))
                    .into_any_element()
            }
            AppNow::Gone(words_now) => words(body)
                .text_color(palette.ink_2)
                .child(words_now.clone())
                .into_any_element(),
        });
        Some(
            v_flex()
                .w_full()
                .max_w(px(640.))
                .items_start()
                .gap(px(8.))
                .child(
                    words(small)
                        .font_weight(small.strong)
                        .text_color(palette.ink_2)
                        .child(said.heading.clone()),
                )
                .child(
                    words(sentence).children(said.sentence.paragraphs.iter().map(|spans| {
                        div().child(paragraph(spans, sentence.strong, palette.rule_strong))
                    })),
                )
                .child(
                    words(body)
                        .mt(px(8.))
                        .text_color(palette.ink_2)
                        .child(said.when.clone()),
                )
                .children(app)
                .into_any_element(),
        )
    }
}

impl MainView {
    /// Form H on the calm page Now (`system.md` 8.3): the heading, the newest finding of the hour as
    /// a link to it in Look back, and the last hour minute by minute. A click on the picture opens
    /// Look back over the hour. Nothing until the history has answered.
    pub(super) fn now_hour(
        &self,
        snapshot: &Snapshot,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.history.state();
        let shown = look_back::page(
            &self.now_hour,
            state.keep,
            state.keep_days,
            (self.utc_offset)(),
            snapshot,
            &self.texts,
        );
        if shown.columns.is_empty() {
            return None;
        }
        let body = Tokens::get().role("body");
        let viewport = window.viewport_size();
        // The page Now keeps 40 at both sides. The picture takes the lower half of the layer, above
        // its labels, the strip of readings and the margins.
        let width = f32::from(viewport.width) - PAGES - 80.;
        let layer = f32::from(viewport.height) - 48.;
        let height = (layer / 2. - 206.).clamp(HOUR_LOW, LARGE);
        let heading = self.texts.text("now-hour", &[]).unwrap_or_default();
        let newest = shown.newest.clone().map(|(at, line)| {
            words(body)
                .id("now-hour-event")
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(palette.accent)
                .cursor_pointer()
                .hover(|style| style.underline())
                .child(line)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_look_back(1, Some(at), window, cx);
                }))
        });
        let picture = self.look_picture(&shown, 60, width, height, false, window, palette, cx);
        Some(
            v_flex()
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(16.))
                        .child(words(body).font_weight(body.strong).child(heading))
                        .children(newest),
                )
                .child(
                    div()
                        .id("now-hour")
                        .cursor_pointer()
                        .child(picture)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_look_back(0, None, window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}
/// The chosen row of the list stands on `raise`, as the selected row of a table.
trait Chosen {
    fn when_chosen(self, chosen: bool, palette: &Palette) -> Self;
}

impl<E: gpui_kit::Styled> Chosen for E {
    fn when_chosen(self, chosen: bool, palette: &Palette) -> Self {
        if chosen { self.bg(palette.raise) } else { self }
    }
}
