use crate::{
    now, processes,
    theme::{Palette, Tokens},
};
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Task, UnderlineStyle,
    UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, Theme, h_flex,
        input::{InputEvent, InputState},
        v_flex,
    },
    div, px,
};
use std::sync::Arc;
use tasklumen_core::history::HistoryControl;
pub use tasklumen_core::model::Page;
use tasklumen_core::model::{Actions, Consumer, PerfView, ProbeSource, Snapshot};
use tasklumen_i18n::Texts;

/// What the app wants to hear about the start.
pub struct Started {
    /// Right after the first frame was handed to the screen.
    pub first_frame: Box<dyn FnOnce()>,
    /// Right after the gate frame of `contracts.md` 5.3, or after a frame that shows that one of its
    /// inputs cannot be read, so that it will never come.
    pub settled: Box<dyn FnOnce(Gate)>,
    /// The page that opens first.
    pub page: Page,
    /// Seconds from UTC to the time of this PC now, for the times that Users shows.
    pub utc_offset: fn() -> i64,
    /// Writes a file that the user chose, such as a copy of the history. The view itself writes
    /// nothing.
    pub save_file: fn(&std::path::Path, &[u8]) -> std::io::Result<()>,
}

/// Why the start is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The real list of processes, processor and memory are on the screen.
    RealData,
    /// One of them cannot be read.
    Missing,
}

/// The content of the main window.
pub struct MainView {
    source: Arc<dyn ProbeSource>,
    texts: Arc<Texts>,
    first_frame: Option<Box<dyn FnOnce()>>,
    settled: Option<Box<dyn FnOnce(Gate)>>,
    page: Page,
    /// How the table on Processes is sorted, and what is selected and opened in it.
    table: processes::View,
    actions: Arc<dyn Actions>,
    /// The question before a task is ended (`system.md` 10.2).
    question: Option<processes::Target>,
    /// What came of the last action, under the commands.
    note: Option<String>,
    /// The search field in the title bar (`system.md` 5.2, 10.7).
    search: Entity<InputState>,
    /// The window itself, so that its keys work before anything else has the focus.
    focus: FocusHandle,
    /// The table of Processes, for its keys.
    table_focus: FocusHandle,
    /// The question before a task is ended: Enter presses its main button.
    question_focus: FocusHandle,
    /// The menu of a row, while it is open, and its keys.
    menu: Option<menu::Open>,
    menu_focus: FocusHandle,
    /// Where the selected row was drawn last.
    row_bounds: menu::RowBounds,
    /// Keeps the row with the focus in view.
    scroll: UniformListScrollHandle,
    /// The last minute, for the charts of Performance (`system.md` 11.2).
    recent: crate::performance::Recent,
    /// The device that Performance opened last.
    last_perf: PerfView,
    /// The service selected on Services, by the name Windows uses.
    service: Option<Arc<str>>,
    service_scroll: UniformListScrollHandle,
    /// How Details is sorted, and the process selected in it.
    details: crate::details::View,
    details_scroll: UniformListScrollHandle,
    /// The first row of Details on the screen when the demand was made.
    details_top: usize,
    /// Who is selected and opened on Users.
    users: crate::users::View,
    utc_offset: fn() -> i64,
    /// The list of Startup apps, asked for when the page opens.
    startup: crate::startup_apps::Asked,
    /// What App history shows, asked for when the page opens.
    app_history: crate::app_history::Asked,
    /// What Look back shows, asked for when the page opens.
    look_back: crate::look_back::Asked,
    /// The last hour on the calm page Now.
    now_hour: crate::look_back::Asked,
    /// How the last "Save a copy" went.
    copying: crate::settings::Copying,
    /// The choice of an app that is not to be recorded.
    picking: crate::settings::Picking,
    save_file: fn(&std::path::Path, &[u8]) -> std::io::Result<()>,
    /// What Settings changes of the history, and what App history reads of it.
    history: Arc<dyn HistoryControl>,
    /// The question before history is deleted.
    history_ask: Option<crate::settings::Ask>,
    _news: Task<()>,
    _search: Subscription,
}

/// The names under which the keys of the window, of a table and of a question are bound.
pub(crate) const KEYS: &str = "Tasklumen";
pub(crate) const TABLE: &str = "Table";
pub(crate) const QUESTION: &str = "Question";
pub(crate) use menu::MENU;

