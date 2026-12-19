//! The list of pages at the start of the window, and the page Processes (`system.md` 5.3 and 10).

use super::MainView;
use crate::{
    processes::{self, Kind, Measure},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText, UnderlineStyle,
    Window, canvas,
    component::{h_flex, v_flex},
    div, px, uniform_list,
};
use std::rc::Rc;
use tasklumen_core::model::{
    Column, ColumnSet, Consumer, Demand, Page, PerfView, RowRef, SignalSet, Snapshot, Surface,
};

/// The pages that are built. The others join the list when they are.
pub(super) const PAGES: [(Page, &str); 8] = [
    (Page::Now, "nav-now"),
    (Page::Processes, "nav-processes"),
    (Page::Performance(PerfView::Cpu), "nav-performance"),
    (Page::AppHistory, "nav-history"),
    (Page::Startup, "nav-startup"),
    (Page::Users, "nav-users"),
    (Page::Details, "nav-details"),
    (Page::Services, "nav-services"),
];

/// Whether two pages are the same entry of the list: Performance is one, whatever device it shows.
/// Look back stands behind Now, which stays selected.
pub(super) fn same(a: Page, b: Page) -> bool {
    match (a, b) {
        (Page::Performance(_), Page::Performance(_)) => true,
        (Page::LookBack, Page::Now) | (Page::Now, Page::LookBack) => true,
        _ => a == b,
    }
}

/// A row of the table, 32 high (`system.md` 10.5).
const ROW: f32 = 32.;
/// The width of the sorted column with its bars, and of a narrow one.
const WIDE: f32 = 256.;
const NARROW: f32 = 80.;
/// The box of a number in the sorted column.
const NUMBER: f32 = 80.;
/// The margins at the start and the end (`system.md` 5.4).
pub(super) const M: f32 = 48.;
const R: f32 = 40.;

