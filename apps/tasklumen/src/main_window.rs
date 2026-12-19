use crate::{
    app::{Args, Source},
    marks::{self, Mark},
    startup,
};
use gpui_renderer_d3d11::{Rendering, rendering};
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tasklumen_core::model::{Actions, Consumer, ProbeSource};
use tasklumen_probe::{LocalActions, StartInfo};
use tasklumen_ui::{
    MainView, Started, Texts,
    gpui_kit::{
        self, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, GraphicalEnvironment,
        Keystroke, Task, TitlebarOptions, WindowBounds, WindowOptions, WindowingRequest, px, size,
    },
};

/// Seconds from UTC to the time of this PC now, summer time included. Asked only when a page shows
/// a time of day, never before the first frame.
fn utc_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: the pointer is valid for the duration of the call.
    let kind = unsafe { GetTimeZoneInformation(&mut zone) };
    // UTC = local time + bias, in minutes.
    let bias = zone.Bias
        + match kind {
            // TIME_ZONE_ID_STANDARD and TIME_ZONE_ID_DAYLIGHT, which the crate does not name.
            1 => zone.StandardBias,
            2 => zone.DaylightBias,
            _ => 0,
        };
    -i64::from(bias) * 60
}

/// Connects to the graphics system if that was not done yet, and opens the main window.
pub(crate) async fn open(args: Args, probe: Source, cx: &mut AsyncApp) -> anyhow::Result<()> {
    #[cfg(feature = "fault-switches")]
    crate::faults::before_graphics()?;
    let attach = cx.update(|cx| match cx.graphical_environment() {
        Some(_) => Task::ready(Ok(())),
        None => cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect())),
    });
    attach.await?;
    marks::reached(Mark::Attached);
    let live = match &probe {
        Source::Live(probe) => Some(probe.clone()),
        Source::Demo(_) => None,
    };
    if let Some(live) = &live {
        live.before_window_opens(Consumer::Window);
    }
    // The start is settled once (`contracts.md` 5.3). Only then may the probe do what would have
    // made the start slower. It writes nothing yet: there is no folder for data before the
    // settings come.
    let settle = {
        let done = Rc::new(Cell::new(false));
        move || {
            if let Some(live) = live.as_ref().filter(|_| !done.replace(true)) {
                live.settled(StartInfo::default());
            }
        }
    };
    let texts = Arc::new(Texts::english());
    let first_page = args.page;
    let window = cx.update(|cx| {
        gpui_kit::open_window(options(args, cx), cx, move |window, cx| {
            marks::reached(Mark::Window);
            // A window that the user minimizes at once draws nothing, but it did open. After a first
            // frame no gate frame comes while it is hidden.
            let hidden = settle.clone();
            window
                .observe_window_visibility(move |visibility, _, _| {
                    if !visibility.is_visible() {
                        startup::settled();
                        if marks::was_reached(Mark::FirstFrame) {
                            hidden();
                        }
                    }
                })
                .detach();
            let started = Started {
                first_frame: Box::new(|| {
                    marks::reached(Mark::FirstFrame);
                    // Something is on the screen: whatever goes wrong now is not a failed start.
                    startup::settled();
                }),
                page: first_page,
                utc_offset,
                settled: Box::new(move |_| {
                    marks::reached(Mark::GateFrame);
                    settle();
                }),
            };
            let (source, actions): (Arc<dyn ProbeSource>, Arc<dyn Actions>) = match probe {
                Source::Live(probe) => (probe, Arc::new(LocalActions)),
                // The apps of the story close in the story, never on this PC.
                Source::Demo(probe) => (probe.clone(), probe),
            };
            let view = cx.new(|cx| MainView::new(source, actions, texts, started, window, cx));
            marks::reached(Mark::View);
            view
        })
    });
    let window = window.await?;
    if let Some(keys) = args.demo_keys.filter(|_| args.demo.is_some()) {
        press(window.0, keys, cx).await;
    }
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
        // The title bar is our own row (`system.md` 5.2). Windows keeps the border, the shadow,
        // snapping and the menu of the caption buttons.
        titlebar: Some(TitlebarOptions {
            title: Some("Tasklumen".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        // A measurement does not take the keyboard away from whoever is using the PC.
        focus: !args.startup_bench,
        ..Default::default()
    }
}

/// The keys of `--demo-keys`, one every 400 ms, after the data of the story is on the screen.
async fn press(window: AnyWindowHandle, keys: &'static str, cx: &mut AsyncApp) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) && !marks::was_reached(Mark::GateFrame) {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    for key in keys.split_whitespace() {
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        let Ok(keystroke) = Keystroke::parse(key) else {
            eprintln!("--demo-keys: {key} is not a key");
            continue;
        };
        let _ = cx.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }
}

/// Waits for the gate frame and for the graphics driver, then prints one line of JSON.
async fn report(cx: &mut AsyncApp) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30)
        && (!marks::was_reached(Mark::GateFrame) || rendering() == Rendering::Starting)
    {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    println!("{}", marks::to_json(&format!("{:?}", rendering())));
}
