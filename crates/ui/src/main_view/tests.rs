use super::{MainView, Started, sentence_of};
use gpui_kit::{
    Entity, Focusable as _, TestAppContext, VisualTestContext,
    component::{ActiveTheme as _, Theme, ThemeMode},
    test::TestWindowExt as _,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tasklumen_core::history::{Deletion, Erasing, MemStore, NoFile};
use tasklumen_core::model::{Mono, PerfView, ProbeSource, RowRef};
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
    open_with(source, Arc::new(NoFile::default()), cx)
}

fn open_with(
    source: Arc<SimProbe>,
    history: Arc<NoFile>,
    cx: &mut TestAppContext,
) -> (Entity<MainView>, &mut VisualTestContext, Reports) {
    let reports = Reports::default();
    let (first, settled) = (reports.clone(), reports.clone());
    let started = Started {
        first_frame: Box::new(move || first.borrow_mut().push("first frame".into())),
        settled: Box::new(move |gate| settled.borrow_mut().push(format!("{gate:?}"))),
        page: crate::Page::Now,
        utc_offset: || 0,
        save_file,
    };
    let texts = Arc::new(Texts::english());
    let (view, cx) = cx.add_window_view(|window, cx| {
        MainView::new(source.clone(), source, history, texts, started, window, cx)
    });
    (view, cx, reports)
}

/// What the view wrote: no test writes to the disk.
static SAVED: std::sync::Mutex<Vec<(std::path::PathBuf, String)>> =
    std::sync::Mutex::new(Vec::new());

fn save_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    SAVED.lock().unwrap().push((path.to_owned(), text));
    Ok(())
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
fn performance_turns_with_the_pages_and_keeps_the_device_that_was_open(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    draw(cx);

    cx.simulate_keystrokes("ctrl-tab ctrl-tab");
    draw(cx);
    let page = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).page);
    assert_eq!(page(cx), crate::Page::Performance(PerfView::Cpu));
    // The last minute has the second that was drawn, and the chart shows it.
    let texts = Texts::english();
    let charts = cx.update(|_, cx| {
        let view = view.read(cx);
        crate::performance::charts(
            PerfView::Cpu,
            source.latest().as_deref(),
            &view.recent,
            &texts,
        )
    });
    assert!(charts[0].lines[0].now.is_some());

    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_page(crate::Page::Performance(PerfView::Memory), window, cx);
        });
    });
    draw(cx);
    cx.simulate_keystrokes("ctrl-tab");
    draw(cx);
    assert_eq!(page(cx), crate::Page::AppHistory);
    cx.simulate_keystrokes("ctrl-shift-tab");
    draw(cx);
    assert_eq!(page(cx), crate::Page::Performance(PerfView::Memory));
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

