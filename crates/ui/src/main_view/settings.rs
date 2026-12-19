//! The page Settings (`system-surfaces.md` 2.3): one column, groups with a name, and rows with
//! their control on the end side. So far the group History.

use super::{
    MainView,
    pages::{M, button, button_face},
};
use crate::{
    settings::{self, Ask, Row},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    component::{Icon, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use tasklumen_core::history::Deletion;

/// The width of the column.
const COLUMN: f32 = 640.;
const R: f32 = 40.;

fn words(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

/// A row: its name and what explains it at the start, its control at the end. A rule above every
/// row but the first of its group.
fn row(row: &Row, first: bool, control: AnyElement, palette: &Palette) -> gpui_kit::Div {
    let tokens = Tokens::get();
    let (body, small) = (tokens.role("body"), tokens.role("small"));
    h_flex()
        .w_full()
        .min_h(px(48.))
        .py(px(10.))
        .gap(px(24.))
        .when(!first, |row| row.border_t_1().border_color(palette.rule))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(words(body).child(row.name.clone()))
                .child(
                    words(small)
                        .mt(px(2.))
                        .text_color(palette.ink_2)
                        .child(row.text.clone()),
                ),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(8.))
                .items_center()
                .child(control),
        )
}

/// The icon of "End task", before the words of a button that deletes.
fn danger(colour: gpui_kit::Hsla) -> Icon {
    Icon::new(IconName::CircleX)
        .size(px(16.))
        .text_color(colour)
}

/// A switch without a word beside it: the name of its row says what it switches.
fn switch(on: bool, palette: &Palette) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_flex()
        .id("settings-keep")
        .w(px(40.))
        .h(px(20.))
        .flex_none()
        .rounded(px(10.))
        .px(px(4.))
        .cursor_pointer()
        .bg(if on { palette.accent } else { palette.ink_2 })
        .when(on, |track| track.justify_end())
        .when(!on, |track| track.justify_start())
        .child(div().size(px(12.)).rounded(px(6.)).bg(if on {
            super::on(palette.accent)
        } else {
            palette.layer
        }))
}

