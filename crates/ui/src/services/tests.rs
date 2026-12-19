use super::*;
use tasklumen_core::model::{Mono, ProbeSource};
use tasklumen_core::sim::{SimProbe, Story};

fn after(seconds: u64) -> SimProbe {
    let source = SimProbe::new(Story::Calm, 7, 1_766_000_000);
    let begins = source.begins().0;
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
    }
    source
}

fn rows(list: &List) -> &[Row] {
    match list {
        List::Rows { rows, .. } => rows,
        other => panic!("{other:?}"),
    }
}

#[test]
fn before_the_first_reading_the_page_says_it_is_reading() {
    let texts = Texts::english();
    assert_eq!(
        list(None, None, &texts),
        List::Reading("Reading the services…".into())
    );
}

#[test]
fn the_services_are_sorted_by_name_and_a_missing_value_is_a_dash_with_its_reason() {
    let texts = Texts::english();
    let source = after(70);
    let snapshot = source.latest();
    let list = list(snapshot.as_deref(), None, &texts);
    let rows = rows(&list);
    assert!(rows.len() > 5, "{}", rows.len());
    let names: Vec<String> = rows.iter().map(|row| row.name.to_lowercase()).collect();
    assert!(names.windows(2).all(|pair| pair[0] <= pair[1]), "{names:?}");
    for row in rows {
        for cell in [&row.what, &row.starts, &row.pid] {
            match &cell.why {
                Some(why) => {
                    assert_eq!(cell.text, MISSING);
                    assert!(!why.starts_with("missing-") && !why.starts_with("services-"));
                }
                None => assert!(!cell.text.is_empty() && cell.text != MISSING),
            }
        }
        // A service that is not running has no process.
        if !row.running {
            assert_eq!(row.pid.text, MISSING, "{}", row.name);
        }
        assert!(!row.state.starts_with("service-"), "{}", row.state);
    }
    let List::Rows { title, count, .. } = &list else {
        unreachable!()
    };
    assert!(title.ends_with("services are running."), "{title}");
    assert!(count.ends_with(" services"), "{count}");
}

#[test]
fn the_title_follows_the_selected_service() {
    let texts = Texts::english();
    let source = after(70);
    let snapshot = source.latest();
    let all = list(snapshot.as_deref(), None, &texts);
    let first = rows(&all)[0].clone();
    let chosen = list(snapshot.as_deref(), Some(&first.key), &texts);
    let List::Rows { title, rows, .. } = &chosen else {
        unreachable!()
    };
    assert!(title.starts_with(&first.name), "{title}");
    assert!(rows[0].selected);
    assert_eq!(rows.iter().filter(|row| row.selected).count(), 1);
}

#[test]
fn columns_leave_in_their_order_when_the_window_gets_narrow() {
    let all = Columns {
        what: true,
        starts: true,
        pid: true,
    };
    assert_eq!(Columns::fit(900.), all);
    assert_eq!(
        Columns::fit(NAME + STATE + WHAT + PID),
        Columns {
            starts: false,
            ..all
        }
    );
    assert_eq!(
        Columns::fit(NAME + STATE + WHAT),
        Columns {
            starts: false,
            pid: false,
            ..all
        }
    );
    assert_eq!(
        Columns::fit(NAME + STATE),
        Columns {
            what: false,
            starts: false,
            pid: false,
        }
    );
}
