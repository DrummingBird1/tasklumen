//! The page Performance (`system.md` 11): the devices at the start, the sentence of the open one, its
//! charts over the last minute, and what belongs to it.

use super::{MainView, pages::M, paragraph};
use crate::{
    performance::{self, Busy, Chart, Cores, Entry, Fact, Map},
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
    component::{h_flex, tooltip::Tooltip, v_flex},
    div, px, rgb,
};
use tasklumen_core::model::{Page, PerfView, Section, Snapshot};

/// The width of the list of pages at the start of the window.
const PAGES: f32 = 184.;
/// The list of devices: its start, width, and the least gap after it (`system.md` 11.1).
const LIST_X: f32 = M - 12.;
const LIST: f32 = 176.;
const GAP: f32 = 24.;
/// From the end of the chart block to the end of the layer.
const END: f32 = 41.;
/// The column of this second with its ruler, at 100% text size.
const RULER: f32 = 56.;
/// Between the two halves below the charts.
const HALVES: f32 = 40.;
const MAP_HEIGHT: f32 = 186.;

fn words(role: TypeRole) -> gpui_kit::Div {
    div()
        .font_family(role.family)
        .font_weight(role.weight)
        .text_size(role.size)
        .line_height(role.line)
}

/// The two colours of two series in one chart (`system.md` 3.6).
fn series(dark: bool) -> [Hsla; 2] {
    if dark {
        [rgb(0x5B9BDC).into(), rgb(0xC9588F).into()]
    } else {
        [rgb(0x2A6FB0).into(), rgb(0xA83A74).into()]
    }
}

/// Where the parts of the page stand in a layer of this width.
#[derive(Clone, Copy, Debug)]
struct Layout {
    /// The chart block: where it starts, and its width.
    start: f32,
    width: f32,
    /// One column of a second, with its gap.
    pitch: f32,
}

impl Layout {
    /// The chart block is a whole number of pixels per second; what is left over widens the gap
    /// after the list (`system.md` 11.1).
    fn of(layer: f32) -> Self {
        let end = layer - END;
        let free = (end - LIST_X - LIST - GAP).max(RULER + 120.);
        let pitch = ((free - RULER) / performance::SECONDS as f32)
            .floor()
            .max(2.);
        let width = pitch * performance::SECONDS as f32 + RULER;
        Self {
            start: (end - width).max(LIST_X + LIST + GAP),
            width,
            pitch,
        }
    }

    /// One of the two halves below the charts, or the whole width if a half would be too narrow.
    fn half(self) -> Option<f32> {
        let half = ((self.width - HALVES) / 2.).floor();
        (half >= 240.).then_some(half)
    }
}

