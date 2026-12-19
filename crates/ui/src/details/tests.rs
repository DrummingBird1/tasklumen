use super::*;
use tasklumen_core::model::{Mono, ProbeSource};
use tasklumen_core::sim::{SimProbe, Story};

fn after(story: Story, seconds: u64) -> SimProbe {
    let source = SimProbe::new(story, 7, 1_766_000_000);
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
    source
}

#[test]
fn megabytes_and_processor_time_are_written_as_task_manager_writes_them() {
    assert_eq!(megabytes(0), "0");
    assert_eq!(megabytes(1_178_599_424), "1,124");
    assert_eq!(megabytes(5 * 1024 * MB), "5,120");
    assert_eq!(duration(Ticks(0)), "0:00:00");
    assert_eq!(duration(Ticks(74_910_000_000)), "2:04:51");
}

#[test]
fn every_process_has_a_row_sorted_by_memory_with_the_highest_marked() {
    let texts = Texts::english();
    let source = after(Story::MemoryPressure, 30);
    let snapshot = source.latest();
    let procs = snapshot
        .as_ref()
        .unwrap()
        .procs
        .data
        .value()
        .unwrap()
        .rows
        .len();
    let table = table(snapshot.as_deref(), &View::default(), "", &texts).unwrap();
    assert_eq!(table.rows.len(), procs);
    assert!(table.rows[0].top);
    assert_eq!(table.rows.iter().filter(|row| row.top).count(), 1);
    let memory = |row: &Row| row.cells[4].text.replace(',', "").parse::<u64>().unwrap();
    assert!(
        table
            .rows
            .windows(2)
            .all(|pair| memory(&pair[0]) >= memory(&pair[1]))
    );
    assert!(
        table.title.contains("processes are using"),
        "{}",
        table.title
    );
    let total = table.heads.iter().find(|head| head.sort == Sort::Memory);
    assert!(total.and_then(|head| head.total.as_ref()).is_some());
    for row in &table.rows {
        for cell in &row.cells {
            match &cell.why {
                Some(why) => {
                    assert_eq!(cell.text, MISSING);
                    assert!(
                        !why.contains("details-") && !why.contains("missing-"),
                        "{why}"
                    );
                }
                None => assert_ne!(cell.text, MISSING),
            }
        }
    }
}

#[test]
fn the_filter_finds_name_and_pid_and_says_when_nothing_matches() {
    let texts = Texts::english();
    let source = after(Story::CpuHog, 30);
    let snapshot = source.latest();
    let all = table(snapshot.as_deref(), &View::default(), "", &texts).unwrap();
    let first = all.rows[0].clone();
    let by_pid = table(
        snapshot.as_deref(),
        &View::default(),
        &first.id.pid.to_string(),
        &texts,
    )
    .unwrap();
    assert!(by_pid.rows.iter().any(|row| row.id == first.id));
    let word = first.name[..4].to_uppercase();
    let by_name = table(snapshot.as_deref(), &View::default(), &word, &texts).unwrap();
    assert!(by_name.rows.iter().any(|row| row.id == first.id));
    assert!(by_name.rows.len() < all.rows.len());
    let none = table(snapshot.as_deref(), &View::default(), "zebra", &texts).unwrap();
    assert!(none.rows.is_empty());
    assert_eq!(none.none.as_deref(), Some("No process matches “zebra”."));
}

#[test]
fn the_title_follows_the_selection_and_names_sort_from_a() {
    let texts = Texts::english();
    let source = after(Story::Calm, 30);
    let snapshot = source.latest();
    let view = View {
        sort: Sort::Name,
        selected: None,
    };
    let by_name = table(snapshot.as_deref(), &view, "", &texts).unwrap();
    let names: Vec<String> = by_name
        .rows
        .iter()
        .map(|row| row.name.to_lowercase())
        .collect();
    assert!(names.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(by_name.rows.iter().all(|row| !row.top));
    let chosen = by_name.rows[3].clone();
    let view = View {
        sort: Sort::Name,
        selected: Some(chosen.id),
    };
    let table = table(snapshot.as_deref(), &view, "", &texts).unwrap();
    let pid = format!("PID {}", chosen.id.pid);
    assert!(table.title.starts_with(&chosen.name), "{}", table.title);
    assert!(table.title.contains(&pid), "{}", table.title);
    assert!(table.rows[3].selected);
}

#[test]
fn the_demand_asks_for_the_rows_from_the_top_of_the_list_and_the_selected_one() {
    let texts = Texts::english();
    let source = after(Story::Calm, 30);
    let snapshot = source.latest();
    let all = table(snapshot.as_deref(), &View::default(), "", &texts).unwrap();
    let last = all.rows.last().unwrap().id;
    let view = View {
        selected: Some(last),
        ..View::default()
    };
    let ids = shown(snapshot.as_deref(), &view, "", 2, &texts);
    assert_eq!(ids[0], all.rows[2].id);
    assert!(ids.contains(&last));
    assert!(ids.len() <= 49);
}

#[test]
fn a_narrow_window_keeps_the_sorted_column() {
    assert_eq!(fit(900., Sort::Memory).len(), 6);
    let narrow = fit(196. + 66. + 111. + 10., Sort::Memory);
    assert_eq!(narrow, [Sort::Pid, Sort::Memory]);
    let narrower = fit(196. + 111., Sort::Memory);
    assert_eq!(narrower, [Sort::Memory]);
}
