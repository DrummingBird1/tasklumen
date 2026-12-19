use super::*;
use tasklumen_core::{
    history::{MemStore, NoFile},
    sim::{SimProbe, Story},
};

/// 2025-12-17, 19:33:20 UTC: the start of the simulated PC, with 30 days before it.
const NOW: i64 = 1_766_000_000;

fn demo() -> NoFile {
    let probe = SimProbe::new(Story::Calm, 7, NOW);
    NoFile::with_past(MemStore::with_past(probe.past()))
}

#[test]
fn the_name_says_which_kind_of_file() {
    assert_eq!(Format::of(Path::new("history.json")), Format::Program);
    assert_eq!(Format::of(Path::new("C:/a/History.JSON")), Format::Program);
    assert_eq!(Format::of(Path::new("history.csv")), Format::Table);
    assert_eq!(Format::of(Path::new("history")), Format::Table);
    assert_eq!(suggested_name(NOW, 0), "Tasklumen history 2025-12-17.csv");
    // Five hours later in the east it is the next day already.
    assert_eq!(
        suggested_name(NOW, 5 * HOUR),
        "Tasklumen history 2025-12-18.csv"
    );
}

#[test]
fn a_field_of_text_is_never_a_formula_and_keeps_its_commas() {
    assert_eq!(field("Harbor Sync"), "Harbor Sync");
    assert_eq!(field("=HYPERLINK(1)"), "'=HYPERLINK(1)");
    assert_eq!(field("-2+3"), "'-2+3");
    assert_eq!(field("Disk busy: A, B"), "\"Disk busy: A, B\"");
    assert_eq!(field("say \"hi\""), "\"say \"\"hi\"\"\"");
}

#[test]
fn everything_is_read_in_minutes_and_five_minutes_and_by_day() {
    let history = demo();
    let kept = read(&history, NOW);
    let steps: Vec<u32> = kept.parts.iter().map(|part| part.step_s).collect();
    assert_eq!(steps, [300, 60]);
    let minutes = &kept.parts[1];
    assert!(minutes.buckets.len() > 1000, "{}", minutes.buckets.len());
    let older = &kept.parts[0];
    assert!(older.buckets.iter().all(|bucket| bucket.t % 300 == 0));
    // The parts meet without a cut bucket.
    let last_older = older.buckets.last().unwrap().t + 300;
    assert!(last_older <= minutes.buckets[0].t);
    // The demo PC was off on some days.
    assert!(
        (20..=31).contains(&kept.days.len()),
        "{} days",
        kept.days.len()
    );
    assert!(!kept.is_empty());

    // Turned off, there is nothing.
    history.set_keep(false);
    assert!(read(&history, NOW).is_empty());
}

#[test]
fn the_table_has_a_row_for_each_bucket_with_what_was_found() {
    let kept = read(&demo(), NOW);
    let texts = Texts::english();
    let table = table(&kept, 0, &texts);
    let rows: Vec<&str> = table.split("\r\n").filter(|row| !row.is_empty()).collect();
    let buckets: usize = kept.parts.iter().map(|part| part.buckets.len()).sum();
    assert_eq!(rows.len(), buckets + 1);
    let head: Vec<&str> = rows[0].split(',').collect();
    assert_eq!(head[0], "time");
    assert!(head.contains(&"cpu (share)"));
    assert!(head.contains(&"disk-read (bytes/s)"));
    assert_eq!(head.last(), Some(&"found"));
    for row in &rows[1..] {
        assert_eq!(row.split(',').count(), head.len(), "{row}");
    }
    let first: Vec<&str> = rows[1].split(',').collect();
    assert!(first[0].starts_with("2025-11-"), "{}", first[0]);
    assert_eq!(first[2], "300");
    let last: Vec<&str> = rows.last().unwrap().split(',').collect();
    assert_eq!(last[2], "60");
    assert!(
        rows.iter()
            .any(|row| row.ends_with("Processor busy: Lanternfish Video")),
        "a finding of the last hour"
    );
}

#[test]
fn the_program_gets_everything_with_what_was_said() {
    let kept = read(&demo(), NOW);
    let texts = Texts::english();
    let text = program(&kept, NOW, 3600, &texts);
    let all: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(all["format"], "tasklumen-history");
    assert_eq!(all["version"], 1);
    assert_eq!(all["utc_offset_s"], 3600);
    assert_eq!(all["units"]["mem-available"], "bytes");
    let readings = all["readings"].as_array().unwrap();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[1]["step_s"], 60);
    let minute = &readings[1]["buckets"][0];
    assert!(minute["t"].is_i64() && minute["cpu"].is_f64(), "{minute}");

    let findings = all["findings"].as_array().unwrap();
    assert!(!findings.is_empty());
    let busy = findings
        .iter()
        .find(|finding| finding["title"] == "Processor busy: Lanternfish Video")
        .expect("the finding of the last hour");
    assert_eq!(busy["app"], "Lanternfish Video");
    assert!(busy["said"].as_str().unwrap().contains("Lanternfish Video"));
    assert!(busy["end"].as_i64().unwrap() > busy["start"].as_i64().unwrap());
    // Each finding once, the oldest first.
    let starts: Vec<i64> = findings
        .iter()
        .map(|f| f["start"].as_i64().unwrap())
        .collect();
    assert!(starts.windows(2).all(|two| two[0] <= two[1]));

    let gaps = all["gaps"].as_array().unwrap();
    assert!(gaps.iter().all(|gap| gap["why"].is_string()));
    let days = all["days"].as_array().unwrap();
    assert_eq!(days.last().unwrap()["day"], "2025-12-17");
    assert!(days[0]["apps"][0]["name"].is_string());
}
