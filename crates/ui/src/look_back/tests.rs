use super::*;
use tasklumen_core::{
    history::{Gap, Metric},
    model::{AppKey, Mono, ProbeSource},
    sim::{SimProbe, Story},
};

/// The calm PC of the demo, a few seconds after its start: 2025-12-17, 19:33 UTC.
fn snapshot() -> Snapshot {
    let source = SimProbe::new(Story::Calm, 7, 1_766_000_000);
    let begins = source.begins().0;
    for second in 0..=3 {
        source.pump(Mono(begins + second * 1000));
    }
    (*source.latest().expect("it measured")).clone()
}

fn minute(t: i64, cpu: f32, cov_s: u32) -> Bucket {
    Bucket {
        t,
        cov_s,
        values: vec![(Metric::Cpu, cpu), (Metric::CpuLow, 0.)],
    }
}

fn verdict(start: i64, minutes: i64, variant: VariantId, rule: RuleId, app: &str) -> StoredVerdict {
    let args = match variant {
        VariantId::DiskBusyNamed => Args::from([(ArgName::Speed, Arg::Speed(118. * 1_048_576.))]),
        _ => Args::default(),
    };
    StoredVerdict {
        t_start: start,
        t_end: Some(start + minutes * MINUTE),
        rule: Some(rule),
        variant,
        app: Some((AppKey::of_program(None, &format!("{app}.exe")), app.into())),
        args,
        score: 1.,
        user: None,
    }
}

fn asked(range: usize, time: TimeRange, answer: LookBack) -> Asked {
    Asked {
        range,
        answer: Some((time, answer)),
        ..Asked::default()
    }
}

#[test]
fn the_picture_is_whole_columns_and_ends_with_the_last_whole_minute() {
    // 19:33:20 UTC.
    let now = 1_766_000_000;
    let hour = RANGES[0].time(now, 0);
    assert_eq!(hour.end, now - 20, "19:33, after the minute of 19:32");
    assert_eq!(hour.end - hour.start, HOUR);
    // Two hours east of UTC it is 21:33, so the column of 21:20 to 21:40 is the newest.
    let day = RANGES[1].time(now, 2 * HOUR);
    assert_eq!(day.end, now + 400);
    let columns: Vec<_> = RANGES.iter().map(|range| range.columns()).collect();
    assert_eq!(columns, [60, 72, 84, 90]);
}

#[test]
fn a_column_is_its_highest_minute_and_a_hole_says_why() {
    let texts = Texts::english();
    let snapshot = snapshot();
    let time = RANGES[0].time(snapshot.unix_s, 0);
    let at = |column: i64| time.start + column * MINUTE;
    let mut buckets = Vec::new();
    for column in 0..60 {
        let cpu = match column {
            10 => 0.95,
            20..30 | 40 => continue,
            _ => 0.2,
        };
        buckets.push(minute(at(column), cpu, 60));
    }
    // Only ten seconds measured: no column.
    buckets.push(minute(at(40), 0.9, 10));
    let answer = LookBack {
        step_s: 60,
        buckets,
        verdicts: Vec::new(),
        gaps: vec![Gap {
            range: TimeRange {
                start: at(20),
                end: at(30),
            },
            why: GapKind::PcOff,
        }],
        until: Some(time.end),
    };
    let shown = page(&asked(0, time, answer), true, 30, 0, &snapshot, &texts);

    assert_eq!(shown.columns.len(), 60);
    let high = &shown.columns[10];
    assert!(high.above, "0.95 of the processor is above 0.85");
    let expected = 0.95 / 0.85 / TOP;
    assert!(
        high.height
            .is_some_and(|height| (height - expected).abs() < 0.01)
    );
    assert!(!shown.columns[11].above && shown.columns[11].height.is_some());
    let holes: Vec<_> = shown
        .holes
        .iter()
        .map(|hole| (hole.first, hole.count, hole.words.as_str()))
        .collect();
    assert_eq!(
        holes,
        [
            (20, 10, "The PC was off"),
            (40, 1, "Nothing was measured here")
        ]
    );
    assert_eq!(
        shown.title.plain(),
        "Nothing slowed your PC down in the last hour."
    );
    // A gap of ten minutes is also a row of the list. A finding there is none, so nothing was said.
    assert_eq!(
        shown.rows,
        [
            Row::Day("Today".into()),
            Row::Gap {
                times: format!("{} to {}", clock(at(20), 0), clock(at(30), 0)),
                words: "The PC was off".into(),
                length: "10 min".into(),
            }
        ]
    );
    assert!(shown.said.is_none() && shown.chosen_column.is_none());
}

