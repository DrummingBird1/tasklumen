use super::*;

#[test]
fn the_disks_of_this_pc_answer_without_special_rights() {
    let numbers = numbers().unwrap();
    assert!(!numbers.is_empty());
    for number in &numbers {
        let one = counters(*number).unwrap();
        assert!(one.query_time > Ticks(0), "{one:?}");
        if let Some(facts) = facts(*number).unwrap() {
            assert!(facts.capacity.into_value().unwrap() > 1 << 20, "{number}");
        }
    }
    let drivers = drivers();
    assert!(!drivers.is_empty());
    assert!(drivers.keys().all(|number| numbers.contains(number)));
}

#[test]
fn a_name_is_read_only_from_inside_of_the_answer() {
    let mut answer = vec![0_u8; 0x30];
    answer[0x0A] = 1;
    answer[0x10] = 0x28;
    answer[0x18] = 0xFF;
    answer[0x1C] = 7;
    answer[0x28..0x2E].copy_from_slice(b" Stick");
    let facts = descriptor(Block::new(&answer)).unwrap();
    assert_eq!(facts.model.as_deref(), Some("Stick"));
    assert_eq!(facts.serial, None);
    assert_eq!(bus_name(facts.bus), Some("USB"));
    assert!(!facts.is_fixed());
    assert!(descriptor(Block::new(&answer[..0x1C])).is_none());
}

fn facts_of(serial: &str) -> Facts {
    Facts {
        media: Media::Ssd,
        removable: false,
        bus: BusTypeSata,
        model: Some("Disk".into()),
        serial: Some(serial.into()),
        capacity: Sig::Value(1),
    }
}

/// Windows can give the number of a disk that was unplugged to another one.
#[test]
fn another_disk_with_the_same_number_gets_a_new_generation() {
    let mut disks = Disks::default();
    let mut generation = |found: Option<&str>| {
        let found = found.map(|serial| (3, Some(facts_of(serial))));
        disks.update(found.into_iter().collect());
        disks.known.first().map(|disk| disk.id.generation)
    };
    assert_eq!(generation(Some("A")), Some(0));
    assert_eq!(generation(Some("A")), Some(0));
    assert_eq!(generation(Some("B")), Some(1));
    assert_eq!(generation(None), None);
    assert_eq!(generation(Some("B")), Some(2));
    // While it sleeps, it is the same one, and nothing that was known gets lost.
    disks.update(vec![(3, None)]);
    assert_eq!(disks.known[0].id.generation, 2);
    assert_eq!(disks.known[0].raw().media, Media::Ssd);
}

#[test]
fn a_disk_that_nobody_could_ask_counts_as_fixed() {
    let mut disks = Disks::default();
    disks.update(vec![(0, None)]);
    let disk = &disks.known[0];
    assert!(disk.raw().fixed);
    assert_eq!(disk.info().model, Sig::Unavailable(Why::NotSampledYet));
}

#[test]
fn only_a_possible_temperature_counts() {
    let answer = |sensors: &[(u16, i16)]| {
        let mut answer = vec![0_u8; 0x18];
        answer[0x0C] = sensors.len() as u8;
        for (number, celsius) in sensors {
            let mut record = [0; 0x10];
            record[..2].copy_from_slice(&number.to_le_bytes());
            record[2..4].copy_from_slice(&celsius.to_le_bytes());
            answer.extend(record);
        }
        degrees(Block::new(&answer)).unwrap()
    };
    assert_eq!(answer(&[(1, 50), (0, 41)]), Some(DeciC(410)));
    assert_eq!(answer(&[(0, 0)]), None);
    assert_eq!(answer(&[(0, 300)]), None);
    assert_eq!(answer(&[]), None);
    assert!(degrees(Block::new(&[0xFF; 0x20])).is_none());
}

/// The contract of the project: such a question has crashed PCs with other drivers.
#[test]
fn a_driver_that_nobody_knows_is_not_asked() {
    assert!(is_safe("StorNVMe"));
    assert!(!is_safe("iaStorVD"));
    let mut sensor = Sensor {
        safe: is_safe("iaStorVD"),
        errors: 0,
        transfers: None,
    };
    let mut disks = Disks::default();
    disks.update(vec![(0, Some(facts_of("A")))]);
    let nowhere = Path::new(r"Z:\no such folder\mark");
    let info = disks.known[0].info();
    assert_eq!(sensor.read(&info, nowhere, Mono(0)), Err(Why::NotSupported));
    // Without a mark it is not asked either.
    sensor.safe = true;
    assert_eq!(sensor.read(&info, nowhere, Mono(0)), Err(Why::SourceFailed));
}

#[test]
fn a_question_that_never_came_back_is_not_asked_again() {
    let folder = std::env::temp_dir().join(format!("tasklumen-mark-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    assert!(matches!(Mark::look(Some(&folder)), Mark::File(_)));
    fs::write(folder.join(MARK), []).unwrap();
    assert!(matches!(Mark::look(Some(&folder)), Mark::Never));
    assert!(matches!(Mark::look(None), Mark::Never));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_hard_disk_without_work_is_left_alone() {
    let mut sensor = Sensor {
        safe: true,
        errors: 0,
        transfers: None,
    };
    let load = |read_ops| RawDiskCounters {
        read_ops,
        ..RawDiskCounters::default()
    };
    assert!(!sensor.is_idle(load(5), Mono(0)));
    assert!(!sensor.is_idle(load(5), Mono(299_000)));
    assert!(sensor.is_idle(load(5), Mono(300_000)));
    assert!(!sensor.is_idle(load(6), Mono(310_000)));
}
