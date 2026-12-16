use crate::{
    app::Args,
    marks::{self, Mark},
    startup,
};
use gpui_renderer_d3d11::{Rendering, rendering};
use std::time::{Duration, Instant};
use tasklumen_ui::{
    MainView,
    gpui_kit::{
        self, App, AppContext as _, AsyncApp, Bounds, GraphicalEnvironment, Task, TitlebarOptions,
        WindowBounds, WindowOptions, WindowingRequest, px, size,
    },
};

/// Connects to the graphics system if that was not done yet, and opens the main window.
pub(crate) async fn open(args: Args, cx: &mut AsyncApp) -> anyhow::Result<()> {
    #[cfg(feature = "fault-switches")]
    crate::faults::before_graphics()?;
    let attach = cx.update(|cx| match cx.graphical_environment() {
        Some(_) => Task::ready(Ok(())),
        None => cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect())),
    });
    attach.await?;
    marks::reached(Mark::Attached);
    let window = cx.update(|cx| {
        gpui_kit::open_window(options(args, cx), cx, |window, cx| {
            marks::reached(Mark::Window);
            // A window that the user minimizes at once draws nothing, but it did open.
            window
                .observe_window_visibility(|visibility, _, _| {
                    if !visibility.is_visible() {
                        startup::settled();
                    }
                })
                .detach();
            let first_frame = || {
                marks::reached(Mark::FirstFrame);
                startup::settled();
            };
            let view = cx.new(|cx| MainView::new(first_frame, window, cx));
            marks::reached(Mark::View);
            view
        })
    });
    window.await?;
    if args.startup_bench {
        report(cx).await;
        cx.update(|cx| cx.quit());
    }
    Ok(())
}

fn options(args: Args, cx: &App) -> WindowOptions {
    let mut content = size(px(1120.), px(760.));
    if let Some(display) = cx.primary_display() {
        // The title bar and the borders come on top of the content.
        let space = display.visible_bounds().size;
        content = content.min(&size(space.width - px(16.), space.height - px(80.)));
    }
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, content, cx))),
        window_min_size: Some(size(px(720.), px(480.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Tasklumen".into()),
            ..Default::default()
        }),
        // A measurement does not take the keyboard away from whoever is using the PC.
        focus: !args.startup_bench,
        ..Default::default()
    }
}

/// Waits for the first frame and for the graphics driver, then prints one line of JSON.
async fn report(cx: &mut AsyncApp) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30)
        && (!marks::was_reached(Mark::FirstFrame) || rendering() == Rendering::Starting)
    {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    println!("{}", marks::to_json(&format!("{:?}", rendering())));
}