impl MainView {
    pub(super) fn performance_page(
        &self,
        view: PerfView,
        snapshot: Option<&Snapshot>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = Tokens::get();
        let (title, body) = (tokens.role("title"), tokens.role("body"));
        let statics = self.source.statics();
        let texts = &self.texts;
        let layer = f32::from(window.viewport_size().width) - PAGES;
        let layout = Layout::of(layer);

        let entries = performance::entries(snapshot, &statics, texts);
        // A device that is gone closes its page: the processor is always there.
        let view = if entries.iter().any(|entry| entry.view == view) {
            view
        } else {
            PerfView::Cpu
        };
        let head = performance::head(view, snapshot, &statics, texts);
        let sentence = v_flex()
            .pt(px(24.))
            .pl(px(M))
            .pr(px(40.))
            .font_family(title.family)
            .font_weight(title.weight)
            .text_size(title.size)
            .line_height(title.line)
            .text_color(palette.ink)
            .children(
                head.paragraphs
                    .iter()
                    .map(|spans| div().child(paragraph(spans, title.strong, palette.ink_3))),
            );

        let list = v_flex().w(px(LIST)).flex_none().gap(px(4.)).children(
            entries
                .iter()
                .map(|entry| self.entry(entry, entry.view == view, palette, body, cx)),
        );

        let charts = performance::charts(view, snapshot, &self.recent, texts);
        let lit = entries.iter().any(|entry| entry.view == view && entry.lit);
        let mut block = v_flex()
            .w(px(layout.width))
            .flex_none()
            .child(self.ranges(palette));
        for (at, chart) in charts.iter().enumerate() {
            block = block.child(
                chart_view(chart, layout, lit, palette, &self.texts).mt(px(if at == 0 {
                    0.
                } else {
                    26.
                })),
            );
        }
        block = block.child(self.below(view, snapshot, layout, palette, cx));

        div()
            .id("performance")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex().w_full().pb(px(32.)).child(sentence).child(
                    h_flex()
                        .items_start()
                        .pt(px(12.))
                        .pl(px(LIST_X))
                        .child(list)
                        .child(div().flex_none().w(px(layout.start - LIST_X - LIST)))
                        .child(block),
                ),
            )
            .into_any_element()
    }

    /// One device in the list: the tube, the name and the reading.
    fn entry(
        &self,
        entry: &Entry,
        open: bool,
        palette: &Palette,
        body: TypeRole,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = Tokens::get().role("value");
        let view = entry.view;
        let id: gpui_kit::SharedString = format!("device-{view:?}").into();
        h_flex()
            .id(id)
            .min_h(px(52.))
            .py(px(6.))
            .pl(px(12.))
            .pr(px(8.))
            .gap(px(12.))
            .rounded(px(4.))
            .cursor_pointer()
            .when_open(open, palette)
            .hover(|style| style.bg(palette.well))
            .child(tube(entry.fill, entry.lit, 8., 34., palette))
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        words(body)
                            .font_weight(if open { body.strong } else { body.weight })
                            .text_color(palette.ink)
                            .child(entry.name.clone()),
                    )
                    .children(entry.reading.lines().map(|line| {
                        words(value)
                            .text_color(palette.ink_2)
                            .whitespace_nowrap()
                            .child(line.to_owned())
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_page(Page::Performance(view), window, cx);
            }))
            .into_any_element()
    }

    /// The range of time. Only the last minute is kept yet; the longer ones come with the history.
    fn ranges(&self, palette: &Palette) -> impl IntoElement + use<> {
        let small = Tokens::get().role("small");
        let later = self.texts.text("range-later", &[]).unwrap_or_default();
        let ids = [
            "range-minute",
            "range-ten-minutes",
            "range-hour",
            "range-day",
        ];
        h_flex()
            .h(px(32.))
            .mb(px(28.))
            .gap(px(4.))
            .children(ids.into_iter().enumerate().map(|(at, id)| {
                let label = self.texts.text(id, &[]).unwrap_or_default();
                let chip = words(small)
                    .id(id)
                    .h(px(24.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(4.));
                if at == 0 {
                    chip.bg(palette.well)
                        .text_color(palette.ink)
                        .font_weight(small.strong)
                        .child(label)
                        .into_any_element()
                } else {
                    let later = later.clone();
                    chip.text_color(palette.ink_off)
                        .child(label)
                        .tooltip(move |window, cx| Tooltip::new(later.clone()).build(window, cx))
                        .into_any_element()
                }
            }))
    }

    /// What belongs to the device, under its charts (`system.md` 11.3).
    fn below(
        &self,
        view: PerfView,
        snapshot: Option<&Snapshot>,
        layout: Layout,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let statics = self.source.statics();
        let texts = &self.texts;
        let facts = performance::facts(view, snapshot, &statics, texts);
        let busiest = performance::busiest(view, snapshot, texts, 3);
        let half = layout.half();
        let side = half.unwrap_or(layout.width);
        let start: AnyElement = match view {
            PerfView::Cpu => v_flex()
                .gap(px(24.))
                .children(
                    performance::cores(snapshot, &statics, &self.recent, texts)
                        .map(|cores| cores_view(&cores, side, palette, texts)),
                )
                .child(self.busiest(view, busiest, side, palette, cx))
                .into_any_element(),
            PerfView::Memory => {
                let map = performance::map(snapshot, texts, layout.width, MAP_HEIGHT);
                return v_flex()
                    .mt(px(32.))
                    .gap(px(32.))
                    .children(map.map(|map| map_view(&map, layout.width, palette)))
                    .child(facts_view(&facts, layout.width, palette, true))
                    .into_any_element();
            }
            _ => self
                .busiest(view, busiest, side, palette, cx)
                .into_any_element(),
        };
        let end = facts_view(&facts, side, palette, false);
        let halves = match half {
            Some(_) => h_flex()
                .items_start()
                .gap(px(HALVES))
                .child(div().w(px(side)).flex_none().child(start))
                .child(div().w(px(side)).flex_none().child(end))
                .into_any_element(),
            None => v_flex()
                .gap(px(22.))
                .child(start)
                .child(end)
                .into_any_element(),
        };
        div().mt(px(32.)).child(halves).into_any_element()
    }

    /// "Busiest right now": three apps with bars that compare them with each other.
    fn busiest(
        &self,
        view: PerfView,
        busiest: Result<Vec<Busy>, tasklumen_core::model::Why>,
        width: f32,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tokens = Tokens::get();
        let (body, small, value) = (
            tokens.role("body"),
            tokens.role("small"),
            tokens.role("value"),
        );
        let texts = &self.texts;
        let heading = texts.text("performance-busiest", &[]).unwrap_or_default();
        let link = texts
            .text("performance-show-processes", &[])
            .unwrap_or_default();
        let measure = performance::measure(view);
        let head = h_flex()
            .justify_between()
            .pb(px(6.))
            .child(words(body).font_weight(body.strong).child(heading))
            .child(
                words(small)
                    .id("show-in-processes")
                    .text_color(palette.accent)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .child(link)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.table.sort = Some(measure);
                        this.open_page(Page::Processes, window, cx);
                    })),
            );
        let rows: Vec<AnyElement> = match busiest {
            Ok(rows) => rows
                .into_iter()
                .map(|row| {
                    h_flex()
                        .min_h(px(28.))
                        .gap(px(12.))
                        .child(
                            words(body)
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(row.name),
                        )
                        .child(
                            div().w(px((width * 0.22).floor())).flex_none().child(
                                div()
                                    .h(px(8.))
                                    .w(px((width * 0.22 * row.share).max(1.).floor()))
                                    .bg(palette.column),
                            ),
                        )
                        .child(
                            words(value)
                                .w(px(72.))
                                .flex_none()
                                .text_right()
                                .child(row.value),
                        )
                        .into_any_element()
                })
                .collect(),
            Err(why) => {
                let sentence = if why == tasklumen_core::model::Why::NeedsService {
                    texts.text("performance-network-service", &[])
                } else {
                    Some(performance::why(texts, why))
                };
                vec![
                    words(small)
                        .text_color(palette.ink_2)
                        .child(sentence.unwrap_or_default())
                        .into_any_element(),
                ]
            }
        };
        v_flex().w(px(width)).child(head).children(rows)
    }
}

