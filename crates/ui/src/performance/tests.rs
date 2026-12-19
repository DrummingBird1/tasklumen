use super::*;
use tasklumen_core::model::{Mono, ProbeSource};
use tasklumen_core::sim::{SimProbe, Story};

/// A simulated PC after this many seconds, and the last minute as the view keeps it.
fn after(story: Story, seconds: u64) -> (SimProbe, Recent) {
    let source = SimProbe::new(story, 7, 1_766_000_000);
    let begins = source.begins().0;
    let mut recent = Recent::default();
    for second in 0..=seconds {
        source.pump(Mono(begins + second * 1000));
        if let Some(snapshot) = source.latest() {
            recent.push(&snapshot);
        }
    }
    (source, recent)
}

#[test]
fn the_last_minute_has_sixty_columns_and_forgets_older_ones() {
    let (_, recent) = after(Story::CpuHog, 90);
    let cpu = recent.series(|moment| moment.cpu);
    assert_eq!(cpu.len(), SECONDS);
    assert!(cpu.iter().all(Option::is_some), "{cpu:?}");
    assert!(recent.moments.len() <= SECONDS);

    // A second that is not there stays empty instead of being drawn at zero.
    let (_, mut short) = after(Story::Calm, 5);
    let newest = short.moments.back().unwrap().clone();
    short.moments.push_back(Moment {
        second: newest.second + 3,
        ..newest
    });
    let cpu = short.series(|moment| moment.cpu);
    assert!(cpu[SECONDS - 1].is_some());
    assert!(cpu[SECONDS - 2].is_none() && cpu[SECONDS - 3].is_none());
    assert!(cpu[SECONDS - 4].is_some());
}

#[test]
fn a_scale_by_value_ends_at_one_two_or_five_with_two_to_five_steps() {
    let scale = |highest| {
        let scale = Scale::by_value(highest, 0.);
        (scale.top, (scale.top / scale.step).round())
    };
    assert_eq!(scale(0.9), (1., 5.));
    assert_eq!(scale(1.9), (2., 4.));
    assert_eq!(scale(3.), (5., 5.));
    assert_eq!(scale(4.9), (10., 5.));
    assert_eq!(scale(700.), (1000., 5.));
    // A quiet chart keeps its least scale.
    let quiet = Scale::by_value(0., 1e6);
    assert_eq!(quiet.top, 1e6);
    for highest in [0.013, 0.2, 7.5, 61., 333., 12_345.] {
        let (top, steps) = scale(highest);
        assert!(top >= highest * 1.05 * 0.999, "{highest} {top}");
        assert!((2. ..=5.).contains(&steps), "{highest} {steps}");
    }
}

#[test]
fn the_list_has_every_device_with_its_reading_and_lights_only_what_a_rule_reports() {
    let texts = Texts::english();
    let (source, _) = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let entries = entries(snapshot.as_deref(), &source.statics(), &texts);
    assert_eq!(entries[0].view, PerfView::Cpu);
    assert_eq!(entries[0].name, "Processor");
    assert!(entries[0].reading.ends_with('%'));
    assert_eq!(entries[1].view, PerfView::Memory);
    assert!(entries[1].reading.contains(" / "), "{}", entries[1].reading);
    let disk = entries
        .iter()
        .find(|entry| matches!(entry.view, PerfView::Disk(_)))
        .expect("the PC has a disk");
    assert!(disk.name.starts_with("Disk "), "{}", disk.name);
    assert!(
        entries
            .iter()
            .all(|entry| entry.fill.is_none_or(|fill| (0. ..=1.).contains(&fill)))
    );
    assert!(entries.iter().filter(|entry| entry.lit).count() <= 1);
}

fn plain(sentence: &Sentence) -> String {
    sentence
        .paragraphs
        .iter()
        .flatten()
        .map(|span| span.text.as_str())
        .collect()
}

#[test]
fn each_page_begins_with_the_sentence_of_the_engine_and_the_name_of_its_device() {
    let texts = Texts::english();
    let (source, _) = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let statics = source.statics();
    let processor = head(PerfView::Cpu, snapshot.as_deref(), &statics, &texts);
    let processor = plain(&processor);
    assert!(processor.starts_with("The processor is "), "{processor}");
    for entry in entries(snapshot.as_deref(), &statics, &texts) {
        let marked = head(entry.view, snapshot.as_deref(), &statics, &texts);
        let words = plain(&marked);
        assert!(!words.contains("head-") && !words.contains('{'), "{words}");
        // The word for the device is marked, so that it can be strong.
        let res = marked.paragraphs.iter().flatten().any(|span| span.res);
        assert!(res, "{words}");
    }
}