#[gpui_kit::test]
fn the_keys_move_open_copy_and_ask_before_a_task_ends(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    view.update(cx, |view, cx| {
        view.page = crate::Page::Processes;
        cx.notify();
    });
    draw(cx);
    cx.update(|window, cx| {
        let focus = view.read(cx).table_focus.clone();
        window.focus(&focus, cx);
    });
    let texts = Texts::english();
    let rows = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let table = &view.read(cx).table;
            crate::processes::table(source.latest().as_deref(), table, &texts).unwrap()
        })
    };
    let selected = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).table.selected);
    let ids: Vec<RowRef> = rows(cx).rows.iter().filter_map(|row| row.id).collect();

    // Up, down, Home and End move the selection over the rows that can be chosen.
    cx.simulate_keystrokes("down");
    assert_eq!(selected(cx), Some(ids[0]));
    cx.simulate_keystrokes("down down up");
    assert_eq!(selected(cx), Some(ids[1]));
    cx.simulate_keystrokes("end");
    assert_eq!(selected(cx), ids.last().copied());
    cx.simulate_keystrokes("home");
    assert_eq!(selected(cx), Some(ids[0]));

    // The arrow to the right opens the app, then goes to its first process; to the left goes
    // back and closes it.
    let RowRef::App(first) = ids[0] else {
        panic!("the first row is an app");
    };
    cx.simulate_keystrokes("right");
    assert!(cx.update(|_, cx| view.read(cx).table.open.contains(&first)));
    draw(cx);
    cx.simulate_keystrokes("right");
    assert!(matches!(selected(cx), Some(RowRef::Process(_))));
    cx.simulate_keystrokes("left");
    assert_eq!(selected(cx), Some(ids[0]));
    cx.simulate_keystrokes("left");
    assert!(!cx.update(|_, cx| view.read(cx).table.open.contains(&first)));

    // Ctrl+C copies the name and the PID.
    cx.simulate_keystrokes("ctrl-c");
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    let name = rows(cx)
        .rows
        .iter()
        .find(|row| row.id == Some(ids[0]))
        .unwrap()
        .name
        .clone();
    assert!(copied.starts_with(&format!("{name}\t")), "{copied}");

    // Delete only asks; Esc takes the question away and nothing has ended.
    let hog = source
        .latest()
        .and_then(|snapshot| {
            snapshot.apps.data.value().and_then(|apps| {
                apps.iter()
                    .find(|group| texts.title(&group.title) == "Lanternfish Video")
                    .map(|group| group.id)
            })
        })
        .unwrap();
    view.update(cx, |view, _| view.table.selected = Some(RowRef::App(hog)));
    cx.simulate_keystrokes("delete");
    let asked = cx.update(|_, cx| view.read(cx).question.clone()).unwrap();
    assert_eq!(asked.name, "Lanternfish Video");
    assert!(asked.closable);
    draw(cx);
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).question.is_none()));
    assert_eq!(selected(cx), Some(RowRef::App(hog)));

    // Enter presses the main button, the one that loses nothing: the app is asked to close.
    cx.simulate_keystrokes("delete");
    draw(cx);
    cx.simulate_keystrokes("enter");
    assert!(cx.update(|_, cx| view.read(cx).question.is_none()));
    run_until(&source, 42);
    draw(cx);
    let names: Vec<String> = rows(cx).rows.iter().map(|row| row.name.clone()).collect();
    assert!(
        !names.iter().any(|name| name == "Lanternfish Video"),
        "{names:?}"
    );
}

#[gpui_kit::test]
fn letters_typed_in_the_table_start_the_filter_and_ctrl_tab_turns_the_page(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    draw(cx);

    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(
        cx.update(|_, cx| view.read(cx).page),
        crate::Page::Processes
    );
    draw(cx);
    cx.update(|window, cx| {
        let focus = view.read(cx).table_focus.clone();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("l a");
    draw(cx);
    cx.update(|window, cx| {
        let view = view.read(cx);
        assert_eq!(view.table.filter, "la");
        assert_eq!(view.search.read(cx).value(), "la");
        assert!(view.search.focus_handle(cx).is_focused(window));
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("ctrl-shift-tab");
    cx.update(|_, cx| {
        assert_eq!(view.read(cx).table.filter, "");
        assert_eq!(view.read(cx).page, crate::Page::Now);
    });
}

#[gpui_kit::test]
fn settings_comes_last_and_deletes_history_only_after_its_question(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::Calm);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 5);
    draw(cx);

    // Before Now comes Settings, the last page.
    cx.simulate_keystrokes("ctrl-shift-tab");
    draw(cx);
    let state = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).history.state());
    assert_eq!(cx.update(|_, cx| view.read(cx).page), crate::Page::Settings);
    assert!(state(cx).keep);

    // A pause of an hour, then on again; then until tomorrow, which turning off ends.
    let pause = |cx: &mut VisualTestContext, how| {
        cx.update(|_, cx| view.update(cx, |view, cx| view.pause_history(how, cx)));
        draw(cx);
    };
    let now = source.latest().unwrap().unix_s;
    pause(cx, crate::settings::Pause::Hour);
    assert_eq!(state(cx).paused_until, Some(now + 3600));
    pause(cx, crate::settings::Pause::GoOn);
    assert_eq!(state(cx).paused_until, None);
    pause(cx, crate::settings::Pause::Tomorrow);
    let until = state(cx).paused_until.unwrap();
    assert!(until > now && until <= now + 86_400 && until % 86_400 == 0);

    // Enter and Esc in the question keep everything, and the page cannot turn meanwhile.
    let ask = |cx: &mut VisualTestContext, ask| {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.ask_about_history(ask, window, cx));
        });
        draw(cx);
    };
    ask(cx, crate::settings::Ask::Delete(Deletion::All));
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(cx.update(|_, cx| view.read(cx).page), crate::Page::Settings);
    cx.simulate_keystrokes("enter");
    assert!(cx.update(|_, cx| view.read(cx).history_ask.is_none()));
    ask(cx, crate::settings::Ask::TurnOff);
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx).erasing, Erasing::None);
    assert!(state(cx).keep);

    // Only the button that deletes does.
    ask(cx, crate::settings::Ask::TurnOff);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.answer_about_history(true, window, cx));
    });
    draw(cx);
    assert!(!state(cx).keep);
    assert_eq!(state(cx).erasing, Erasing::Done);
    assert_eq!(state(cx).paused_until, None);
}

