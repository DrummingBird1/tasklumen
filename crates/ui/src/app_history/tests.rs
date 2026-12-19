use super::*;
use tasklumen_core::{
    history::{AppTotal, NetTotal},
    model::AppKey,
};

fn app(name: &str, cpu_minutes: u64, io_mb: u64, net_mb: Option<u64>) -> AppTotal {
    AppTotal {
        key: AppKey::of_program(None, &format!("{name}.exe")),
        name: name.into(),
        kind: AppKind::App,
        publisher: None,
        cov_s: 7 * 86_400,
        cpu_ms: cpu_minutes * 60_000,
        io: io_mb << 20,
        net: net_mb.map(|mb| NetTotal {
            cov_s: 86_400,
            rx: mb << 20,
            tx: 0,
            metered: 0,
        }),
    }
}

fn asked(apps: Vec<AppTotal>, since: Option<i64>) -> Asked {
    Asked {
        answer: Some(AppHistory { apps, since }),
        ..Asked::default()
    }
}

#[test]
fn the_range_is_whole_days_ending_with_today() {
    // 2025-12-17 19:33 UTC.
    let now = 1_766_000_000;
    let today = 1_765_929_600;
    assert_eq!(
        range(1, now),
        TimeRange {
            start: today,
            end: today + DAY
        }
    );
    assert_eq!(range(7, now).start, today - 6 * DAY);
    assert_eq!(range(30, now).start, today - 29 * DAY);
}

#[test]
fn the_largest_comes_first_with_hours_and_minutes() {
    let texts = Texts::english();
    let shown = page(
        &asked(
            vec![
                app("Notes", 4, 12, None),
                app("Northwind Browser", 65, 3 * 1024, None),
            ],
            None,
        ),
        true,
        0,
        &texts,
    );
    assert_eq!(shown.count, "2 apps");
    assert_eq!(shown.note, None);
    assert!(shown.can_clear);
    let names: Vec<_> = shown.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Northwind Browser", "Notes"]);
    let browser = &shown.rows[0];
    assert_eq!(browser.cpu, "1:05");
    assert_eq!(browser.share, 1.);
    assert_eq!(browser.io, "3.0 GB");
    assert_eq!(shown.rows[1].cpu, "0:04");
    assert!(!browser.rest);
    let chosen: Vec<_> = shown
        .ranges
        .iter()
        .map(|(days, name, chosen)| (*days, name.as_str(), *chosen))
        .collect();
    assert_eq!(
        chosen,
        [
            (1, "Today", false),
            (7, "7 days", true),
            (30, "30 days", false)
        ]
    );
}

#[test]
fn a_network_that_was_never_measured_is_a_dash_with_its_reason() {
    let texts = Texts::english();
    let shown = page(
        &asked(vec![app("Notes", 4, 12, None)], None),
        true,
        0,
        &texts,
    );
    let net = &shown.rows[0].net;
    assert_eq!(net.text, crate::now::MISSING);
    assert_eq!(
        net.why.as_deref(),
        Some(
            "Network use cannot be read. It needs the Tasklumen service, which was not running \
             while this app was used."
        )
    );
    assert_eq!(shown.net_note, None);

    let shown = page(
        &asked(
            vec![app("Notes", 4, 12, None), app("Mail", 2, 1, Some(5))],
            None,
        ),
        true,
        0,
        &texts,
    );
    assert_eq!(shown.rows[1].net.text, "5 MB");
    assert_eq!(
        shown.net_note.as_deref(),
        Some("Network use was measured only while the Tasklumen service ran.")
    );
}

#[test]
fn what_has_no_row_of_its_own_adds_up_in_the_last_row() {
    let texts = Texts::english();
    let mut apps: Vec<_> = (0..23)
        .map(|at| app(&format!("App {at:02}"), 100 - at, 1, None))
        .collect();
    apps.push(AppTotal {
        kind: AppKind::Others,
        ..app("Others", 10, 1, None)
    });
    let shown = page(&asked(apps, None), true, 0, &texts);
    assert_eq!(shown.count, "23 apps");
    assert_eq!(shown.rows.len(), SHOWN + 1);
    let rest = shown.rows.last().unwrap();
    assert!(rest.rest);
    assert_eq!(rest.name, "3 more apps and parts of Windows");
    // 80, 79 and 78 minutes of the apps after the twentieth, and 10 of all others.
    assert_eq!(rest.cpu, "4:07");

    let shown = page(
        &asked(
            vec![
                app("Notes", 4, 1, None),
                AppTotal {
                    kind: AppKind::Others,
                    ..app("Others", 1, 1, None)
                },
            ],
            None,
        ),
        true,
        0,
        &texts,
    );
    assert_eq!(
        shown.rows.last().map(|row| row.name.as_str()),
        Some("Other apps and parts of Windows")
    );
}

#[test]
fn reading_nothing_and_off_have_no_rows() {
    let texts = Texts::english();
    let reading = page(&Asked::default(), true, 0, &texts);
    assert!(reading.rows.is_empty());
    assert_eq!(reading.note, None);
    assert!(!reading.can_clear);

    let nothing = page(&asked(Vec::new(), None), true, 0, &texts);
    assert_eq!(
        nothing.note.as_deref(),
        Some("Nothing recorded yet for the last 7 days.")
    );
    let today = page(
        &Asked {
            days: 1,
            ..asked(Vec::new(), None)
        },
        true,
        0,
        &texts,
    );
    assert_eq!(
        today.note.as_deref(),
        Some("Nothing recorded yet for today.")
    );

    let off = page(
        &asked(vec![app("Notes", 4, 1, None)], None),
        false,
        0,
        &texts,
    );
    assert!(off.rows.is_empty());
    assert_eq!(
        off.note.as_deref(),
        Some("There is no history while it is off. It can be turned on in Settings.")
    );
}

#[test]
fn the_first_day_is_the_date_of_this_pc() {
    let texts = Texts::english();
    // 2025-11-02 23:00 UTC is already 3 November two hours east of it.
    let since = 1_762_124_400;
    let line = |offset| {
        page(
            &asked(vec![app("Notes", 4, 1, None)], Some(since)),
            true,
            offset,
            &texts,
        )
        .since
    };
    assert_eq!(
        line(7200).as_deref(),
        Some("Recorded on this PC since 3 November. Nothing from before that is known.")
    );
    assert_eq!(
        line(0).as_deref(),
        Some("Recorded on this PC since 2 November. Nothing from before that is known.")
    );
    assert_eq!(day_and_month(951_782_400, 0), (29, 2), "2000-02-29");
    assert_eq!(day_and_month(0, 0), (1, 1));
}