/// The tube of a reading: a frame, and the fill 2 px inside it (`system.md` 11.2).
fn tube(fill: Option<f32>, lit: bool, width: f32, height: f32, palette: &Palette) -> AnyElement {
    let inside = height - 4.;
    let filled = fill.map(|fill| (inside * fill).round());
    div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .border_1()
        .border_color(palette.control_edge)
        .p(px(1.))
        .flex()
        .flex_col()
        .justify_end()
        .children(filled.filter(|height| *height > 0.).map(|height| {
            div()
                .w_full()
                .h(px(height))
                .bg(if lit { palette.lit } else { palette.column })
        }))
        .into_any_element()
}

/// One chart over the last minute, with the column of this second beside its ruler.
fn chart_view(
    chart: &Chart,
    layout: Layout,
    lit: bool,
    palette: &Palette,
    texts: &tasklumen_i18n::Texts,
) -> gpui_kit::Div {
    let tokens = Tokens::get();
    let (small, scale, value) = (
        tokens.role("small"),
        tokens.role("scale"),
        tokens.role("value"),
    );
    let (height, pitch) = (chart.height, layout.pitch);
    let plot = layout.width - RULER;
    let colours = series(palette.dark);
    let two = chart.lines.len() > 1;
    let y = |at: f32| height - (height * at).round();

    let mut area = div().relative().w(px(layout.width)).h(px(height));
    // The grid at every numeral but zero.
    for (at, _) in chart.ticks.iter().skip(1) {
        area = area.child(
            div()
                .absolute()
                .left_0()
                .top(px(y(*at)))
                .w(px(plot))
                .h(px(1.))
                .bg(palette.rule),
        );
    }
    // The columns: one series with bodies and a cap, two with caps only.
    for (index, line) in chart.lines.iter().enumerate() {
        for (second, value) in line.values.iter().enumerate() {
            let left = second as f32 * pitch;
            let wide = (pitch - 2.).max(1.);
            match value {
                Some(value) => {
                    let top = y(*value);
                    if two {
                        let cap = div()
                            .absolute()
                            .top(px((top - 3.).max(0.)))
                            .h(px(3.))
                            .bg(colours[index]);
                        area = if index == 0 {
                            area.child(cap.left(px(left)).w(px(wide)))
                        } else {
                            // The second series is split, so that it differs by its shape too.
                            let third = (wide / 3.).max(1.);
                            area.child(cap.left(px(left)).w(px(third))).child(
                                div()
                                    .absolute()
                                    .top(px((top - 3.).max(0.)))
                                    .h(px(3.))
                                    .bg(colours[index])
                                    .left(px(left + wide - third))
                                    .w(px(third)),
                            )
                        };
                    } else {
                        area = area
                            .child(
                                div()
                                    .absolute()
                                    .left(px(left))
                                    .w(px(wide))
                                    .top(px(top))
                                    .h(px(height - top))
                                    .bg(palette.tile_2),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(left))
                                    .w(px(wide))
                                    .top(px((top - 2.).max(0.)))
                                    .h(px(2.))
                                    .bg(palette.column),
                            );
                    }
                }
                // No reading in this second: a line on the ground, never a column at zero.
                None if index == 0 => {
                    area = area.child(
                        div()
                            .absolute()
                            .left(px(left))
                            .w(px(wide))
                            .top(px(height - 1.))
                            .h(px(1.))
                            .bg(palette.column_2),
                    );
                }
                None => {}
            }
        }
    }
    // The ground.
    area = area.child(
        div()
            .absolute()
            .left_0()
            .top(px(height - 1.))
            .w(px(plot))
            .h(px(1.))
            .bg(palette.ink_2),
    );
    // The line of the rules, with its words 1 px above it, or above the plot if a column under them
    // is higher than the line or the top leaves no room (`system.md` 11.2).
    if let Some((at, limit)) = &chart.limit {
        let top = y(*at);
        let line = f32::from(small.line);
        let reach = ((limit.chars().count() as f32 * 6.6 + 12.) / pitch).ceil() as usize;
        let covered = chart.lines.iter().any(|series| {
            let values = series.values.iter().take(reach);
            values.flatten().any(|value| value > at)
        });
        let words_top = if covered || top < line + 1. {
            -(line + 1.)
        } else {
            top - line - 1.
        };
        area = area
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(top))
                    .w(px(plot))
                    .h(px(1.))
                    .bg(palette.ink),
            )
            .child(
                words(small)
                    .absolute()
                    .left(px(4.))
                    .top(px(words_top))
                    .px(px(4.))
                    .bg(palette.layer)
                    .text_color(palette.ink)
                    .child(limit.clone()),
            );
    }
    // The column of this second, and the ruler.
    let tube_x = plot + 6.;
    if two {
        for (index, line) in chart.lines.iter().enumerate() {
            area = area.child(
                div()
                    .absolute()
                    .left(px(tube_x - 4. + index as f32 * 9.))
                    .top_0()
                    .child(tube(line.now, false, 8., height, palette)),
            );
        }
    } else if let Some(line) = chart.lines.first() {
        area = area.child(
            div()
                .absolute()
                .left(px(tube_x))
                .top_0()
                .child(tube(line.now, lit, 12., height, palette)),
        );
    }
    let half = chart.ticks.get(1).map_or(0., |tick| tick.0 / 2.);
    for (at, _) in chart.ticks.iter().skip(1) {
        area = area.child(
            div()
                .absolute()
                .left(px(tube_x + 14.))
                .top(px(y(at - half)))
                .w(px(3.))
                .h(px(1.))
                .bg(palette.ink_2),
        );
    }
    area = area.child(
        words(scale)
            .absolute()
            .right_0()
            .top(px(-(f32::from(scale.line) + 6.)))
            .text_color(palette.ink_2)
            .child(chart.unit),
    );
    for (at, numeral) in &chart.ticks {
        let top = y(*at);
        area = area
            .child(
                div()
                    .absolute()
                    .left(px(tube_x + 14.))
                    .top(px(top.min(height - 1.)))
                    .w(px(6.))
                    .h(px(1.))
                    .bg(palette.ink_2),
            )
            .child(
                words(scale)
                    .absolute()
                    .right_0()
                    .top(px({
                        let line = f32::from(scale.line);
                        (top - line / 2.).clamp(-line / 2., height - line)
                    }))
                    .text_color(palette.ink_2)
                    .whitespace_nowrap()
                    .child(numeral.clone()),
            );
    }

    let mut chart_box = v_flex().w(px(layout.width));
    if let Some(heading) = &chart.heading {
        chart_box = chart_box.child(
            words(tokens.role("body"))
                .font_weight(tokens.role("body").strong)
                .pb(px(8.))
                .child(heading.clone()),
        );
    }
    if two {
        chart_box = chart_box.child(h_flex().gap(px(24.)).pb(px(12.)).children(
            chart.lines.iter().enumerate().map(|(index, line)| {
                h_flex()
                    .gap(px(6.))
                    .child(div().w(px(12.)).h(px(3.)).bg(colours[index]))
                    .child(
                        words(small)
                            .text_color(palette.ink_2)
                            .child(line.name.clone().unwrap_or_default()),
                    )
                    .child(words(value).child(line.reading.clone()))
            }),
        ));
    }
    let ago = texts
        .text(
            "now-ago",
            &[("seconds", tasklumen_i18n::Value::Number(60.))],
        )
        .unwrap_or_default();
    let now = texts.text("now-now", &[]).unwrap_or_default();
    chart_box.child(area).child(
        h_flex()
            .pt(px(4.))
            .gap(px(12.))
            .child(words(small).text_color(palette.ink_2).child(ago))
            .child(
                words(small)
                    .flex_1()
                    .text_center()
                    .text_color(palette.ink_2)
                    .child(chart.stat.clone().unwrap_or_default()),
            )
            .child(
                words(small)
                    .w(px(RULER))
                    .font_weight(small.strong)
                    .child(now),
            ),
    )
}

