//! The title bar of the window (`system.md` 5.2): logo and word, the finding in a few words, the
//! search field and the caption buttons. It is a row of our own, so Windows is told which parts
//! move the window and which are its buttons. A part that moves the window is never the parent
//! of something that can be clicked: Windows would take the click.

use super::MainView;
use crate::{
    now,
    theme::{Palette, Tokens, TypeRole},
};
use gpui_kit::{
    Context, Focusable as _, Font, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TextRun, Window,
    WindowControlArea,
    component::{Icon, IconName, Sizable as _, input::Input},
    div, font, px,
};
use tasklumen_core::model::{Page, Snapshot};

/// The height of the bar.
pub(super) const HEIGHT: f32 = 48.;
/// The width of the list of pages, which the logo and the word are at least as wide as.
pub(super) const PAGES: f32 = 184.;
/// The caption buttons of Windows: 46 by 48.
const BUTTON: f32 = 46.;
/// The glyphs of the caption buttons, as Windows draws them.
const GLYPHS: &str = "Segoe MDL2 Assets";

impl MainView {
    pub(super) fn title_bar(
        &self,
        snapshot: Option<&Snapshot>,
        hits: Option<String>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tokens = Tokens::get();
        let (body, small) = (tokens.role("body"), tokens.role("small"));
        let width = f32::from(window.viewport_size().width);
        let active = window.is_window_active();
        let word_colour = if active { palette.ink } else { palette.ink_3 };

        // Logo and word move the window, like the empty stretch after the finding.
        let name = div()
            .flex()
            .items_center()
            .flex_none()
            .h_full()
            .min_w(px(PAGES))
            .pl(px(14.))
            .gap(px(12.))
            .window_control_area(WindowControlArea::Drag)
            .child(logo(20.))
            .child(
                div()
                    .font_family(body.family)
                    .text_size(body.size)
                    .font_weight(body.strong)
                    .text_color(word_colour)
                    .child("Tasklumen"),
            );

        // The search field: its width follows the window (`system.md` 5.2).
        let field = if width >= 1400. {
            360.
        } else if width < 800. {
            200.
        } else if width < 1000. {
            260.
        } else {
            300.
        };
        let gap = if width < 800. { 8. } else { 16. };

        // The finding in a few words leads to Now. It is not shown on Now, and it is never cut.
        let room = width - PAGES - field - gap - 3. * BUTTON - 2. * 10. - 24.;
        let finding = (self.page != Page::Now)
            .then(|| now::short(snapshot, &self.texts))
            .and_then(|words| {
                words
                    .into_iter()
                    .find(|words| measure(window, words, body) <= room)
            })
            .map(|words| {
                div()
                    .id("finding")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .font_family(body.family)
                    .text_size(body.size)
                    .text_color(palette.ink_2)
                    .hover(|style| style.bg(palette.well))
                    .child(words)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show(Page::Now);
                        cx.notify();
                    }))
            });

        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let empty = self.table.filter.is_empty();
        let label = |id: &str| self.texts.text(id, &[]).unwrap_or_else(|| id.to_owned());
        let after = if empty {
            (width >= 800.).then(|| {
                div()
                    .flex_none()
                    .font_family(small.family)
                    .text_size(small.size)
                    .text_color(palette.ink_3)
                    .child("Ctrl+F")
                    .into_any_element()
            })
        } else {
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(px(4.))
                    .children(hits.map(|hits| {
                        div()
                            .font_family(small.family)
                            .text_size(small.size)
                            .text_color(palette.ink_2)
                            .child(hits)
                    }))
                    .child(
                        div()
                            .id("search-clear")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .text_color(palette.ink_2)
                            .hover(|style| style.bg(palette.well))
                            .child(Icon::new(IconName::Close).small())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.search
                                    .update(cx, |search, cx| search.clean(window, cx));
                            })),
                    )
                    .into_any_element(),
            )
        };
        let search = div()
            .flex()
            .items_center()
            .flex_none()
            .w(px(field))
            .h(px(32.))
            .pl(px(10.))
            .pr(px(6.))
            .gap(px(8.))
            .rounded(px(4.))
            .bg(palette.layer)
            .border_1()
            .border_color(if focused {
                palette.accent
            } else {
                palette.control_edge
            })
            .text_color(palette.ink_2)
            .child(Icon::new(IconName::Search).small())
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search)
                        .appearance(false)
                        .aria_label(label("search")),
                ),
            )
            .children(after);

        let maximized = window.is_maximized();
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(HEIGHT))
            .flex_none()
            .child(name)
            .children(finding)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(search)
            .child(
                div()
                    .w(px(gap))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(caption(
                "minimise",
                "\u{E921}",
                WindowControlArea::Min,
                active,
                palette,
            ))
            .child(caption(
                "maximise",
                if maximized { "\u{E923}" } else { "\u{E922}" },
                WindowControlArea::Max,
                active,
                palette,
            ))
            .child(caption(
                "close",
                "\u{E8BB}",
                WindowControlArea::Close,
                active,
                palette,
            ))
    }
}

/// How wide a line of text is in this role.
fn measure(window: &Window, words: &str, role: TypeRole) -> f32 {
    let text: SharedString = words.to_owned().into();
    let run = TextRun {
        len: text.len(),
        font: Font {
            weight: role.weight,
            ..font(role.family)
        },
        color: gpui_kit::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text, role.size, &[run], None);
    f32::from(line.width)
}

/// One caption button. Windows presses it: the platform is told where it is.
fn caption(
    id: &'static str,
    glyph: &'static str,
    area: WindowControlArea,
    active: bool,
    palette: &Palette,
) -> impl IntoElement + use<> {
    let close = area == WindowControlArea::Close;
    // Close is not red: red is kept for what can destroy something.
    let (hover, hover_glyph) = if close {
        (palette.ink, palette.layer)
    } else {
        (palette.well, palette.ink)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .w(px(BUTTON))
        .h(px(HEIGHT))
        .font_family(GLYPHS)
        .text_size(px(10.))
        .text_color(if active { palette.ink } else { palette.ink_3 })
        .window_control_area(area)
        .hover(move |style| style.bg(hover).text_color(hover_glyph))
        .child(glyph)
}

/// The logo at this size: the tile, three columns and the light that turns a corner
/// (`assets/logo/app.svg`, drawn on a grid of 256).
pub(super) fn logo(size: f32) -> impl IntoElement {
    let unit = size / 256.;
    let at = |x: f32, y: f32, w: f32, h: f32, colour: u32| {
        div()
            .absolute()
            .left(px(x * unit))
            .top(px(y * unit))
            .w(px(w * unit))
            .h(px(h * unit))
            .bg(gpui_kit::rgb(colour))
    };
    let corner: Pixels = px(40. * unit);
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded(corner)
        .overflow_hidden()
        .bg(gpui_kit::rgb(0x1E2420))
        .border(px((8. * unit).max(0.5)))
        .border_color(gpui_kit::rgb(0x66726B))
        .child(at(32., 176., 32., 80., 0x7D8982))
        .child(at(80., 112., 32., 144., 0x7D8982))
        .child(at(192., 144., 32., 112., 0x7D8982))
        .child(at(80., 32., 144., 24., 0xFFC247))
        .child(at(128., 56., 48., 200., 0xFFC247))
}
