use crate::{
    main_window,
    marks::{self, Mark},
    startup,
};
use std::future::Ready;
use tasklumen_ui::gpui_kit::{self, QuitMode, WindowingRequest};

/// What the command line asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Args {
    /// `--startup-bench`: print when each step of the start was reached, then quit.
    pub(crate) startup_bench: bool,
    /// `--selfcheck`: end at once. Setup asks every program, to know that Windows lets it run.
    pub(crate) self_check: bool,
}

impl Args {
    /// An unknown argument is ignored: someone who asked for a task manager must get one.
    fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Self {
        let mut parsed = Self::default();
        for arg in args {
            if arg == "--startup-bench" {
                parsed.startup_bench = true;
            } else if arg == "--selfcheck" {
                parsed.self_check = true;
            }
        }
        parsed
    }
}

pub(crate) fn run() {
    marks::reached(Mark::Main);
    let args = Args::parse(std::env::args_os().skip(1));
    if args.self_check {
        return;
    }
    startup::watch(if args.startup_bench {
        || eprintln!("This is where Windows Task Manager would open.")
    } else {
        startup::open_windows_task_manager
    });
    // Without a graphics session at first, because a failure to create one then is an error that
    // can be handled. The default start panics.
    let app = gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .with_windowing(WindowingRequest::Headless);
    marks::reached(Mark::Platform);
    app.run(move |cx| {
        marks::reached(Mark::Run);
        gpui_kit::init(cx);
        marks::reached(Mark::Init);
        cx.on_app_quit(|_| -> Ready<()> { startup::end_process(0) })
            .detach();
        cx.spawn(async move |cx| {
            if let Err(error) = main_window::open(args, cx).await {
                eprintln!("The window could not be opened: {error:#}");
                startup::fail();
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::Args;

    #[test]
    fn unknown_arguments_do_not_stop_the_app() {
        let parse = |args: &[&str]| Args::parse(args.iter().map(std::ffi::OsString::from));
        assert_eq!(parse(&["--from-a-newer-version", "x"]), Args::default());
        assert!(parse(&["--what", "--startup-bench"]).startup_bench);
        assert!(parse(&["--selfcheck"]).self_check);
    }
}