/// The cores: one pair of columns for each core, with the highest load of the minute above each.
fn cores_view(
    cores: &Cores,
    width: f32,
    palette: &Palette,
    texts: &tasklumen_i18n::Texts,
) -> AnyElement {
    let tokens = Tokens::get();
    let (body, small, scale) = (
        tokens.role("body"),
        tokens.role("small"),
        tokens.role("scale"),
    );
    const HIGH: f32 = 56.;
    let count = cores.loads.len().div_ceil(cores.threads).max(1);
    let pitch = (width / count as f32).floor().min(56.);
    let column = if cores.loads.len() > 32 {
        4.
    } else {
        ((pitch - 14.) / 2.).floor().max(8.).min(pitch - 2.)
    };
    let numbered = cores.loads.len() <= 32;
    let groups = cores
        .loads
        .chunks(cores.threads)
        .enumerate()
        .map(|(core, loads)| {
            let columns = h_flex()
                .gap(px(2.))
                .items_end()
                .h(px(HIGH))
                .children(loads.iter().map(|(now, high)| {
                    let fill = (HIGH * now).round();
                    let mark = (HIGH * high).round();
                    div()
                        .relative()
                        .w(px(column))
                        .h(px(HIGH))
                        .border_t_1()
                        .border_color(palette.rule)
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .w_full()
                                .h(px(fill))
                                .bg(palette.column),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .w_full()
                                .bottom(px(mark))
                                .h(px(2.))
                                .bg(palette.ink_2),
                        )
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .w_full()
                                .bottom_0()
                                .h(px(1.))
                                .bg(palette.ink_2),
                        )
                }));
            v_flex()
                .w(px(pitch))
                .child(columns)
                .children(numbered.then(|| {
                    words(scale)
                        .text_color(palette.ink_2)
                        .child(core.to_string())
                }))
        });
    let note = texts
        .text("performance-cores-note", &[])
        .unwrap_or_default();
    v_flex()
        .w(px(width))
        .gap(px(8.))
        .child(
            h_flex()
                .justify_between()
                .child(
                    words(body)
                        .font_weight(body.strong)
                        .child(cores.heading.clone()),
                )
                .child(words(scale).text_color(palette.ink_2).child("100%")),
        )
        .child(h_flex().flex_wrap().gap_y(px(8.)).children(groups))
        .child(words(small).text_color(palette.ink_2).child(note))
        .into_any_element()
}