fn text(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

impl MainView {
    /// Opens a page, and tells the probe what it shows from now on.
    pub(super) fn show(&mut self, page: Page) {
        // The list of Startup apps is read again each time the page opens.
        if page == Page::Startup && self.page != Page::Startup {
            self.ask_startup();
        }
        // So is App history; until its answer comes, the last one stays.
        if page == Page::AppHistory && self.page != Page::AppHistory {
            self.app_history.wanted = true;
        }
        if page == Page::LookBack && self.page != Page::LookBack {
            self.look_back.wanted = true;
        }
        self.page = page;
        if let Page::Performance(view) = page {
            self.last_perf = view;
        }
        self.demand();
    }

    /// The page an entry of the list opens: Performance opens with the device that was open last.
    pub(super) fn entry_page(&self, page: Page) -> Page {
        match page {
            Page::Performance(_) => Page::Performance(self.last_perf),
            _ => page,
        }
    }

    /// Opens a page from the list or the keys. Its content gets the keyboard.
    pub(super) fn open_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.show(page);
        self.ask_app_history(cx);
        self.ask_look(super::look_back::Look::Back, cx);
        self.ask_look(super::look_back::Look::Hour, cx);
        let _ = self.close_menu(window, cx);
        window.focus(
            if matches!(
                page,
                Page::Processes
                    | Page::Startup
                    | Page::Users
                    | Page::Details
                    | Page::Services
                    | Page::LookBack
            ) {
                &self.table_focus
            } else {
                &self.focus
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn demand(&self) {
        let columns = match self.page {
            Page::Processes => Measure::ALL
                .iter()
                .fold(ColumnSet::of(&[Column::Name]), |set, measure| {
                    set.with(measure.column())
                }),
            // "Busiest right now" needs the column of its device.
            Page::Performance(view) => {
                ColumnSet::of(&[Column::Name]).with(crate::performance::measure(view).column())
            }
            Page::Users => ColumnSet::of(&[
                Column::Name,
                Column::Session,
                Column::Cpu,
                Column::Memory,
                Column::Disk,
                Column::Network,
            ]),
            Page::Details => ColumnSet::of(&[
                Column::Name,
                Column::Pid,
                Column::Status,
                Column::User,
                Column::Description,
                Column::Cpu,
                Column::CpuTime,
                Column::Memory,
            ]),
            _ => ColumnSet::EMPTY,
        };
        let rows = match self.page {
            Page::Processes => processes::shown(self.source.latest().as_deref(), &self.table)
                .into_iter()
                .collect(),
            Page::Details => crate::details::shown(
                self.source.latest().as_deref(),
                &self.details,
                &self.table.filter,
                self.details_top,
                &self.texts,
            )
            .into_iter()
            .collect(),
            _ => Default::default(),
        };
        self.source.set_demand(
            Consumer::Window,
            Demand {
                surface: Surface::Visible,
                page: self.page,
                columns,
                rows,
                signals: SignalSet::EMPTY,
            },
        );
    }

    /// The list of pages: icon space, word, and a bar in the accent colour at the open one. Settings
    /// stands at the bottom, after the free space (`system.md` 5.3).
    pub(super) fn pages(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let entry = |page: Page, id: &'static str| {
            let body = Tokens::get().role("body");
            let selected = same(self.page, page);
            let word = self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
            h_flex()
                .id(id)
                .h(px(36.))
                .px(px(10.))
                .gap(px(12.))
                .rounded(px(4.))
                .cursor_pointer()
                .font_family(body.family)
                .text_size(body.size)
                .font_weight(if selected { body.strong } else { body.weight })
                .text_color(if selected { palette.ink } else { palette.ink_2 })
                .when_selected(selected, palette)
                .hover(|style| style.bg(palette.well))
                .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(if selected {
                    palette.accent
                } else {
                    gpui_kit::transparent_black()
                }))
                .child(word)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_page(this.entry_page(page), window, cx);
                }))
        };
        let list: Vec<_> = PAGES
            .into_iter()
            .map(|(page, id)| entry(page, id))
            .collect();
        let settings = entry(Page::Settings, "nav-settings");
        v_flex()
            .w(px(184.))
            .h_full()
            .pt(px(4.))
            .pb(px(8.))
            .px(px(8.))
            .gap(px(2.))
            .children(list)
            .child(div().flex_1())
            .child(settings)
    }

    /// The page Processes: a sentence about what is selected, the head with the totals, the rows.
    pub(super) fn processes_page(
        &self,
        snapshot: Option<&Snapshot>,
        table: Option<processes::Table>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tokens = Tokens::get();
        let (title, small, body, value) = (
            tokens.role("title"),
            tokens.role("small"),
            tokens.role("body"),
            tokens.role("value"),
        );
        let Some(table) = table else {
            return v_flex()
                .p(px(48.))
                .child(
                    text(body)
                        .text_color(palette.ink_2)
                        .child(self.texts.text("short-checking", &[]).unwrap_or_default()),
                )
                .into_any_element();
        };
        let table = Rc::new(table);
        // The selected row tells where it is drawn this time; until then nobody knows.
        self.row_bounds.set(None);
        let row_bounds = self.row_bounds.clone();
        let heads = h_flex()
            .w_full()
            .h(px(56.))
            .pl(px(M))
            .pr(px(R))
            .border_b_1()
            .border_color(palette.rule_strong)
            .child(
                v_flex()
                    .id("head-name")
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .pt(px(8.))
                    .cursor_pointer()
                    .child(
                        text(small)
                            .text_color(palette.ink_2)
                            .child(table.name.clone()),
                    )
                    .child(text(value).child(table.count.clone()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.table.sort = None;
                        cx.notify();
                    })),
            )
            .children(table.heads.iter().map(|head| {
                let measure = head.measure;
                // The sorted column writes its total where its numbers stand, on its band.
                let column = v_flex()
                    .id(head.name.clone())
                    .flex_none()
                    .h_full()
                    .w(px(if head.sorted { WIDE } else { NARROW }))
                    .pt(px(8.))
                    .cursor_pointer();
                let column = if head.sorted {
                    column.bg(palette.well).items_start()
                } else {
                    column.items_end().hover(|style| style.bg(palette.well))
                };
                column
                    .child(
                        text(small)
                            .text_color(palette.ink_2)
                            .when_sorted(head.sorted)
                            .font_weight(if head.sorted {
                                small.strong
                            } else {
                                small.weight
                            })
                            .child(if head.sorted {
                                format!("{} ↓", head.name)
                            } else {
                                head.name.clone()
                            }),
                    )
                    .child(
                        text(value)
                            .font_weight(value.strong)
                            .when_sorted(head.sorted)
                            .child(head.total.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.table.sort = Some(measure);
                        cx.notify();
                    }))
            }));

        let view = cx.entity().downgrade();
        let rows_table = table.clone();
        let colours = palette.clone();
        let rows = uniform_list("processes", table.rows.len(), move |range, _, _| {
            let palette = &colours;
            range
                .map(|at| {
                    let row = &rows_table.rows[at];
                    let id = row.id;
                    let (view, menu_view) = (view.clone(), view.clone());
                    let drawn = row.selected.then(|| {
                        let bounds = row_bounds.clone();
                        canvas(move |at, _, _| bounds.set(Some(at)), |_, _, _, _| {})
                            .absolute()
                            .size_full()
                    });
                    let name = match row.kind {
                        Kind::Section => text(body).font_weight(body.strong).child(format!(
                            "{} {}",
                            row.name,
                            row.detail.clone().unwrap_or_default()
                        )),
                        _ => h_flex()
                            .gap(px(8.))
                            .min_w_0()
                            .pl(px(if row.kind == Kind::Process { 28. } else { 0. }))
                            .child(div().w(px(16.)).text_color(palette.ink_3).child(
                                match row.open {
                                    Some(true) => "▾",
                                    Some(false) => "▸",
                                    None => "",
                                },
                            ))
                            .child(
                                text(body)
                                    .truncate()
                                    .font_weight(if row.lit { body.strong } else { body.weight })
                                    .child(found(&row.name, row.found.clone(), palette)),
                            )
                            .children(
                                row.detail.clone().map(|detail| {
                                    text(small).text_color(palette.ink_3).child(detail)
                                }),
                            ),
                    };
                    let cells = row.cells.iter().zip(&rows_table.heads).map(|(cell, head)| {
                        let number = text(body)
                            .w(px(if head.sorted { NUMBER } else { NARROW }))
                            .flex_none()
                            .text_right()
                            .font_weight(if cell.top { body.strong } else { body.weight })
                            .text_color(if cell.zero {
                                palette.ink_3
                            } else {
                                palette.ink
                            })
                            .child(if cell.partial {
                                format!("{}+", cell.text)
                            } else {
                                cell.text.clone()
                            });
                        if !head.sorted {
                            return h_flex().flex_none().w(px(NARROW)).child(number);
                        }
                        let bar = cell.bar.map(|share| {
                            let face = if row.lit {
                                div()
                                    .bg(palette.lit)
                                    .border_1()
                                    .border_color(palette.lit_edge)
                            } else if row.kind == Kind::Process {
                                div().bg(palette.column_2)
                            } else {
                                div().bg(palette.column)
                            };
                            face.h(px(if row.kind == Kind::Process { 6. } else { 12. }))
                                .w(px(((WIDE - NUMBER - 40.) * share).max(1.)))
                        });
                        h_flex()
                            .flex_none()
                            .w(px(WIDE))
                            .h_full()
                            .pr(px(12.))
                            .gap(px(14.))
                            .bg(palette.well)
                            .child(number)
                            .child(h_flex().flex_1().children(bar))
                    });
                    h_flex()
                        .id(at)
                        .w_full()
                        .h(px(ROW))
                        .pl(px(M))
                        .pr(px(R))
                        .when_row_selected(row.selected, palette)
                        .when_section(row.kind == Kind::Section, palette)
                        .children(drawn)
                        .child(h_flex().flex_1().min_w_0().overflow_hidden().child(name))
                        .children(cells)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                window.focus(&this.table_focus, cx);
                                if let Some(id) = id {
                                    this.choose(id);
                                    cx.notify();
                                }
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            let _ = menu_view.update(cx, |this, cx| {
                                window.focus(&this.table_focus, cx);
                                if let Some(id) = id {
                                    if this.table.selected != Some(id) {
                                        this.select(Some(id));
                                    }
                                    this.open_menu(event.position, window, cx);
                                }
                            });
                        })
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .w_full();
        // While filtering, the link stands 12 px under the last hit; without a filter the list
        // reaches the bottom of the window.
        let rows = if table.show_all.is_some() {
            rows.h(px(ROW * table.rows.len() as f32))
                .flex_shrink(1.)
                .min_h_0()
        } else {
            rows.flex_1()
        };
        let show_all = table.show_all.clone().map(|label| {
            div()
                .id("show-all")
                .ml(px(M))
                .mt(px(12.))
                .cursor_pointer()
                .font_family(body.family)
                .text_size(body.size)
                .text_color(palette.accent)
                .hover(|style| style.underline())
                .child(label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search
                        .update(cx, |search, cx| search.clean(window, cx));
                }))
        });

        let commands = self.commands(snapshot, palette, cx);
        let question = self.question(palette, cx);
        v_flex()
            .relative()
            .size_full()
            .items_start()
            .key_context(super::TABLE)
            .track_focus(&self.table_focus)
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::first))
            .on_action(cx.listener(Self::last))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::shut))
            .on_action(cx.listener(Self::end_task))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::menu_from_keys))
            .on_key_down(cx.listener(Self::type_into_filter))
            .child(
                text(title)
                    .w_full()
                    .text_left()
                    .pl(px(M))
                    .pr(px(R))
                    .pt(px(24.))
                    .child(table.title.clone()),
            )
            .child(commands)
            .child(heads)
            .child(rows)
            .children(show_all)
            .children(question)
            .into_any_element()
    }

    /// "Ask to close" and "End task" for what is selected, and what came of the last action.
    fn commands(
        &self,
        snapshot: Option<&Snapshot>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let small = Tokens::get().role("small");
        let target = self
            .table
            .selected
            .and_then(|selected| processes::target(snapshot, selected, &self.texts));
        let word = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let ask = target.clone().filter(|target| target.closable);
        let end = target.clone().filter(|target| !target.windows);
        h_flex()
            .w_full()
            .pl(px(M))
            .pr(px(R))
            .pt(px(12.))
            .pb(px(16.))
            .gap(px(8.))
            .child(
                button(
                    "ask",
                    word("processes-ask-close"),
                    ask.is_some(),
                    false,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(target) = &ask {
                        this.ask_to_close(target);
                        cx.notify();
                    }
                })),
            )
            // A part of Windows is not ended from here: the words stand where the button would.
            .child(if target.as_ref().is_some_and(|target| target.windows) {
                text(small)
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .text_color(palette.ink_2)
                    .child(word("processes-part-of-windows"))
                    .into_any_element()
            } else {
                button("end", word("processes-end"), end.is_some(), false, palette)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(end) = end.clone() {
                            this.ask_before_end(end, window, cx);
                        }
                    }))
                    .into_any_element()
            })
            .children(
                self.note
                    .clone()
                    .map(|note| text(small).text_color(palette.ink_2).child(note)),
            )
    }

    /// The question before a task is ended: one sentence, one reason, the safe way first.
    pub(super) fn question(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let target = self.question.clone()?;
        let tokens = Tokens::get();
        let (title, body) = (tokens.role("title"), tokens.role("body"));
        let texts = &self.texts;
        let app = || tasklumen_i18n::Value::Text(target.name.clone());
        let word = |id: &str| texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let heading = texts
            .text("end-title", &[("app", app())])
            .unwrap_or_default();
        let reason = word(if target.windows {
            "end-text-windows"
        } else {
            "end-text"
        });
        let ask = target.clone();
        let end = target.clone();
        let mut buttons = h_flex().gap(px(8.)).pt(px(24.));
        if target.closable {
            buttons = buttons.child(
                button("q-ask", word("processes-ask-close"), true, true, palette)
                    .h(px(36.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.question = None;
                        window.focus(&this.table_focus, cx);
                        this.ask_to_close(&ask);
                        cx.notify();
                    })),
            );
        }
        let cancel = button(
            "q-cancel",
            word("end-cancel"),
            true,
            !target.closable,
            palette,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.question = None;
            window.focus(&this.table_focus, cx);
            cx.notify();
        }));
        let finish = button("q-end", word("processes-end"), true, false, palette).on_click(
            cx.listener(move |this, _, window, cx| {
                this.question = None;
                window.focus(&this.table_focus, cx);
                this.end(&end);
                cx.notify();
            }),
        );
        // The buttons of a question are 36 high (`system-pages.md` 2.9).
        let (cancel, finish) = (cancel.h(px(36.)), finish.h(px(36.)));
        buttons = if target.closable {
            buttons.child(finish).child(cancel)
        } else {
            buttons.child(cancel).child(finish)
        };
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
                        .child(text(title).child(heading))
                        .child(
                            text(body)
                                .pt(px(8.))
                                .text_color(palette.ink_2)
                                .child(reason),
                        )
                        .child(buttons),
                )
                .into_any_element(),
        )
    }

    pub(super) fn ask_to_close(&mut self, target: &processes::Target) {
        let app = tasklumen_i18n::Value::Text(target.name.clone());
        self.note = match self.actions.ask_to_close(&target.ids) {
            Ok(()) => self.texts.text("now-asked", &[("app", app)]),
            Err(_) => self.texts.text("processes-ask-none", &[]),
        };
    }

    pub(super) fn end(&mut self, target: &processes::Target) {
        let failed = target
            .ids
            .iter()
            .filter(|id| {
                !matches!(
                    self.actions.end(**id),
                    Ok(()) | Err(tasklumen_core::model::Refused::Ended)
                )
            })
            .count();
        let app = tasklumen_i18n::Value::Text(target.name.clone());
        self.note = (failed > 0)
            .then(|| self.texts.text("end-failed", &[("app", app)]))
            .flatten();
        if failed == 0 {
            self.select(None);
        }
    }

    /// Selects a row, or none. The probe reads the program file of the selected one.
    pub(super) fn select(&mut self, id: Option<RowRef>) {
        self.table.selected = id;
        self.demand();
    }

    /// What the search field holds now. Typing on another page opens Processes, except on Details,
    /// which the field searches itself; the selection stays only if its row is still in the table
    /// (`system.md` 10.7).
    pub(super) fn filter(&mut self, value: String, cx: &mut Context<Self>) {
        self.table.filter = value;
        if self.page == Page::Details {
            self.demand();
            cx.notify();
            return;
        }
        if !self.table.filter.trim().is_empty() && self.page != Page::Processes {
            self.show(Page::Processes);
        }
        if let Some(selected) = self.table.selected {
            let snapshot = self.source.latest();
            let shown = processes::table(snapshot.as_deref(), &self.table, &self.texts)
                .is_some_and(|table| table.rows.iter().any(|row| row.id == Some(selected)));
            if !shown {
                self.select(None);
            }
        }
        cx.notify();
    }

    /// A click on a row selects it. A click on a selected app opens or closes its processes.
    fn choose(&mut self, id: RowRef) {
        if self.table.selected == Some(id)
            && let RowRef::App(group) = id
            && !self.table.open.remove(&group)
        {
            self.table.open.insert(group);
        }
        self.select(Some(id));
    }
}

