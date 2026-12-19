use crate::{
    app::{Args, Source},
    history, instance,
    marks::{self, Mark},
    startup,
};
use gpui_renderer_d3d11::{Rendering, rendering};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tasklumen_core::{
    history::{HistoryControl, MemStore, NoFile},
    model::{Actions, Consumer, ProbeSource},
};
use tasklumen_ipc::win::instance::Instance;
use tasklumen_probe::{LocalActions, StartInfo};
use tasklumen_ui::{
    MainView, Started, Texts,
    gpui_kit::{
        self, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity,
        GraphicalEnvironment, Keystroke, Task, TitlebarOptions, Window, WindowBounds,
        WindowOptions, WindowingRequest, px, size,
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

/// Connects to the graphics system if that was not done yet, and opens the main window. `instance`
/// answers other programs once the start is settled.
pub(crate) async fn open(
    args: Args,
    probe: Source,
    instance: Option<Instance>,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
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
    // Other programs ask for the status from a thread of their own.
    let source: Arc<dyn ProbeSource> = match &probe {
        Source::Live(probe) => probe.clone(),
        Source::Demo(probe) => probe.clone(),
    };
    let (to_window, requests) = async_channel::unbounded();
    // Only the one Tasklumen of the user writes the history (`contracts.md` C34).
    let keeps_history = instance.is_some() && live.is_some() && history::wanted(&args);
    let pending = instance.map(|instance| instance::Pending::new(instance, to_window));
    // The start is settled once (`contracts.md` 5.3). Only then may the probe do what would have
    // made the start slower; its own tests that write files wait for the settings. Then the
    // launcher hears that the window is there, other programs can reach this one, and the history
    // opens its file.
    let settle = {
        let done = Rc::new(Cell::new(false));
        let pending = Rc::new(RefCell::new(pending));
        let ready = args.ready;
        move || {
            if done.replace(true) {
                return;
            }
            if let Some(live) = &live {
                live.settled(StartInfo::default());
            }
            instance::settled(ready, pending.borrow_mut().take(), source.clone());
            if keeps_history {
                history::settled(source.clone());
            }
        }
    };
    let texts = Arc::new(Texts::english());
    let first_page = args.page.unwrap_or_default();
    // For `--page-bench`, which asks it for the page on the screen.
    let main_view = Rc::new(RefCell::new(None));
    let keep_view = main_view.clone();
    let window = cx.update(|cx| {
        gpui_kit::open_window(options(args, cx), cx, move |window, cx| {
            marks::reached(Mark::Window);
            // A window that the user minimizes at once draws nothing, but it did open. After a first
            // frame no gate frame comes while it is hidden.
            let hidden = settle.clone();
            window
                .observe_window_visibility(move |visibility, _, _| {
                    instance::set_visible(visibility.is_visible());
                    history::set_window_open(visibility.is_visible());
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
                // Where the user chose in the dialog of Windows; never anywhere else.
                save_file: |path, bytes| std::fs::write(path, bytes),
                settled: Box::new(move |_| {
                    marks::reached(Mark::GateFrame);
                    settle();
                }),
            };
            // The demo has the 30 days of its story, and records what comes, only in memory. The
            // measurements have a history only in their settings.
            let control: Arc<dyn HistoryControl> = match &probe {
                _ if keeps_history => Arc::new(history::Control),
                Source::Demo(probe) => {
                    let store = MemStore::with_past(probe.past());
                    probe.record(store.clone());
                    Arc::new(NoFile::with_past(store))
                }
                Source::Live(_) => Arc::new(NoFile::default()),
            };
            let (source, actions): (Arc<dyn ProbeSource>, Arc<dyn Actions>) = match probe {
                Source::Live(probe) => (probe, Arc::new(LocalActions)),
                // The apps of the story close in the story, never on this PC.
                Source::Demo(probe) => (probe.clone(), probe),
            };
            let view =
                cx.new(|cx| MainView::new(source, actions, control, texts, started, window, cx));
            marks::reached(Mark::View);
            keep_view.replace(Some(view.clone()));
            view
        })
    });
    let window = window.await?;
    let main_view = main_view.take();
    if let Some(view) = main_view.clone() {
        let handle = window.0;
        cx.spawn(async move |cx| {
            while let Ok(request) = requests.recv().await {
                let _ = cx.update_window(handle, |_, window, cx| show(request, &view, window, cx));
            }
        })
        .detach();
    }
    if let Some(keys) = args.demo_keys.filter(|_| args.demo.is_some()) {
        press(window.0, keys, cx).await;
    }
    if args.startup_bench {
        report(cx).await;
        cx.update(|cx| cx.quit());
    }
    if let Some(view) = main_view.filter(|_| args.page_bench) {
        page_bench(window.0, view, cx).await;
        cx.update(|cx| cx.quit());
    }
    Ok(())
}

/// Another program wants to see the window: a second start, or the launcher.
fn show(request: instance::Show, view: &Entity<MainView>, window: &mut Window, cx: &mut App) {
    if !request.accept() {
        return;
    }
    if let Some(page) = request.page {
        view.update(cx, |view, cx| view.go_to(page, window, cx));
    }
    // Restores a minimized window. Windows lets it come to the front because the other program
    // allowed that; if not, its button in the taskbar flashes.
    window.activate_window();
    let ready = request.ready;
    window.on_next_frame(move |window, _| {
        if !window.is_window_active() {
            window.request_attention();
        }
        ready.into_iter().for_each(instance::tell);
    });
    window.refresh();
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
        focus: !args.startup_bench && !args.page_bench,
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

/// How often `--page-bench` turns the page: every page twice, App history and Settings included.
const PAGE_CHANGES: usize = 18;

/// Once real data is on the screen, presses Ctrl+Tab and measures the time from the key until the
/// work of the frame that shows the next page is done, with a pause before each change so that the
/// page before has settled. Prints one line of JSON.
async fn page_bench(window: AnyWindowHandle, view: Entity<MainView>, cx: &mut AsyncApp) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) && !marks::was_reached(Mark::GateFrame) {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    let Ok(key) = Keystroke::parse("ctrl-tab") else {
        return;
    };
    let mut changes = Vec::new();
    for _ in 0..PAGE_CHANGES {
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        let drawn = Rc::new(Cell::new(None));
        let done = drawn.clone();
        let pressed = Instant::now();
        let sent = cx.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(key.clone(), cx);
            // As for the first frame: the task runs once the UI thread has finished the frame.
            window.on_next_frame(move |_, cx| {
                cx.spawn(async move |_| done.set(Some(pressed.elapsed())))
                    .detach();
            });
        });
        if sent.is_err() {
            break;
        }
        while drawn.get().is_none() && pressed.elapsed() < Duration::from_secs(5) {
            cx.background_executor()
                .timer(Duration::from_millis(2))
                .await;
        }
        let page = cx.read_entity(&view, |view, _| format!("{:?}", view.page()));
        let ms = drawn.get().map(|took| took.as_secs_f64() * 1000.);
        changes.push(json!({ "page": page, "ms": ms }));
    }
    println!(
        "{}",
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "arch": std::env::consts::ARCH,
            "rendering": format!("{:?}", rendering()),
            "changes": changes,
        })
    );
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
