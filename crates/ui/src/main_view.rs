use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    component::{ActiveTheme as _, Theme, v_flex},
    div,
};

/// The content of the main window.
pub struct MainView {
    on_first_frame: Option<Box<dyn FnOnce()>>,
}

impl MainView {
    /// `on_first_frame` runs once, right after the first frame was handed to the screen.
    pub fn new(
        on_first_frame: impl FnOnce() + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Light or dark as chosen in Windows, also when that changes while the window is open.
        Theme::sync_system_appearance(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
        Self {
            on_first_frame: Some(Box::new(on_first_frame)),
        }
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(report) = self.on_first_frame.take() {
            // The callback runs before the frame is presented. The task it starts runs after the
            // UI thread has finished with the frame.
            window.on_next_frame(move |_, cx| cx.spawn(async move |_| report()).detach());
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().text_3xl().child("Tasklumen"))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(SharedString::from(
                        "In development: the first pages are on their way.",
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::MainView;
    use gpui_kit::{
        TestAppContext,
        component::{ActiveTheme as _, Theme, ThemeMode},
        test::TestWindowExt as _,
    };
    use std::{cell::Cell, rc::Rc};

    #[gpui_kit::test]
    fn the_view_is_light_or_dark_like_its_window(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
        let (_, cx) = cx.add_window_view(|window, cx| MainView::new(|| {}, window, cx));
        // The window of a test is always light.
        cx.update(|_, cx| assert_eq!(cx.theme().mode, ThemeMode::Light));
    }

    #[gpui_kit::test]
    fn the_first_frame_is_reported_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let reports = Rc::new(Cell::new(0));
        let count = reports.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            MainView::new(move || count.set(count.get() + 1), window, cx)
        });
        for already_reported in [0, 1, 1] {
            cx.update(|window, cx| {
                window.render_frame(cx);
                // A test window has no screen that asks for the next frame.
                window.simulate_next_frame(cx);
            });
            assert_eq!(reports.get(), already_reported, "before the frame is out");
            cx.run_until_parked();
            assert_eq!(reports.get(), 1);
        }
    }
}