#[gpui_kit::test]
fn an_app_that_is_not_recorded_is_chosen_asked_about_and_recorded_again(cx: &mut TestAppContext) {
    use crate::settings::{Ask, Picking};
    use tasklumen_core::history::HistoryControl as _;
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::Calm);
    let history = Arc::new(NoFile::with_past(MemStore::with_past(source.past())));
    let (view, cx, _) = open_with(source.clone(), history.clone(), cx);
    run_until(&source, 5);
    draw(cx);
    cx.simulate_keystrokes("ctrl-shift-tab");
    draw(cx);
    assert_eq!(cx.update(|_, cx| view.read(cx).page), crate::Page::Settings);

    let now = source.latest().unwrap().unix_s;
    let month = tasklumen_core::history::TimeRange {
        start: now - 30 * 86_400,
        end: now,
    };
    let picking = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).picking.clone());
    let pick = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |view, cx| view.pick_not_recorded(cx)));
        draw(cx);
    };
    let choose = |cx: &mut VisualTestContext, app: tasklumen_core::history::NotRecorded| {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| view.choose_not_recorded(app, window, cx));
        });
        draw(cx);
    };

    // The list has the apps of the history by name; the sum of the others is none of them.
    pick(cx);
    let Picking::Open(apps) = picking(cx) else {
        panic!("the apps are listed");
    };
    assert!(apps.len() > 3, "{} apps", apps.len());
    let app = apps[0].clone();
    assert!(
        history
            .apps(month)
            .apps
            .iter()
            .any(|one| one.key == app.key)
    );

    // "Cancel" in the question changes nothing.
    choose(cx, app.clone());
    assert_eq!(picking(cx), Picking::Closed);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).history_ask.clone()),
        Some(Ask::LeaveOut(app.clone()))
    );
    cx.simulate_keystrokes("enter");
    assert!(history.state().not_recorded.is_empty());

    // "Stop recording": the app is gone from the history, and listed in Settings.
    pick(cx);
    choose(cx, app.clone());
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.answer_about_history(true, window, cx));
    });
    draw(cx);
    assert_eq!(history.state().not_recorded, std::slice::from_ref(&app));
    assert!(
        history
            .apps(month)
            .apps
            .iter()
            .all(|one| one.key != app.key)
    );
    pick(cx);
    let Picking::Open(left) = picking(cx) else {
        panic!("the apps are listed");
    };
    assert!(
        left.iter().all(|one| one.key != app.key),
        "not offered twice"
    );

    // "Record again" takes it off the list.
    cx.update(|_, cx| view.update(cx, |view, cx| view.record_again(&app, cx)));
    draw(cx);
    assert!(history.state().not_recorded.is_empty());
}
#[gpui_kit::test]
fn app_history_shows_the_days_of_the_range_and_nothing_once_cleared(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::Calm);
    let history = Arc::new(NoFile::with_past(MemStore::with_past(source.past())));
    let (view, cx, _) = open_with(source.clone(), history, cx);
    run_until(&source, 5);
    draw(cx);

    // After Performance comes App history. Its answer comes from another thread.
    cx.simulate_keystrokes("ctrl-tab ctrl-tab ctrl-tab");
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).page),
        crate::Page::AppHistory
    );
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = view.read(cx);
            crate::app_history::page(&view.app_history, view.history.state().keep, 0, &view.texts)
        })
    };
    let week = shown(cx);
    assert!(week.rows.len() > 5, "{} rows", week.rows.len());
    assert!(week.since.is_some());
    assert!(week.can_clear);

    cx.update(|_, cx| view.update(cx, |view, cx| view.choose_range(1, cx)));
    draw(cx);
    assert_eq!(cx.update(|_, cx| view.read(cx).app_history.days), 1);
    let today = shown(cx);
    assert!(today.rows.len() < week.rows.len() + 1 && today.ranges[0].2);

    // "Clear history" asks first, then the page asks again and has nothing.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.ask_about_history(crate::settings::Ask::Delete(Deletion::All), window, cx);
        });
    });
    draw(cx);
    assert_eq!(shown(cx), today, "nothing changes before the answer");
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.answer_about_history(true, window, cx));
    });
    draw(cx);
    let cleared = shown(cx);
    assert!(cleared.rows.is_empty());
    assert_eq!(
        cleared.note.as_deref(),
        Some("Nothing recorded yet for today.")
    );
    assert!(!cleared.can_clear);
}

