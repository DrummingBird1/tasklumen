//! The page Settings (`system-surfaces.md` 2.3): one column, groups with a name, and rows with
//! their control on the end side. So far the group History.

use super::{
    MainView,
    pages::{M, button, button_face},
};
use crate::{
    copy,
    settings::{self, Ask, Copying, Pause, Row},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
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

/// The frame of a segmented control: a rule between its choices.
pub(super) fn segments(palette: &Palette) -> gpui_kit::Div {
    h_flex()
        .h(px(32.))
        .rounded(px(4.))
        .border_1()
        .border_color(palette.control_edge)
        .overflow_hidden()
}

/// One choice of it. The chosen one is in `ink` and 600 on the well, with a bar of the accent colour
/// at its foot. One that can be chosen reacts to the pointer; the caller adds the click.
pub(super) fn segment(
    id: (&'static str, usize),
    name: String,
    chosen: bool,
    usable: bool,
    palette: &Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let body = Tokens::get().role("body");
    let face = div()
        .id(id)
        .relative()
        .h_full()
        .px(px(12.))
        .flex()
        .items_center()
        .font_family(body.family)
        .text_size(body.size)
        .when(id.1 > 0, |face| {
            face.border_l_1().border_color(palette.rule)
        })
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
        .child(name);
    if usable && !chosen {
        face.cursor_pointer().hover(|style| style.bg(palette.well))
    } else {
        face
    }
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
        let now = self.source.latest().map(|snapshot| snapshot.unix_s);
        let offset = (self.utc_offset)();
        let group = settings::history(&state, now, offset, &self.copying, &self.texts);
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
        let lengths = segments(palette).children(group.lengths.iter().enumerate().map(
            |(at, (days, name, chosen))| {
                let (days, chosen, usable) = (*days, *chosen, group.can_change);
                let face = segment(("settings-days", at), name.clone(), chosen, usable, palette);
                if usable && !chosen {
                    face.on_click(cx.listener(move |this, _, _, cx| {
                        this.history.keep_for(days);
                        cx.notify();
                    }))
                } else {
                    face
                }
            },
        ));
        let pause =
            |how: Pause| cx.listener(move |this: &mut Self, _, _, cx| this.pause_history(how, cx));
        let pausing = if group.paused {
            let go_on = button(
                "settings-go-on",
                word("settings-go-on"),
                true,
                false,
                palette,
            );
            vec![go_on.on_click(pause(Pause::GoOn)).into_any_element()]
        } else {
            let usable = group.can_pause;
            let hour = button(
                "settings-pause-hour",
                word("settings-pause-hour"),
                usable,
                false,
                palette,
            );
            let tomorrow = button(
                "settings-pause-tomorrow",
                word("settings-pause-tomorrow"),
                usable,
                false,
                palette,
            );
            if usable {
                vec![
                    hour.on_click(pause(Pause::Hour)).into_any_element(),
                    tomorrow.on_click(pause(Pause::Tomorrow)).into_any_element(),
                ]
            } else {
                vec![hour.into_any_element(), tomorrow.into_any_element()]
            }
        };
        let save = button(
            "settings-copy",
            word("settings-copy-button"),
            group.can_copy,
            false,
            palette,
        );
        let save = if group.can_copy {
            save.on_click(cx.listener(|this, _, _, cx| this.save_copy(cx)))
                .into_any_element()
        } else {
            save.into_any_element()
        };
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
                        &group.pause,
                        false,
                        h_flex().gap(px(8.)).children(pausing).into_any_element(),
                        palette,
                    ))
                    .child(row(&group.copy, false, save, palette))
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

    /// Pauses the history for an hour or until tomorrow, or lets it go on. Look back and the last
    /// hour ask again, so that the gap shows at once.
    pub(super) fn pause_history(&mut self, how: Pause, cx: &mut Context<Self>) {
        let Some(now) = self.source.latest().map(|snapshot| snapshot.unix_s) else {
            return;
        };
        self.history.pause(match how {
            Pause::Hour => Some(settings::an_hour_from(now)),
            Pause::Tomorrow => Some(settings::tomorrow_from(now, (self.utc_offset)())),
            Pause::GoOn => None,
        });
        self.look_back.wanted = true;
        self.now_hour.wanted = true;
        cx.notify();
    }

    /// "Save a copy": Windows asks where, then the copy is read and written on another thread.
    pub(super) fn save_copy(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.source.latest().map(|snapshot| snapshot.unix_s) else {
            return;
        };
        if matches!(self.copying, Copying::Choosing | Copying::Saving) {
            return;
        }
        let offset = (self.utc_offset)();
        let name = copy::suggested_name(now, offset);
        let chosen = cx.prompt_for_new_path(std::path::Path::new(""), Some(&name));
        self.copying = Copying::Choosing;
        cx.notify();
        let (history, texts, save) = (self.history.clone(), self.texts.clone(), self.save_file);
        cx.spawn(async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.copying = Copying::Failed(error.to_string());
                        cx.notify();
                    });
                    return;
                }
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.copying = Copying::Idle;
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.copying = Copying::Saving;
                cx.notify();
            });
            let done = cx
                .background_spawn(async move {
                    let kept = copy::read(&*history, now);
                    if kept.is_empty() {
                        return Copying::Empty;
                    }
                    let format = copy::Format::of(&path);
                    let text = match format {
                        copy::Format::Table => copy::table(&kept, offset, &texts),
                        copy::Format::Program => copy::program(&kept, now, offset, &texts),
                    };
                    let file = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    match save(&path, text.as_bytes()) {
                        Ok(()) => Copying::Saved(file, format == copy::Format::Table),
                        Err(error) => Copying::Failed(error.to_string()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copying = done;
                cx.notify();
            });
        })
        .detach();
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
            self.app_history.wanted = true;
            self.ask_app_history(cx);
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