#[test]
fn the_chart_of_the_processor_counts_to_100_percent_with_the_line_of_the_rules() {
    let texts = Texts::english();
    let (source, recent) = after(Story::CpuHog, 70);
    let snapshot = source.latest();
    let charts = charts(PerfView::Cpu, snapshot.as_deref(), &recent, &texts);
    let chart = &charts[0];
    assert_eq!(chart.height, 240.);
    let ticks: Vec<&str> = chart.ticks.iter().map(|tick| tick.1.as_str()).collect();
    assert_eq!(ticks, ["0", "20", "40", "60", "80", "100"]);
    assert_eq!(chart.unit, "%");
    let (at, words) = chart.limit.clone().expect("a rule counts from 85%");
    assert!((at - 0.85).abs() < 0.01, "{at}");
    assert_eq!(words, "Very busy from here");
    let line = &chart.lines[0];
    assert_eq!(line.values.len(), SECONDS);
    let inside = |value: &f32| (0. ..=1.).contains(value);
    assert!(line.values.iter().flatten().all(inside));
    assert_eq!(line.now, line.values[SECONDS - 1]);
    let stat = chart.stat.clone().unwrap();
    assert!(
        stat.starts_with("Lowest ") && stat.contains("highest"),
        "{stat}"
    );
}

#[test]
fn every_device_has_its_charts_and_facts_and_no_fact_is_zero_when_it_is_missing() {
    let texts = Texts::english();
    let (source, recent) = after(Story::MemoryPressure, 30);
    let snapshot = source.latest();
    let statics = source.statics();
    for entry in entries(snapshot.as_deref(), &statics, &texts) {
        let drawn = charts(entry.view, snapshot.as_deref(), &recent, &texts);
        assert!(!drawn.is_empty(), "{:?}", entry.view);
        let two = matches!(entry.view, PerfView::Nic(_));
        assert_eq!(drawn[0].lines.len(), if two { 2 } else { 1 });
        for fact in facts(entry.view, snapshot.as_deref(), &statics, &texts) {
            assert!(!fact.name.starts_with("fact-"), "{}", fact.name);
            match &fact.why {
                Some(why) => {
                    assert_eq!(fact.value, MISSING);
                    assert!(!why.starts_with("missing-"));
                }
                None => assert_ne!(fact.value, MISSING),
            }
        }
    }
}

#[test]
fn the_busiest_apps_are_compared_with_the_first() {
    let texts = Texts::english();
    let (source, _) = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let busy = busiest(PerfView::Cpu, snapshot.as_deref(), &texts, 3).unwrap();
    assert_eq!(busy.len(), 3);
    assert_eq!(busy[0].name, "Lanternfish Video");
    assert_eq!(busy[0].share, 1.);
    assert!(busy.windows(2).all(|pair| pair[0].share >= pair[1].share));
}

#[test]
fn the_cores_show_each_load_with_the_highest_of_the_minute() {
    let texts = Texts::english();
    let (source, recent) = after(Story::CpuHog, 40);
    let snapshot = source.latest();
    let cores = cores(snapshot.as_deref(), &source.statics(), &recent, &texts).unwrap();
    assert!(!cores.loads.is_empty());
    assert!(cores.loads.iter().all(|(now, high)| now <= high));
    assert!(cores.heading.contains("cores"), "{}", cores.heading);
}

#[test]
fn squarified_tiles_fill_their_place_in_proportion_without_overlapping() {
    let within = Rect {
        x: 10.,
        y: 0.,
        w: 400.,
        h: 180.,
    };
    let values = [50., 30., 10., 6., 3., 1.];
    let tiles = squarify(&values, within);
    assert_eq!(tiles.len(), values.len());
    let total: f32 = values.iter().sum();
    for (tile, value) in tiles.iter().zip(values) {
        let share = tile.w * tile.h / (within.w * within.h);
        assert!((share - value / total).abs() < 1e-3, "{tile:?}");
        assert!(tile.x >= within.x - 1e-3 && tile.x + tile.w <= within.x + within.w + 1e-3);
        assert!(tile.y >= -1e-3 && tile.y + tile.h <= within.h + 1e-3);
    }
    for (at, a) in tiles.iter().enumerate() {
        for b in &tiles[at + 1..] {
            let apart = a.x + a.w <= b.x + 1e-3
                || b.x + b.w <= a.x + 1e-3
                || a.y + a.h <= b.y + 1e-3
                || b.y + b.h <= a.y + 1e-3;
            assert!(apart, "{a:?} {b:?}");
        }
    }
}

#[test]
fn the_memory_map_is_as_wide_as_the_memory_in_use_and_ends_with_what_is_free() {
    let texts = Texts::english();
    let (source, _) = after(Story::MemoryPressure, 30);
    let snapshot = source.latest();
    let map = map(snapshot.as_deref(), &texts, 656., 186.).unwrap();
    let names: Vec<&str> = map.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["Apps", "Background", "Windows"]);
    let mut x = 0.;
    for group in &map.groups {
        assert!((group.x - x).abs() < 1e-3);
        x += group.w;
        for tile in &group.tiles {
            assert!(tile.at.x >= group.x - 1e-3);
            assert!(tile.at.x + tile.at.w <= group.x + group.w + 1e-2);
        }
    }
    assert!((map.free.0 - x).abs() < 1e-3 && x <= 656.);
    let mem = snapshot.as_ref().unwrap().mem.get().unwrap();
    let used = (mem.total - mem.available) as f32 / mem.total as f32 * 656.;
    assert!((x - used).abs() < 2., "{x} {used}");
    assert_eq!(map.ticks.first().unwrap().0, 0.);
    let last = map.ticks.last().unwrap().1.clone();
    assert!(last.is_some_and(|words| words.ends_with("GB")));
}