#[gpui_kit::test]
fn the_calm_page_shows_the_last_hour_and_look_back_opens_from_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::Calm);
    let history = Arc::new(NoFile::with_past(MemStore::with_past(source.past())));
    let (view, cx, _) = open_with(source.clone(), history, cx);
    let asked = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).now_hour.asked);
    draw(cx);
    run_until(&source, 2);
    assert_eq!(asked(cx), 0, "nothing is read before the start is settled");

    // Calm after its first check: the last hour comes from another thread.
    run_until(&source, 15);
    for _ in 0..3 {
        draw(cx);
    }
    let hour = cx.update(|_, cx| {
        let view = view.read(cx);
        let snapshot = view.source.latest().unwrap();
        crate::look_back::page(&view.now_hour, true, 30, 0, &snapshot, &view.texts)
    });
    assert_eq!(hour.columns.len(), 60);
    let (newest, line) = hour
        .newest
        .clone()
        .expect("the demo had a finding in this hour");
    assert!(line.contains("Processor busy: Lanternfish Video"), "{line}");

    // Its finding opens Look back over 24 hours, with it chosen. Now stays selected in the list.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_look_back(1, Some(newest), window, cx)
        });
    });
    draw(cx);
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.page, crate::Page::LookBack);
            assert!(super::pages::same(view.page, crate::Page::Now));
            view.shown_look_back().unwrap()
        })
    };
    let day = shown(cx);
    assert!(day.findings.len() >= 2, "{:?}", day.findings);
    assert_eq!(day.chosen, Some(newest));
    assert!(day.said.is_some());

    // Left is earlier in time, Right later; Up in the list is later too.
    cx.simulate_keystrokes("left");
    let earlier = day.findings[day.findings.len() - 2];
    assert_eq!(shown(cx).chosen, Some(earlier));
    cx.simulate_keystrokes("right");
    assert_eq!(shown(cx).chosen, Some(newest));
    cx.simulate_keystrokes("down up");
    assert_eq!(shown(cx).chosen, Some(newest));

    // Esc and Alt+Left go back to Now.
    let page = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).page);
    cx.simulate_keystrokes("escape");
    assert_eq!(page(cx), crate::Page::Now);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.open_look_back(0, None, window, cx));
    });
    draw(cx);
    assert_eq!(page(cx), crate::Page::LookBack);
    cx.simulate_keystrokes("alt-left");
    assert_eq!(page(cx), crate::Page::Now);
}

#[gpui_kit::test]
fn a_copy_goes_only_where_the_user_saves_it(cx: &mut TestAppContext) {
    use crate::settings::Copying;
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::Calm);
    let history = Arc::new(NoFile::with_past(MemStore::with_past(source.past())));
    let (view, cx, _) = open_with(source.clone(), history, cx);
    run_until(&source, 5);
    draw(cx);
    let copying = |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).copying.clone());
    let save = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |view, cx| view.save_copy(cx)));
        draw(cx);
    };
    let written = || SAVED.lock().unwrap().len();

    // "Cancel" in the dialog of Windows writes nothing.
    let before = written();
    save(cx);
    assert_eq!(copying(cx), Copying::Choosing);
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    draw(cx);
    assert_eq!(copying(cx), Copying::Idle);
    assert_eq!(written(), before);

    // A name that ends in .json gets everything, for a program.
    save(cx);
    let file = std::path::PathBuf::from("C:/copies/history.json");
    cx.simulate_new_path_selection(|_| Some(file.clone()));
    draw(cx);
    assert_eq!(copying(cx), Copying::Saved("history.json".into(), false));
    let saved = SAVED.lock().unwrap().clone();
    let (path, text) = saved.iter().rfind(|(path, _)| *path == file).unwrap();
    assert_eq!(*path, file);
    let all: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(all["format"], "tasklumen-history");

    // Any other name gets a table.
    save(cx);
    let table = std::path::PathBuf::from("C:/copies/history.csv");
    cx.simulate_new_path_selection(|_| Some(table.clone()));
    draw(cx);
    assert_eq!(copying(cx), Copying::Saved("history.csv".into(), true));
    let saved = SAVED.lock().unwrap().clone();
    let (_, text) = saved.iter().rfind(|(path, _)| *path == table).unwrap();
    assert!(text.starts_with("time,"), "{}", &text[..40]);
}