#[test]
fn the_list_is_the_newest_first_by_day_and_says_what_was_said() {
    let texts = Texts::english();
    let snapshot = snapshot();
    let time = RANGES[1].time(snapshot.unix_s, 0);
    let today = 1_765_929_600;
    let at = |hours: i64, minutes: i64| today + hours * HOUR + minutes * MINUTE;
    let disk = verdict(
        at(14, 5),
        3,
        VariantId::DiskBusyNamed,
        RuleId::R03,
        "Harbor Sync",
    );
    let memory = verdict(
        at(-24 + 21, 40),
        25,
        VariantId::MemLowNamed,
        RuleId::R01,
        "Northwind Browser",
    );
    let off = Gap {
        range: TimeRange {
            start: at(-24 + 23, 18),
            end: at(7, 52),
        },
        why: GapKind::PcOff,
    };
    let answer = LookBack {
        step_s: 60,
        buckets: Vec::new(),
        verdicts: vec![memory, disk],
        gaps: vec![off],
        until: Some(snapshot.unix_s),
    };
    let shown = page(&asked(1, time, answer), true, 30, 0, &snapshot, &texts);

    assert_eq!(
        shown.title.plain(),
        "Something slowed your PC down 2 times in the last 24 hours."
    );
    let stressed: String = shown
        .title
        .paragraphs
        .iter()
        .flatten()
        .filter(|span| span.strong)
        .map(|span| span.text.as_str())
        .collect();
    assert_eq!(stressed, "2 times");
    let finding = |time: &str, title: &str, length: &str, chosen: bool| Row::Finding {
        at: 0,
        time: time.into(),
        title: title.into(),
        length: length.into(),
        chosen,
    };
    let rows: Vec<Row> = shown
        .rows
        .iter()
        .cloned()
        .map(|mut row| {
            if let Row::Finding { at, .. } = &mut row {
                *at = 0;
            }
            row
        })
        .collect();
    assert_eq!(
        rows,
        [
            Row::Day("Today".into()),
            finding("14:05", "Disk busy: Harbor Sync", "3 min", true),
            Row::Day("Yesterday".into()),
            Row::Gap {
                times: "23:18 to 7:52".into(),
                words: "The PC was off".into(),
                length: "8 h 34 min".into(),
            },
            finding("21:40", "Memory low: Northwind Browser", "25 min", false),
        ]
    );

    let said = shown.said.expect("the newest is chosen");
    assert_eq!(said.heading, "What Tasklumen said at 14:05");
    assert_eq!(
        said.sentence.plain(),
        "The disk is fully busy. Harbor Sync is reading and writing the most, 118 MB/s."
    );
    assert_eq!(said.when, "From 14:05 to 14:08, 3 minutes.");
    assert_eq!(
        shown.newest,
        Some((at(14, 5), "14:05 Disk busy: Harbor Sync, 3 minutes".into()))
    );
    assert_eq!(
        said.app,
        Some(AppNow::Gone("Harbor Sync is not running now.".into()))
    );
    assert_eq!(
        shown.chosen_column,
        Some(((at(14, 5) - time.start) / 1200) as usize)
    );
}

#[test]
fn another_finding_can_be_chosen_and_the_history_can_be_off() {
    let texts = Texts::english();
    let snapshot = snapshot();
    let time = RANGES[1].time(snapshot.unix_s, 0);
    let older = verdict(
        time.start + HOUR,
        2,
        VariantId::CpuNamed,
        RuleId::R02,
        "Papercut",
    );
    let newer = verdict(
        time.start + 2 * HOUR,
        2,
        VariantId::DiskBusyNamed,
        RuleId::R03,
        "B",
    );
    let newer_start = newer.t_start;
    let answer = LookBack {
        step_s: 60,
        verdicts: vec![older.clone(), newer],
        until: Some(snapshot.unix_s),
        ..LookBack::default()
    };
    let mut question = asked(1, time, answer);
    question.chosen = Some(older.t_start);
    let shown = page(&question, true, 30, 0, &snapshot, &texts);
    let chosen: Vec<_> = shown
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Finding { at, chosen, .. } => Some((*at, *chosen)),
            _ => None,
        })
        .collect();
    assert_eq!(chosen, [(newer_start, false), (older.t_start, true)]);
    assert_eq!(shown.chosen_column, Some(3));

    // An answer about another time is not shown: the range has moved on.
    let mut moved = question.clone();
    if let Some((at, _)) = &mut moved.answer {
        at.start -= MINUTE;
    }
    assert!(page(&moved, true, 30, 0, &snapshot, &texts).rows.is_empty());

    // Kept for 7 days, the month cannot be chosen.
    let usable: Vec<bool> = page(&question, true, 7, 0, &snapshot, &texts)
        .ranges
        .iter()
        .map(|(_, _, usable)| *usable)
        .collect();
    assert_eq!(usable, [true, true, true, false]);

    let off = page(&question, false, 30, 0, &snapshot, &texts);
    assert!(off.off && off.columns.is_empty() && off.rows.is_empty());
    assert_eq!(off.title.plain(), "Look back needs the history.");
}

#[test]
fn lengths_are_short_in_the_list_and_words_in_the_sentence() {
    let texts = Texts::english();
    let short = |seconds| short_length(seconds, &texts);
    assert_eq!(short(45), "45 s");
    assert_eq!(short(3 * MINUTE), "3 min");
    assert_eq!(short(8 * HOUR + 34 * MINUTE), "8 h 34 min");
    assert_eq!(short(2 * HOUR), "2 h");
    let long = |seconds| long_length(seconds, &texts);
    assert_eq!(long(45), "45 seconds");
    assert_eq!(long(3 * MINUTE), "3 minutes");
    assert_eq!(long(5 * HOUR), "5 hours");
    assert_eq!(clock(1_766_000_000, 2 * HOUR), "21:33");
    assert_eq!(clock(1_766_000_000 - 19 * HOUR, 0), "0:33");
}