impl MainView {
    pub(super) fn settings_page(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::get();
        let (title, body) = (tokens.role("title"), tokens.role("body"));
        let state = self.history.state();
        let group = settings::history(&state, &self.texts);
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let width = (f32::from(window.viewport_size().width) - 184. - M - R).clamp(240., COLUMN);

        let keep = switch(group.on, palette).on_click(cx.listener(move |this, _, window, cx| {
            if this.history.state().keep {
                this.ask_about_history(Ask::TurnOff, window, cx);
            } else {
                this.history.set_keep(true);
                cx.notify();
            }
        }));
        let lengths = h_flex()
            .h(px(32.))
            .rounded(px(4.))
            .border_1()
            .border_color(palette.control_edge)
            .overflow_hidden()
            .children(
                group
                    .lengths
                    .iter()
                    .enumerate()
                    .map(|(at, (days, name, chosen))| {
                        let (days, chosen, usable) = (*days, *chosen, group.can_change);
                        let face = div()
                            .id(("settings-days", at))
                            .relative()
                            .h_full()
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .font_family(body.family)
                            .text_size(body.size)
                            .when(at > 0, |face| face.border_l_1().border_color(palette.rule))
                            .font_weight(if chosen { body.strong } else { body.weight })
                            .text_color(if !usable {
                                palette.ink_off
                            } else if chosen {
                                palette.ink
                            } else {
                                palette.ink_2
                            })
                            .when(chosen && usable, |face| {
                                face.bg(palette.well).child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .right_0()
                                        .bottom_0()
                                        .h(px(3.))
                                        .bg(palette.accent),
                                )
                            })
                            .child(name.clone());
                        if usable && !chosen {
                            face.cursor_pointer()
                                .hover(|style| style.bg(palette.well))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.history.keep_for(days);
                                    cx.notify();
                                }))
                        } else {
                            face
                        }
                    }),
            );
        let usable = group.can_delete;
        let ask = |deletion: Deletion| {
            cx.listener(move |this: &mut Self, _, window, cx| {
                this.ask_about_history(Ask::Delete(deletion), window, cx);
            })
        };
        let hour = button(
            "settings-hour",
            word("settings-last-hour"),
            usable,
            false,
            palette,
        );
        let day = button(
            "settings-day",
            word("settings-last-day"),
            usable,
            false,
            palette,
        );
        let all = button_face("settings-all", usable, false, palette)
            .gap(px(8.))
            .child(danger(if usable {
                palette.critical
            } else {
                palette.ink_off
            }))
            .child(word("settings-delete-all"));
        let deletes = if usable {
            vec![
                hour.on_click(ask(Deletion::LastHour)).into_any_element(),
                day.on_click(ask(Deletion::LastDay)).into_any_element(),
                all.on_click(ask(Deletion::All)).into_any_element(),
            ]
        } else {
            vec![
                hour.into_any_element(),
                day.into_any_element(),
                all.into_any_element(),
            ]
        };

        let column = v_flex()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .items_start()
            .pl(px(M))
            .pr(px(R))
            .pt(px(24.))
            .pb(px(40.))
            .child(words(title).child(word("nav-settings")))
            .child(
                v_flex()
                    .w(px(width))
                    .mt(px(20.))
                    .child(
                        words(body)
                            .font_weight(body.strong)
                            .mt(px(12.))
                            .mb(px(2.))
                            .child(group.title.clone()),
                    )
                    .child(row(&group.keep, true, keep.into_any_element(), palette))
                    .child(row(
                        &group.keep_for,
                        false,
                        lengths.into_any_element(),
                        palette,
                    ))
                    .child(row(
                        &group.delete,
                        false,
                        h_flex().gap(px(8.)).children(deletes).into_any_element(),
                        palette,
                    )),
            );
        div()
            .relative()
            .size_full()
            .child(column)
            .children(self.history_question(palette, cx))
            .into_any_element()
    }

    /// Opens the question before history is deleted. Its main button keeps everything.
    pub(super) fn ask_about_history(
        &mut self,
        ask: Ask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history_ask = Some(ask);
        window.focus(&self.question_focus, cx);
        cx.notify();
    }

    /// Closes the question. `go`: the user chose to delete.
    pub(super) fn answer_about_history(
        &mut self,
        go: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ask) = self.history_ask.take() else {
            return;
        };
        if go {
            match ask {
                Ask::TurnOff => self.history.set_keep(false),
                Ask::Delete(deletion) => self.history.delete(deletion),
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The question of `system-surfaces.md` 2.3.1: "Cancel" first, as the main button, then what
    /// deletes, with the icon of "End task" in the colour of danger.
    pub(super) fn history_question(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ask = self.history_ask?;
        let tokens = Tokens::get();
        let (title, body) = (tokens.role("title"), tokens.role("body"));
        let question = settings::question(ask, &self.history.state(), &self.texts);
        let cancel = button("h-cancel", question.cancel, true, true, palette)
            .h(px(36.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.answer_about_history(false, window, cx);
            }));
        let go = button_face("h-go", true, false, palette)
            .h(px(36.))
            .gap(px(8.))
            .child(danger(palette.critical))
            .child(question.go)
            .on_click(cx.listener(|this, _, window, cx| {
                this.answer_about_history(true, window, cx);
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .key_context(super::QUESTION)
                .track_focus(&self.question_focus)
                .on_action(cx.listener(Self::confirm))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::hsla(0., 0., 0., 0.35))
                .child(
                    v_flex()
                        .w(px(440.))
                        .p(px(24.))
                        .rounded(px(8.))
                        .bg(palette.raise)
                        .border_1()
                        .border_color(palette.rule_strong)
                        .child(words(title).child(question.title))
                        .child(
                            words(body)
                                .pt(px(8.))
                                .text_color(palette.ink_2)
                                .child(question.text),
                        )
                        .child(h_flex().gap(px(8.)).pt(px(24.)).child(cancel).child(go)),
                )
                .into_any_element(),
        )
    }
}