impl MainView {
    pub fn new(
        source: Arc<dyn ProbeSource>,
        actions: Arc<dyn Actions>,
        history: Arc<dyn HistoryControl>,
        texts: Arc<Texts>,
        started: Started,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Left or right to left as the texts read, not as the language of Windows: until the
        // translations come, a Hebrew Windows shows English texts from left to right.
        gpui_kit::base::LayoutDirection::from_locale(&texts.language()).set_global(cx);
        // Light or dark as chosen in Windows, also when that changes while the window is open.
        Theme::sync_system_appearance(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
        let news = source.subscribe(Consumer::Window);
        let news = cx.spawn(async move |this, cx| {
            // One message can stand for several changes: whoever draws looks at the latest.
            while news.recv().await.is_ok() {
                let shown = this.update(cx, |this, cx| {
                    if let Some(snapshot) = this.source.latest() {
                        this.recent.push(&snapshot);
                    }
                    this.take_answers();
                    this.ask_app_history(cx);
                    this.ask_look(look_back::Look::Back, cx);
                    this.ask_look(look_back::Look::Hour, cx);
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        });
        let placeholder = texts.text("search", &[]).unwrap_or_default();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .clean_on_escape()
        });
        let typed = cx.subscribe_in(&search, window, |this, search, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = search.read(cx).value().to_string();
                this.filter(value, cx);
            }
        });
        let (focus, table_focus) = (cx.focus_handle(), cx.focus_handle());
        // The content of the first page has the keyboard: on Processes the table.
        window.focus(
            if matches!(
                started.page,
                Page::Processes
                    | Page::Startup
                    | Page::Users
                    | Page::Details
                    | Page::Services
                    | Page::LookBack
            ) {
                &table_focus
            } else {
                &focus
            },
            cx,
        );
        let mut recent = crate::performance::Recent::default();
        if let Some(snapshot) = source.latest() {
            recent.push(&snapshot);
        }
        let last_perf = match started.page {
            Page::Performance(view) => view,
            _ => PerfView::Cpu,
        };
        let mut view = Self {
            source,
            texts,
            first_frame: Some(started.first_frame),
            settled: Some(started.settled),
            page: started.page,
            table: processes::View::default(),
            actions,
            question: None,
            note: None,
            search,
            focus,
            table_focus,
            question_focus: cx.focus_handle(),
            menu: None,
            menu_focus: cx.focus_handle(),
            row_bounds: menu::RowBounds::default(),
            scroll: UniformListScrollHandle::new(),
            recent,
            last_perf,
            service: None,
            service_scroll: UniformListScrollHandle::new(),
            details: crate::details::View::default(),
            details_scroll: UniformListScrollHandle::new(),
            details_top: 0,
            users: crate::users::View::default(),
            utc_offset: started.utc_offset,
            copying: crate::settings::Copying::Idle,
            picking: crate::settings::Picking::Closed,
            save_file: started.save_file,
            startup: crate::startup_apps::Asked::default(),
            app_history: crate::app_history::Asked::default(),
            look_back: crate::look_back::Asked::default(),
            now_hour: crate::look_back::Asked {
                range: 0,
                ..crate::look_back::Asked::default()
            },
            history,
            history_ask: None,
            _news: news,
            _search: typed,
        };
        view.demand();
        if view.page == Page::Startup {
            view.ask_startup();
        }
        view.app_history.wanted = true;
        view.ask_app_history(cx);
        view.look_back.wanted = true;
        view
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_menu(window, cx);
        if self.page == Page::Details {
            self.follow_details_scroll();
        }
        let snapshot = self.source.latest();
        let snapshot = snapshot.as_deref();
        if let Some(report) = self.first_frame.take() {
            // The callback runs before the frame is presented. The task it starts runs after the
            // UI thread has finished with the frame.
            window.on_next_frame(move |_, cx| cx.spawn(async move |_| report()).detach());
        }
        let gate = snapshot.and_then(|snapshot| {
            if now::has_real_data(snapshot) {
                Some(Gate::RealData)
            } else if now::cannot_have_real_data(snapshot) {
                Some(Gate::Missing)
            } else {
                None
            }
        });
        if let Some(gate) = gate
            && let Some(settled) = self.settled.take()
        {
            window.on_next_frame(move |_, cx| cx.spawn(async move |_| settled(gate)).detach());
        }

        let palette = Tokens::get().system(cx.theme().mode.is_dark()).clone();
        // The table is made once a frame: the page and the hits in the search field share it.
        let table = (self.page == Page::Processes || !self.table.filter.is_empty())
            .then(|| processes::table(snapshot, &self.table, &self.texts))
            .flatten();
        let hits = table
            .as_ref()
            .filter(|_| !self.table.filter.trim().is_empty())
            .map(|table| table.count.clone());
        let page = match self.page {
            Page::Processes => self
                .processes_page(snapshot, table, &palette, cx)
                .into_any_element(),
            Page::Performance(view) => self.performance_page(view, snapshot, &palette, window, cx),
            Page::Startup => self.startup_page(&palette, window, cx),
            Page::Users => self.users_page(snapshot, &palette, window, cx),
            Page::Details => self.details_page(snapshot, &palette, window, cx),
            Page::Services => self.services_page(snapshot, &palette, window, cx),
            Page::AppHistory => self.app_history_page(&palette, window, cx),
            Page::LookBack => self.look_back_page(&palette, window, cx),
            Page::Settings => self.settings_page(&palette, window, cx),
            _ => self
                .now_page(snapshot, &palette, window, cx)
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .key_context(KEYS)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &crate::Search, window, cx| {
                this.search
                    .update(cx, |search, cx| search.focus(window, cx));
            }))
            .on_action(cx.listener(Self::next_page))
            .on_action(cx.listener(Self::previous_page))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(|this, _: &crate::Back, window, cx| {
                this.leave_look_back(window, cx);
            }))
            .bg(palette.mica_flat)
            .text_color(palette.ink)
            .child(self.title_bar(snapshot, hits, &palette, window, cx))
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(self.pages(&palette, cx))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(palette.layer)
                            .border_t_1()
                            .border_l_1()
                            .border_color(palette.rule)
                            .rounded_tl(px(8.))
                            .child(page),
                    ),
            )
            .children(self.menu(&palette, cx))
    }
}