#[gpui_kit::test]
fn the_menu_of_a_row_opens_from_the_keys_and_turns_on_efficiency_mode(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(crate::init);
    let source = sim(Story::CpuHog);
    let (view, cx, _) = open(source.clone(), cx);
    run_until(&source, 40);
    let texts = Texts::english();
    let hog = source
        .latest()
        .and_then(|snapshot| {
            snapshot.apps.data.value().and_then(|apps| {
                apps.iter()
                    .find(|group| texts.title(&group.title) == "Lanternfish Video")
                    .map(|group| group.id)
            })
        })
        .unwrap();
    view.update(cx, |view, cx| {
        view.page = crate::Page::Processes;
        view.select(Some(RowRef::App(hog)));
        cx.notify();
    });
    draw(cx);
    cx.update(|window, cx| {
        let focus = view.read(cx).table_focus.clone();
        window.focus(&focus, cx);
    });

    // Shift+F10 opens it with the keyboard on the first entry; Esc closes it again.
    cx.simulate_keystrokes("shift-f10");
    draw(cx);
    let chosen = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).menu.as_ref().map(|menu| menu.chosen))
    };
    assert_eq!(chosen(cx), Some(Some(0)));
    cx.simulate_keystrokes("escape");
    assert_eq!(chosen(cx), None);

    // Down to "Turn on efficiency mode", past the line, and Enter.
    cx.simulate_keystrokes("shift-f10");
    draw(cx);
    cx.simulate_keystrokes("down down");
    let entry = cx.update(|_, cx| {
        let menu = view.read(cx).menu.as_ref().unwrap();
        super::menu::entry_at(menu.chosen.unwrap())
    });
    assert_eq!(entry, Some(super::menu::Entry::Eco));
    cx.simulate_keystrokes("enter");
    assert_eq!(chosen(cx), None);
    run_until(&source, 42);
    draw(cx);
    let eco: Vec<_> = source
        .latest()
        .and_then(|snapshot| {
            let apps = snapshot.apps.data.value()?;
            let procs = snapshot.procs.data.value()?;
            let group = apps.group(hog)?;
            Some(
                group
                    .members
                    .iter()
                    .filter_map(|id| procs.get(*id).map(|row| row.eco))
                    .collect(),
            )
        })
        .unwrap();
    // The processes on the screen show it; the others are not read until they are.
    use tasklumen_core::model::{Eco, Sig};
    assert!(eco.contains(&Sig::Value(Eco::EfficiencyMode)), "{eco:?}");
    assert!(!eco.contains(&Sig::Value(Eco::Off)), "{eco:?}");

    // The program file of the row was read after it was selected, and the open menu shows it.
    cx.simulate_keystrokes("shift-f10");
    draw(cx);
    let file = cx.update(|_, cx| view.read(cx).menu.as_ref().unwrap().offer.file.clone());
    assert!(
        file.as_ref().is_some_and(|file| file.ends_with(".exe")),
        "{file:?}"
    );
    cx.simulate_keystrokes("escape");

    // The menu now offers to turn it off, and "End task" opens the question.
    cx.simulate_keystrokes("shift-f10");
    draw(cx);
    let word = cx.update(|_, cx| {
        let menu = view.read(cx).menu.as_ref().unwrap();
        menu.offer.eco_on
    });
    assert!(!word);
    cx.simulate_keystrokes("down enter");
    assert!(cx.update(|_, cx| view.read(cx).question.is_some()));
}
