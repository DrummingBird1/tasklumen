use crate::now;
use gpui_kit::{
    Context, FontWeight, HighlightStyle, IntoElement, ParentElement as _, Render, Styled as _,
    StyledText, Task, UnderlineStyle, Window,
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

        let theme = cx.theme();
        let sentence = now::sentence(snapshot, &self.texts);
        let readings = now::readings(snapshot, &self.texts);
        v_flex()
            .size_full()
            .items_start()
            .text_left()
            .p(px(40.))
            .gap(px(24.))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                v_flex()
                    .w_full()
                    .items_start()
                    .text_size(px(36.))
                    .line_height(px(44.))
                    .children(
                        sentence
                            .paragraphs
                            .iter()
                            .map(|spans| div().w_full().child(paragraph(spans))),
                    ),
            )
            .child(div().flex_grow(1.))
            .child(
                h_flex()
                    .gap(px(32.))
                    .children(readings.into_iter().map(|(name, value)| {
                        v_flex()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(value),
                            )
                    })),
            )
    }
}

/// One paragraph of the sentence. The subject, the word for a resource and the name of an app are
/// weight 600; a resource also has a thin line (`system.md` 7).
fn paragraph(spans: &Vec<tasklumen_i18n::Span>) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        if span.lit || span.res || span.app {
            let underline = span.res.then(|| UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            });
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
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