impl MainView {
    /// The page on the screen.
    pub fn page(&self) -> Page {
        self.page
    }

    /// Opens a page that another program asked for, as if the user had chosen it in the list.
    pub fn go_to(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.open_page(page, window, cx);
    }

    /// The page Now (`system.md` 7 to 9).
    fn now_page(
        &self,
        snapshot: Option<&Snapshot>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // Calm: the last hour, minute by minute (form H).
        let hour = snapshot
            .filter(|now| {
                now::verdict(Some(now)).state == tasklumen_core::rules::VerdictState::Calm
            })
            .and_then(|now| self.now_hour(now, palette, window, cx));
        let tokens = Tokens::get();
        let palette = palette.clone();
        let sentence = now::sentence(snapshot, &self.texts);
        let block = now::block(snapshot, &self.texts);
        let readings = now::readings(snapshot, &self.texts);
        let verdict = now::verdict(snapshot);
        let outlined = now::outlined(&verdict);
        let chart = now::chart(snapshot, &self.texts);
        // The face of the stroke at size 40 (`system.md` 8.1). Early or ended, there is no light.
        let light = (!outlined && verdict.state == tasklumen_core::rules::VerdictState::Finding)
            .then_some((palette.lit, 5.));
        // The steps of size and the picture of `system.md` 7 and 8 come with the pictures.
        let words = tokens.role("sentence-40");
        let lead = tokens.role("lead");
        let body = tokens.role("body");
        let small = tokens.role("small");
        let value = tokens.role("value-l");
        let text = |role: crate::theme::TypeRole| {
            div()
                .font_family(role.family)
                .font_weight(role.weight)
                .text_size(role.size)
                .line_height(role.line)
        };

        let mut words_block = v_flex().items_start().w(px(420.)).max_w_full();
        if let Some(state) = &block.state {
            words_block = words_block.child(
                text(body)
                    .font_weight(body.strong)
                    .mb(px(8.))
                    .child(state.clone()),
            );
        }
        if let Some(reason) = &block.reason {
            words_block = words_block.child(
                text(lead).children(
                    reason
                        .paragraphs
                        .iter()
                        .map(|spans| paragraph(spans, lead.strong, palette.rule_strong)),
                ),
            );
        }
        if matches!(
            now::verdict(snapshot).state,
            tasklumen_core::rules::VerdictState::Calm
        ) {
            for note in &block.also {
                words_block = words_block.child(
                    text(body).text_color(palette.ink_2).mb(px(8.)).children(
                        note.paragraphs
                            .iter()
                            .map(|spans| paragraph(spans, body.strong, palette.rule_strong)),
                    ),
                );
            }
        }
        if let Some(sure) = &block.sure {
            words_block = words_block.child(
                text(body)
                    .mt(px(8.))
                    .text_color(palette.ink_3)
                    .child(sure.clone()),
            );
        }
        if let Some((count, needed)) = block.progress {
            let label = self
                .texts
                .text(
                    "checking-progress",
                    &[
                        ("count", tasklumen_i18n::Value::Number(f64::from(count))),
                        ("needed", tasklumen_i18n::Value::Number(f64::from(needed))),
                    ],
                )
                .unwrap_or_default();
            words_block = words_block.child(text(lead).child(label)).child(
                h_flex()
                    .mt(px(12.))
                    .gap(px(4.))
                    .children((0..needed.min(20)).map(|step| {
                        let done = step < count;
                        div()
                            .w(px(24.))
                            .h(px(6.))
                            .border_1()
                            .border_color(palette.control_edge)
                            .bg(if done { palette.ink_2 } else { palette.layer })
                    })),
            );
        }
        if let Some(button) = &block.button {
            let settings = button.settings();
            let face = if button.outlined {
                div()
                    .border_1()
                    .border_color(palette.control_edge)
                    .text_color(palette.ink)
            } else {
                div().bg(palette.accent).text_color(on(palette.accent))
            };
            words_block = words_block.child(
                face.id("now-button")
                    .mt(px(24.))
                    .h(px(36.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .font_family(body.family)
                    .text_size(body.size)
                    .font_weight(body.strong)
                    .cursor_pointer()
                    // The other buttons lead to pages, which come with the window around the pages.
                    .on_click(move |_, _, cx| {
                        if let Some(link) = settings {
                            cx.open_url(link.uri());
                        }
                    })
                    .child(button.label.clone()),
            );
        }
        if let Some(note) = &block.note {
            words_block = words_block.child(
                text(small)
                    .mt(px(8.))
                    .text_color(palette.ink_2)
                    .child(note.clone()),
            );
        }
        if let Some(second) = &block.second {
            words_block = words_block.child(
                text(body)
                    .mt(px(8.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .text_color(palette.ink_2)
                    .child(second.clone()),
            );
        }

        let also = (!block.also.is_empty()
            && !matches!(
                now::verdict(snapshot).state,
                tasklumen_core::rules::VerdictState::Calm
                    | tasklumen_core::rules::VerdictState::Checking
            ))
        .then(|| {
            let word = self.texts.text("also", &[]).unwrap_or_default();
            h_flex()
                .items_start()
                .gap(px(8.))
                .child(text(body).font_weight(body.strong).child(word))
                .child(v_flex().children(block.also.iter().map(|finding| {
                    text(body).text_color(palette.ink_2).children(
                        finding
                            .paragraphs
                            .iter()
                            .map(|spans| paragraph(spans, body.strong, palette.rule_strong)),
                    )
                })))
        });

        let strip =
            h_flex()
                .w_full()
                .items_start()
                .pt(px(16.))
                .border_t_1()
                .border_color(palette.rule)
                .gap(px(16.))
                .children(readings.into_iter().map(|reading| {
                    let tube = div()
                        .w(px(6.))
                        .h(px(36.))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .bg(palette.slot)
                        .border_1()
                        .border_color(palette.slot_edge)
                        .children(reading.fill.map(|fill| {
                            div()
                                .w_full()
                                .h(px((34. * fill.clamp(0., 1.)).max(1.)))
                                .bg(palette.column)
                        }));
                    h_flex()
                        .flex_1()
                        .items_start()
                        .gap(px(10.))
                        .child(tube)
                        .child(
                            v_flex()
                                .child(text(small).text_color(palette.ink_2).child(reading.name))
                                .child(text(value).child(reading.value))
                                .children(reading.detail.map(|detail| {
                                    text(small).text_color(palette.ink_3).child(detail)
                                })),
                        )
                }));

        v_flex()
            .size_full()
            .items_start()
            .text_left()
            .p(px(40.))
            .gap(px(24.))
            .text_color(palette.ink)
            .child(
                v_flex()
                    .w_full()
                    .items_start()
                    .font_family(words.family)
                    .font_weight(words.weight)
                    .text_size(words.size)
                    .line_height(words.line)
                    .children(sentence.paragraphs.iter().map(|spans| {
                        div().w_full().child(lit_paragraph(
                            spans,
                            words.strong,
                            palette.rule_strong,
                            light,
                        ))
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_end()
                    .gap(px(40.))
                    .child(words_block)
                    .children(chart.map(|chart| picture(chart, outlined, &palette, small, value))),
            )
            .children(hour)
            .child(div().flex_grow(1.))
            .children(also)
            .child(strip)
    }
}

/// The columns of the apps, or one reading over the last minute, on a common ground line
/// (`system.md` 8.2 and 8.3).
fn picture(
    chart: now::Chart,
    outlined: bool,
    palette: &crate::theme::Palette,
    small: crate::theme::TypeRole,
    value: crate::theme::TypeRole,
) -> gpui_kit::AnyElement {
    const HEIGHT: f32 = 200.;
    let text = |role: crate::theme::TypeRole| {
        div()
            .font_family(role.family)
            .text_size(role.size)
            .line_height(role.line)
    };
    let fill = |lit: bool, hollow: bool| {
        let column = div().w(px(9.));
        if hollow || outlined {
            column.border_1().border_color(if lit {
                palette.ink_2
            } else {
                palette.control_edge
            })
        } else if lit {
            column
                .bg(palette.lit)
                .border_r(px(2.))
                .border_color(palette.lit_edge)
        } else {
            column.bg(palette.column)
        }
    };
    match chart {
        now::Chart::Columns(bars) => h_flex()
            .flex_1()
            .items_start()
            .children(bars.into_iter().map(|bar| {
                let height = (HEIGHT * bar.height).max(1.);
                v_flex()
                    .flex_1()
                    .min_w(px(64.))
                    .max_w(px(112.))
                    .child(
                        div()
                            .h(px(HEIGHT))
                            .flex()
                            .flex_col()
                            .justify_end()
                            .border_b_1()
                            .border_color(palette.rule_strong)
                            .child(fill(bar.lit, bar.hollow).h(px(height))),
                    )
                    .child(
                        text(value)
                            .mt(px(6.))
                            .font_weight(if bar.lit { value.strong } else { value.weight })
                            .text_color(palette.ink)
                            .pr(px(12.))
                            .child(bar.value),
                    )
                    .child(
                        text(small)
                            .pr(px(12.))
                            .text_color(palette.ink_2)
                            .child(bar.name),
                    )
            }))
            .into_any_element(),
        now::Chart::Series { values, limit, now } => {
            let last = values.len().saturating_sub(1);
            let columns = h_flex()
                .h(px(HEIGHT))
                .items_end()
                .gap(px(2.))
                .border_b_1()
                .border_color(palette.rule_strong)
                .children(values.into_iter().enumerate().map(|(at, share)| {
                    let newest = at == last;
                    match share {
                        Some(share) => fill(newest, false)
                            .w(px(if newest { 6. } else { 2. }))
                            .h(px((HEIGHT * share).max(1.))),
                        None => div().w(px(2.)),
                    }
                }));
            let line = limit.map(|(at, words)| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(HEIGHT * at))
                    .border_t_1()
                    .border_color(palette.ink_2)
                    .child(
                        text(small)
                            .absolute()
                            .bottom(px(3.))
                            .left_0()
                            .px(px(4.))
                            .bg(palette.layer)
                            .text_color(palette.ink_2)
                            .child(words),
                    )
            });
            v_flex()
                .flex_1()
                .items_end()
                .child(div().relative().child(columns).children(line))
                .child(text(value).mt(px(6.)).font_weight(value.strong).child(now))
                .into_any_element()
        }
    }
}

/// Black or white, whichever reads better on a face of this colour.
fn on(face: Hsla) -> Hsla {
    if face.l > 0.6 {
        gpui_kit::black()
    } else {
        gpui_kit::white()
    }
}

/// One paragraph of the sentence. The subject, the word for a resource and the name of an app are
/// strong; a resource also has a thin line (`system.md` 7).
fn paragraph(spans: &[tasklumen_i18n::Span], strong: FontWeight, line: Hsla) -> StyledText {
    lit_paragraph(spans, strong, line, None)
}

/// The same, with the line of the light under the lit words: `(colour, thickness)`.
fn lit_paragraph(
    spans: &[tasklumen_i18n::Span],
    strong: FontWeight,
    line: Hsla,
    light: Option<(Hsla, f32)>,
) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        if span.lit || span.res || span.app || span.strong {
            let underline = match (span.lit, light) {
                (true, Some((colour, thickness))) => Some(UnderlineStyle {
                    thickness: px(thickness),
                    color: Some(colour),
                    ..Default::default()
                }),
                _ => span.res.then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(line),
                    ..Default::default()
                }),
            };
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: Some(strong),
                    underline,
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

/// For the tests: the sentence as it stands on the screen.
#[cfg(test)]
fn sentence_of(view: &MainView) -> tasklumen_i18n::Sentence {
    now::sentence(view.source.latest().as_deref(), &view.texts)
}

mod app_history;
mod details;
mod keys;
mod look_back;
mod menu;
mod pages;
mod performance;
mod services;
mod settings;
mod startup_apps;
mod title_bar;
mod users;

#[cfg(test)]
mod tests;
