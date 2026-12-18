use crate::{now, theme::Tokens};
use gpui_kit::{
    Context, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, StyledText, Task,
    UnderlineStyle, Window,
    component::{ActiveTheme as _, Theme, h_flex, v_flex},
    div, px,
};
use std::sync::Arc;
use tasklumen_core::model::{ColumnSet, Consumer, Demand, Page, ProbeSource, SignalSet, Surface};
use tasklumen_i18n::Texts;

/// What the app wants to hear about the start.
pub struct Started {
    /// Right after the first frame was handed to the screen.
    pub first_frame: Box<dyn FnOnce()>,
    /// Right after the gate frame of `contracts.md` 5.3, or after a frame that shows that one of its
    /// inputs cannot be read, so that it will never come.
    pub settled: Box<dyn FnOnce(Gate)>,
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
    _news: Task<()>,
}

impl MainView {
    pub fn new(
        source: Arc<dyn ProbeSource>,
        texts: Arc<Texts>,
        started: Started,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Light or dark as chosen in Windows, also when that changes while the window is open.
        Theme::sync_system_appearance(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
        source.set_demand(
            Consumer::Window,
            Demand {
                surface: Surface::Visible,
                page: Page::Now,
                columns: ColumnSet::EMPTY,
                rows: Default::default(),
                signals: SignalSet::EMPTY,
            },
        );
        let news = source.subscribe(Consumer::Window);
        let news = cx.spawn(async move |this, cx| {
            // One message can stand for several changes: whoever draws looks at the latest.
            while news.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            source,
            texts,
            first_frame: Some(started.first_frame),
            settled: Some(started.settled),
            _news: news,
        }
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        let tokens = Tokens::get();
        let palette = tokens.system(cx.theme().mode.is_dark()).clone();
        let sentence = now::sentence(snapshot, &self.texts);
        let block = now::block(snapshot, &self.texts);
        let readings = now::readings(snapshot, &self.texts);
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
            .bg(palette.mica_flat)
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
                        div()
                            .w_full()
                            .child(paragraph(spans, words.strong, palette.rule_strong))
                    })),
            )
            .child(words_block)
            .child(div().flex_grow(1.))
            .children(also)
            .child(strip)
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
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        if span.lit || span.res || span.app {
            let underline = span.res.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(line),
                ..Default::default()
            });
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

#[cfg(test)]
mod tests;