/// The facts: names in `ink-2`, values, a rule between rows. In two columns where every row fits.
fn facts_view(facts: &[Fact], width: f32, palette: &Palette, two: bool) -> AnyElement {
    let tokens = Tokens::get();
    let (body, value) = (tokens.role("body"), tokens.role("value"));
    let row = |fact: &Fact, first: bool| {
        let line = h_flex()
            .min_h(px(26.))
            .justify_between()
            .gap(px(16.))
            .child(
                words(body)
                    .text_color(palette.ink_2)
                    .child(fact.name.clone()),
            )
            .child(
                words(value)
                    .text_color(if fact.why.is_some() {
                        palette.ink_2
                    } else {
                        palette.ink
                    })
                    .child(fact.value.clone()),
            );
        let line = if first {
            line
        } else {
            line.border_t_1().border_color(palette.rule)
        };
        match &fact.why {
            Some(why) => {
                let why = why.clone();
                line.id(gpui_kit::SharedString::from(format!("fact-{}", fact.name)))
                    .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
                    .into_any_element()
            }
            None => line.into_any_element(),
        }
    };
    if two {
        let half = ((width - HALVES) / 2.).floor();
        let split = facts.len().div_ceil(2);
        let (left, right) = facts.split_at(split);
        h_flex()
            .items_start()
            .gap(px(HALVES))
            .child(
                v_flex()
                    .w(px(half))
                    .children(left.iter().enumerate().map(|(at, fact)| row(fact, at == 0))),
            )
            .child(
                v_flex().w(px(half)).children(
                    right
                        .iter()
                        .enumerate()
                        .map(|(at, fact)| row(fact, at == 0)),
                ),
            )
            .into_any_element()
    } else {
        v_flex()
            .w(px(width))
            .children(
                facts
                    .iter()
                    .enumerate()
                    .map(|(at, fact)| row(fact, at == 0)),
            )
            .into_any_element()
    }
}

