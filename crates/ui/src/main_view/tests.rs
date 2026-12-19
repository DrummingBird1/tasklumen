use super::{MainView, Started, sentence_of};
use gpui_kit::{
    Entity, TestAppContext, VisualTestContext,
    component::{ActiveTheme as _, Theme, ThemeMode},
    test::TestWindowExt as _,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tasklumen_core::model::{Mono, ProbeSource, RowRef};
use tasklumen_core::sim::{SimProbe, Story};
use tasklumen_i18n::Texts;

fn sim(story: Story) -> Arc<SimProbe> {
    Arc::new(SimProbe::new(story, 7, 1_766_000_000))
}

/// What the view has reported, in this order.
type Reports = Rc<RefCell<Vec<String>>>;

fn open(
    source: Arc<SimProbe>,
    cx: &mut TestAppContext,
) -> (Entity<MainView>, &mut VisualTestContext, Reports) {
    let reports = Reports::default();
    let (first, settled) = (reports.clone(), reports.clone());
    let started = Started {
        first_frame: Box::new(move || first.borrow_mut().push("first frame".into())),
        settled: Box::new(move |gate| settled.borrow_mut().push(format!("{gate:?}"))),
        page: crate::Page::Now,
    };
    let texts = Arc::new(Texts::english());
    let (view, cx) = cx.add_window_view(|window, cx| {
        MainView::new(source.clone(), source, texts, started, window, cx)
    });
    (view, cx, reports)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        // A test window has no screen that asks for the next frame.
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
}

/// Lets the simulated PC run until this many seconds after its start.
fn run_until(source: &SimProbe, seconds: u64) {
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
}

#[gpui_kit::test]
fn the_view_is_light_or_dark_like_its_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| Theme::change(ThemeMode::Dark, None, cx));
    let (_, cx, _) = open(sim(Story::Calm), cx);
    // The window of a test is always light.
    cx.update(|_, cx| assert_eq!(cx.theme().mode, ThemeMode::Light));
}

#[gpui_kit::test]
fn the_first_frame_comes_before_any_data_and_is_reported_once(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx, reports) = open(sim(Story::Calm), cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert_eq!(*reports.borrow(), ["first frame"]);
    // Without data the sentence says that it is still checking.
    let sentence = cx.update(|_, cx| sentence_of(view.read(cx)));
    assert_eq!(sentence.plain(), "Checking what your PC is doing…");
}

#[gpui_kit::test]
fn the_start_is_settled_once_with_the_first_real_data(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let source = sim(Story::Calm);
    let (_, cx, reports) = open(source.clone(), cx);
    draw(cx);
    run_until(&source, 2);
    for _ in 0..3 {
        draw(cx);
    }
    assert_eq!(*reports.borrow(), ["first frame", "RealData"]);
}

#[gpui_kit::test]
fn the_sentence_names_the_app_that_takes_the_processor(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 60);
    draw(cx);
    let sentence = cx.update(|_, cx| sentence_of(view.read(cx)));
    assert!(source.latest().is_some());
    assert!(!sentence.lit().is_empty(), "{}", sentence.plain());
    assert!(
        sentence.paragraphs.iter().flatten().any(|span| span.app),
        "{}",
        sentence.plain()
    );
}

#[gpui_kit::test]
fn a_task_is_ended_only_after_its_question_and_then_leaves_the_table(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    let texts = Texts::english();
    let snapshot = source.latest();
    let hog = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.apps.data.value())
        .and_then(|apps| {
            apps.iter()
                .find(|group| texts.title(&group.title) == "Lanternfish Video")
                .map(|group| group.id)
        })
        .unwrap();
    let target = crate::processes::target(snapshot.as_deref(), RowRef::App(hog), &texts).unwrap();

    // The button only asks. The question is drawn, and nothing has ended yet.
    view.update(cx, |view, cx| {
        view.page = crate::Page::Processes;
        view.table.selected = Some(RowRef::App(hog));
        view.question = Some(target.clone());
        cx.notify();
    });
    draw(cx);
    assert!(
        source
            .latest()
            .unwrap()
            .apps
            .data
            .value()
            .unwrap()
            .group(hog)
            .is_some()
    );

    // The answer "End task".
    view.update(cx, |view, _| {
        view.question = None;
        view.end(&target);
        assert_eq!(view.note, None);
        assert_eq!(view.table.selected, None);
    });
    run_until(&source, 42);
    draw(cx);
    let apps = source.latest().unwrap();
    let apps = apps.apps.data.value().unwrap();
    assert!(
        apps.iter()
            .all(|group| texts.title(&group.title) != "Lanternfish Video")
    );
}

#[gpui_kit::test]
fn ctrl_f_and_typing_filter_processes_and_escape_clears(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    draw(cx);

    // On Now, typing into the field opens Processes.
    cx.simulate_keystrokes("ctrl-f");
    cx.simulate_input("lantern");
    draw(cx);
    let texts = Texts::english();
    let filtered = cx.update(|_, cx| {
        let view = view.read(cx);
        assert_eq!(view.page, crate::Page::Processes);
        assert_eq!(view.table.filter, "lantern");
        crate::processes::table(source.latest().as_deref(), &view.table, &texts).unwrap()
    });
    let names: Vec<_> = filtered
        .rows
        .iter()
        .filter(|row| row.kind == crate::processes::Kind::App)
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, ["Lanternfish Video"]);

    cx.simulate_keystrokes("escape");
    draw(cx);
    cx.update(|_, cx| assert_eq!(view.read(cx).table.filter, ""));
}