/// A name with the letters that the filter found in 700, with a line of 1 px under them.
fn found(
    name: &str,
    letters: Option<std::ops::Range<usize>>,
    palette: &Palette,
) -> impl IntoElement + use<> {
    let marks = letters
        .into_iter()
        .map(|letters| {
            (
                letters,
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(palette.ink),
                        wavy: false,
                    }),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(name.to_owned()).with_highlights(marks)
}

/// A small button. The main one is filled with the accent colour; a disabled one does nothing.
pub(super) fn button(
    id: &'static str,
    label: String,
    enabled: bool,
    main: bool,
    palette: &Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    button_face(id, enabled, main, palette).child(label)
}

/// The same without its words, for a button that has an icon before them.
pub(super) fn button_face(
    id: &'static str,
    enabled: bool,
    main: bool,
    palette: &Palette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let body = Tokens::get().role("body");
    let face = div()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .font_family(body.family)
        .text_size(body.size)
        .font_weight(body.strong);
    if !enabled {
        face.border_1()
            .border_color(palette.rule)
            .text_color(palette.ink_3)
    } else if main {
        face.bg(palette.accent)
            .text_color(super::on(palette.accent))
            .cursor_pointer()
    } else {
        face.border_1()
            .border_color(palette.control_edge)
            .text_color(palette.ink)
            .cursor_pointer()
            .hover(|style| style.bg(palette.well))
    }
}

/// Small helpers that keep the drawing above readable.
/// The text of a sorted head stands in the box of the numbers below it.
trait Boxed: Sized {
    fn when_sorted(self, sorted: bool) -> Self;
}

impl<E: gpui_kit::Styled> Boxed for E {
    fn when_sorted(self, sorted: bool) -> Self {
        if sorted {
            self.w(px(NUMBER)).text_right()
        } else {
            self
        }
    }
}

trait Marks: Sized {
    fn when_selected(self, selected: bool, palette: &Palette) -> Self;
    fn when_row_selected(self, selected: bool, palette: &Palette) -> Self;
    fn when_section(self, section: bool, palette: &Palette) -> Self;
}

impl<E: gpui_kit::Styled> Marks for E {
    fn when_selected(self, selected: bool, palette: &Palette) -> Self {
        if selected {
            self.bg(palette.well)
        } else {
            self
        }
    }

    fn when_row_selected(self, selected: bool, palette: &Palette) -> Self {
        if selected {
            self.bg(palette.raise)
        } else {
            self
        }
    }

    fn when_section(self, section: bool, palette: &Palette) -> Self {
        if section {
            self.border_t_1().border_color(palette.rule)
        } else {
            self
        }
    }
}