/// The memory map: its width is the whole memory (`system.md` 11.4).
fn map_view(map: &Map, width: f32, palette: &Palette) -> AnyElement {
    let tokens = Tokens::get();
    let (small, value, scale) = (
        tokens.role("small"),
        tokens.role("value"),
        tokens.role("scale"),
    );
    let fill = |section: Section| match section {
        Section::App => palette.tile_1,
        Section::Background => palette.tile_2,
        Section::Windows => palette.tile_3,
    };
    // The name and sum of each group over its start.
    let mut heads = div()
        .relative()
        .w(px(width))
        .h(px(f32::from(small.line) + f32::from(value.line) + 6.));
    for group in &map.groups {
        if group.w < 1. {
            continue;
        }
        heads = heads.child(
            v_flex()
                .absolute()
                .left(px(group.x))
                .top_0()
                .max_w(px((group.w - 8.).max(48.)))
                .overflow_hidden()
                .child(
                    words(small)
                        .text_color(palette.ink_2)
                        .whitespace_nowrap()
                        .child(group.name.clone()),
                )
                .child(words(value).whitespace_nowrap().child(group.value.clone())),
        );
    }
    heads = heads.child(
        v_flex().absolute().right_0().top_0().items_end().child(
            words(small)
                .text_color(palette.ink_2)
                .child(map.free.1.clone()),
        ),
    );
    let mut area = div()
        .relative()
        .w(px(width))
        .h(px(MAP_HEIGHT))
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(px(map.free.0))
                .h_full()
                .bg(palette.ink_3),
        )
        .child(
            div()
                .absolute()
                .left(px(map.free.0))
                .top_0()
                .right_0()
                .h_full()
                .border_1()
                .border_color(palette.rule),
        );
    for group in &map.groups {
        for tile in &group.tiles {
            let at = tile.at;
            // The line between tiles is the ground showing through.
            let (w, h) = ((at.w - 1.).max(0.), (at.h - 1.).max(0.));
            if w < 1. || h < 1. {
                continue;
            }
            let mut face = v_flex()
                .absolute()
                .left(px(at.x.round()))
                .top(px(at.y.round()))
                .w(px(w.round()))
                .h(px(h.round()))
                .p(px(7.))
                .overflow_hidden()
                .bg(fill(group.section));
            if tile.lit {
                face = face.border_2().border_color(palette.lit);
            }
            // Words in a tile, the first that fits, never cut (`system.md` 11.4): name and value,
            // the name alone, nothing. A name may take two lines. No words under 34 px.
            let (inside_w, inside_h) = (w - 14., h - 14.);
            let wide = |text: &str| text.chars().count() as f32 * 6.6;
            let lines = if wide(&tile.name) <= inside_w {
                1.
            } else if wide(&tile.name) <= inside_w * 1.7 {
                2.
            } else {
                0.
            };
            let (name_h, value_h) = (lines * f32::from(small.line), f32::from(value.line));
            if w >= 34. && lines > 0. && name_h <= inside_h {
                let name = words(small)
                    .text_color(palette.ink)
                    .child(tile.name.clone());
                face = face.child(if lines == 1. {
                    name.whitespace_nowrap()
                } else {
                    name
                });
                if name_h + value_h <= inside_h && wide(&tile.value) * 1.1 <= inside_w {
                    face = face.child(
                        words(value)
                            .text_color(palette.ink)
                            .whitespace_nowrap()
                            .child(tile.value.clone()),
                    );
                }
            }
            area = area.child(face);
        }
    }
    // The scale under it, a tick for each step and a numeral at every fourth.
    let mut ruler = div()
        .relative()
        .w(px(width))
        .h(px(7. + f32::from(scale.line) + 2.));
    ruler = ruler.child(
        div()
            .absolute()
            .left_0()
            .top_0()
            .w(px(width))
            .h(px(1.))
            .bg(palette.ink_2),
    );
    for (x, numeral) in &map.ticks {
        let long = numeral.is_some();
        ruler = ruler.child(
            div()
                .absolute()
                .left(px(x.round().min(width - 1.)))
                .top_0()
                .w(px(1.))
                .h(px(if long { 7. } else { 4. }))
                .bg(palette.ink_2),
        );
        if let Some(numeral) = numeral {
            ruler = ruler.child(
                words(scale)
                    .absolute()
                    .left(px((x - 12.).clamp(0., width - 40.)))
                    .top(px(9.))
                    .text_color(palette.ink_2)
                    .whitespace_nowrap()
                    .child(numeral.clone()),
            );
        }
    }
    v_flex()
        .w(px(width))
        .gap(px(6.))
        .child(heads)
        .child(area)
        .child(ruler)
        .into_any_element()
}

trait Open: Sized {
    fn when_open(self, open: bool, palette: &Palette) -> Self;
}

impl<E: gpui_kit::Styled> Open for E {
    fn when_open(self, open: bool, palette: &Palette) -> Self {
        if open { self.bg(palette.well) } else { self }
    }
}
