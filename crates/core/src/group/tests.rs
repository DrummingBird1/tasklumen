//! Which processes are one app, and what may be done with it.

mod pc;

use super::*;
use crate::model::{AppKind, Package, ProcClass, Ratio, Section, Title, Why};
use pc::{Pc, group};

const OWN: ProcId = ProcId {
    pid: 4000,
    start: 1,
};
const SERVICES: &str = r"C:\Windows\System32\services.exe";
const SVCHOST: &str = r"C:\Windows\System32\svchost.exe";
const EXPLORER: &str = r"C:\Windows\explorer.exe";
const FOX: &str = r"C:\Program Files\Fox Browser\fox.exe";

#[test]
fn a_program_and_its_parts_are_one_app() {
    let mut pc = Pc::new();
    pc.start(8, None, EXPLORER);
    pc.start(12, Some(8), FOX);
    pc.start(16, Some(12), r"c:\program files\FOX BROWSER\fox.exe");
    pc.start(
        20,
        Some(16),
        r"C:\Program Files\Fox Browser\tools\crash reporter.exe",
    );
    // It was only started from there.
    pc.start(24, Some(12), r"C:\Program Files\Reader\reader.exe");
    assert_eq!(pc.groups(), [vec![8], vec![12, 16, 20], vec![24]]);
}

#[test]
fn a_folder_for_all_programs_makes_no_app() {
    let mut pc = Pc::new();
    for (pid, parent, child) in [
        (10, r"C:\tool.exe", r"C:\other\program.exe"),
        (
            20,
            r"C:\Program Files\tool.exe",
            r"C:\Program Files\Reader\reader.exe",
        ),
        (
            30,
            r"C:\Users\x\Desktop\tool.exe",
            r"C:\Users\x\Desktop\other.exe",
        ),
        (
            40,
            r"C:\Windows\System32\mmc.exe",
            r"C:\Windows\System32\notepad.exe",
        ),
        (
            50,
            r"C:\Windows\regedit.exe",
            r"C:\Windows\System32\notepad.exe",
        ),
    ] {
        pc.start(pid, None, parent);
        pc.start(pid + 1, Some(pid), child);
        // The same program again is another matter.
        pc.start(pid + 2, Some(pid), parent);
    }
    let groups = pc.groups();
    let expected = [10, 20, 30, 40, 50].map(|pid| [vec![pid, pid + 2], vec![pid + 1]]);
    assert_eq!(groups, expected.concat());
}

#[test]
fn a_shell_is_not_one_app_with_what_it_starts() {
    let mut pc = Pc::new();
    pc.start(8, None, r"C:\Tools\cmd.exe");
    pc.start(12, Some(8), r"C:\Tools\bin\build.exe");
    pc.start(16, Some(8), r"C:\Tools\cmd.exe");
    assert_eq!(pc.groups(), [[8], [12], [16]]);
}

#[test]
fn a_game_is_not_a_part_of_its_store() {
    let mut pc = Pc::new();
    pc.start(8, None, r"C:\Program Files\Steam\steam.exe");
    pc.start(12, Some(8), r"C:\Program Files\Steam\bin\helper.exe");
    pc.start(
        16,
        Some(8),
        r"C:\Program Files\Steam\steamapps\common\Race\race.exe",
    );
    pc.start(
        20,
        Some(16),
        r"C:\Program Files\Steam\steamapps\common\Race\bin\sound.exe",
    );
    assert_eq!(pc.groups(), [[8, 12], [16, 20]]);
}

#[test]
fn a_browser_inside_of_an_app_belongs_to_it() {
    let browser = r"C:\Program Files\Microsoft\EdgeWebView\msedgewebview2.exe";
    let mut pc = Pc::new();
    pc.start(8, None, r"C:\Program Files\Chat\chat.exe");
    pc.start(12, Some(8), browser);
    pc.start(16, Some(12), browser);
    pc.start(20, None, browser);
    assert_eq!(pc.groups(), [vec![8, 12, 16], vec![20]]);
}

#[test]
fn a_package_holds_together_without_a_common_parent() {
    let mut pc = Pc::new();
    for pid in [8, 12] {
        pc.start(pid, None, r"C:\Program Files\WindowsApps\Notes\notes.exe");
        pc.identify(pid, |identity| {
            identity.package = Sig::Value(Some(Package {
                family: "Notes_abc".into(),
                display_name: Some(" Notes ".into()),
            }));
        });
    }
    let table = pc.look();
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].key.as_str(), "pfn:Notes_abc");
    assert_eq!(table[0].kind, AppKind::Packaged);
    assert_eq!(table[0].title, Title::Name("Notes".into()));
    // The group is gone with both of them, and the next one is new.
    let before = table[0].id;
    pc.end(8);
    assert_eq!(pc.look()[0].id, before);
    pc.end(12);
    assert!(pc.look().is_empty());
    pc.start(16, None, r"C:\Program Files\WindowsApps\Notes\notes.exe");
    assert_ne!(pc.look()[0].id, before);
}

#[test]
fn a_service_host_is_named_after_its_services() {
    let mut pc = Pc::new();
    pc.start(4, None, SERVICES);
    for pid in [8, 12, 16, 20] {
        pc.start(pid, Some(4), SVCHOST);
    }
    pc.serve(&[
        ("wuauserv", 8, Some("netsvcs")),
        ("Dhcp", 12, Some("network")),
        ("Dnscache", 12, Some("network")),
        ("OneSync_3f2a1", 16, Some("UnistackSvcGroup")),
        ("Audio", 20, Some("one")),
        ("Video", 20, None),
        ("Light", 20, Some("two")),
    ]);
    let table = pc.look();
    let shown = |pid| {
        let group = group(&table, pid);
        assert_eq!(
            (group.kind, group.section),
            (AppKind::Service, Section::Windows)
        );
        (group.key.as_str(), group.title.clone())
    };
    let host = |name: &str| Title::ServiceHost(name.into());
    assert_eq!(shown(8), ("svc:wuauserv", host("The wuauserv")));
    assert_eq!(shown(12), ("svc:network", Title::SharedHost(2)));
    assert_eq!(shown(16), ("svc:OneSync", host("The OneSync")));
    assert_eq!(shown(20), ("exe:?/svchost.exe", Title::SharedHost(3)));
}

#[test]
fn a_new_service_host_waits_until_its_services_are_read() {
    let mut pc = Pc::new();
    pc.start(4, None, SERVICES);
    pc.look();
    pc.start(8, Some(4), SVCHOST);
    pc.start(12, Some(4), r"C:\Program Files\Sync\sync.exe");
    // An ordinary program does not wait.
    pc.start(16, None, FOX);
    let table = pc.look();
    let waits = [8, 12, 16].map(|pid| group(&table, pid).provisional);
    assert_eq!(waits, [true, true, false]);
    assert_eq!(group(&table, 8).key.as_str(), "exe:?/svchost.exe");
    let before = group(&table, 12).id;
    pc.serve(&[("SyncService", 12, None)]);
    let table = pc.look();
    // This one hosts nothing, whatever its name says.
    assert!(!group(&table, 8).provisional);
    let sync = group(&table, 12);
    assert_eq!((sync.id, sync.key.as_str()), (before, "svc:SyncService"));
    // It does not lie in the folder of Windows.
    assert_eq!(sync.section, Section::Background);
}

#[test]
fn virtual_machines_are_one_group() {
    let mut pc = Pc::new();
    for (pid, name) in [(8, "vmmem"), (12, "vmmemWSL")] {
        pc.start_unknown(pid, None, name);
        pc.identify(pid, |_| {});
    }
    pc.start(16, None, r"C:\Windows\System32\vmwp.exe");
    pc.start(20, None, r"C:\Program Files\Trick\vmwp.exe");
    let table = pc.look();
    assert_eq!(group(&table, 16).members.len(), 3);
    assert_eq!(table[0].title, Title::VirtualMachines);
    assert_eq!(group(&table, 20).members.len(), 1);
    // The name of the first one does not decide what the history calls it.
    pc.end(8);
    assert_eq!(pc.look()[0].key, table[0].key);
}

#[test]
fn a_name_for_the_taskbar_joins_programs_but_not_the_pages_of_a_browser() {
    let mut pc = Pc::new();
    pc.start(8, None, r"C:\Program Files\Office\write.exe");
    pc.start(12, None, r"C:\Program Files\Office\count.exe");
    pc.start(16, None, FOX);
    pc.start(20, Some(16), FOX);
    pc.show(&[
        (8, Some("Office")),
        (12, Some("Office")),
        (16, Some("Fox.Mail")),
        (16, Some("Fox.Maps")),
    ]);
    assert_eq!(pc.groups(), [vec![8, 12], vec![16, 20]]);
}

#[test]
fn the_first_guess_becomes_final_without_a_new_number() {
    let mut pc = Pc::new();
    pc.services = Sig::Unavailable(Why::NotSampledYet);
    pc.windows = Sig::Unavailable(Why::NotSampledYet);
    pc.start_unknown(8, None, "fox.exe");
    pc.start_unknown(12, Some(8), "Fox.exe");
    pc.start_unknown(16, Some(8), "report.exe");
    let guess = pc.look();
    assert_eq!((guess.len(), guess[0].members.len()), (2, 2));
    assert!(guess.iter().all(|group| group.provisional));
    assert_eq!(guess[0].key.as_str(), "exe:?/fox.exe");
    assert_eq!(guess[0].closable, Sig::Unavailable(Why::NotSampledYet));
    // A child can be known before its parent. Then it waits for it.
    pc.windows = Sig::Value((Mono(1), Vec::new()));
    pc.identify(12, |identity| identity.path = Some(FOX.into()));
    assert!(pc.look().iter().all(|group| group.provisional));
    pc.identify(8, |identity| {
        identity.path = Some(FOX.into());
        identity.company = Some("Fox Makers".into());
        identity.description = Some("Fox".into());
    });
    pc.identify(16, |identity| {
        identity.path = Some(r"C:\Program Files\Fox Browser\report.exe".into());
    });
    let last = pc.look();
    assert_eq!(last.len(), 1);
    assert_eq!((last[0].id, last[0].provisional), (guess[0].id, false));
    assert_eq!(last[0].key.as_str(), "exe:Fox Makers/fox.exe");
    assert_eq!(last[0].title, Title::Name("Fox".into()));
    assert_eq!(last[0].publisher.as_deref(), Some("Fox Makers"));
}

#[test]
fn a_wrong_guess_is_corrected() {
    let mut pc = Pc::new();
    pc.start(8, None, r"C:\Games\setup.exe");
    pc.look();
    pc.start_unknown(12, Some(8), "setup.exe");
    assert_eq!(pc.look().len(), 1);
    pc.identify(12, |identity| {
        identity.path = Some(r"C:\Other\setup.exe".into())
    });
    assert_eq!(pc.groups(), [[8], [12]]);
}

#[test]
fn a_source_that_failed_is_not_waited_for() {
    let mut pc = Pc::new();
    pc.services = Sig::Unavailable(Why::AccessDenied);
    pc.windows = Sig::Unavailable(Why::SourceFailed);
    pc.start(8, None, FOX);
    pc.start(12, None, SVCHOST);
    let table = pc.look();
    assert_eq!([table[0].provisional, table[1].provisional], [false, true]);
    assert_eq!(table[0].section, Section::Background);
    assert_eq!(table[0].closable, Sig::Unavailable(Why::SourceFailed));
}

#[test]
fn an_app_outlives_the_process_that_started_it() {
    let mut pc = Pc::new();
    for (pid, parent) in [(8, None), (12, Some(8)), (16, Some(8))] {
        pc.start(pid, parent, FOX);
    }
    let before = pc.look()[0].id;
    pc.end(8);
    for pid in [12, 16] {
        pc.row(pid).parent = None;
    }
    pc.start(20, Some(16), FOX);
    let table = pc.look();
    assert_eq!(
        (table.len(), table[0].id, table[0].lead.pid),
        (1, before, 12)
    );
    assert_eq!(table[0].members.len(), 3);
}

#[test]
fn a_window_makes_an_app_and_its_end_is_believed_the_second_time() {
    let mut pc = Pc::new();
    pc.start(8, None, FOX);
    pc.start(12, Some(8), FOX);
    let section = |pc: &mut Pc| pc.look()[0].section;
    assert_eq!(section(&mut pc), Section::Background);
    pc.show(&[(12, None)]);
    assert_eq!(section(&mut pc), Section::App);
    pc.show(&[]);
    // The same reading is looked at again and again.
    for _ in 0..3 {
        assert_eq!(section(&mut pc), Section::App);
    }
    pc.show(&[]);
    assert_eq!(section(&mut pc), Section::Background);
    // Nobody can read the windows any more. That closes none of them.
    pc.show(&[(8, None)]);
    pc.look();
    pc.windows = Sig::Unavailable(Why::SourceFailed);
    for _ in 0..3 {
        assert_eq!(section(&mut pc), Section::App);
    }
}

#[test]
fn a_dialog_or_a_palette_makes_no_app() {
    let mut pc = Pc::new();
    pc.start(8, None, FOX);
    let changes: [fn(&mut RawTopWindow); 3] = [
        |window| window.flags.tool = true,
        |window| window.flags.owned = true,
        |window| window.title = " ".into(),
    ];
    for change in changes {
        pc.show(&[(8, None)]);
        if let Sig::Value((_, windows)) = &mut pc.windows {
            change(&mut windows[0].1);
        }
        let table = pc.look();
        assert_eq!(
            (table[0].section, table[0].windows.len()),
            (Section::Background, 0)
        );
        assert_eq!(table[0].closable, Sig::Value(false));
    }
}

#[test]
fn parts_of_windows_stay_together_in_the_list() {
    let mut pc = Pc::new();
    pc.start_unknown(4, None, "System");
    pc.row(4).class = ProcClass::System;
    pc.start(8, None, r"C:\Windows\System32\lsass.exe");
    pc.identify(8, |identity| identity.core = true);
    pc.start(12, None, FOX);
    pc.identify(12, |identity| identity.critical = Sig::Value(true));
    pc.start(16, None, r"C:\Program Files\Reader\reader.exe");
    pc.identify(16, |identity| {
        identity.critical = Sig::Unavailable(Why::AccessDenied)
    });
    let table = pc.look();
    let shown = [4, 8, 12, 16].map(|pid| {
        let group = group(&table, pid);
        assert!(!group.provisional);
        (group.section, group.kind)
    });
    let windows = (Section::Windows, AppKind::Windows);
    let background = (Section::Background, AppKind::App);
    assert_eq!(shown, [windows, windows, windows, background]);
}

#[test]
fn an_app_may_be_closed_only_if_nothing_speaks_against_it() {
    let closable = |change: fn(&mut Pc)| {
        let mut pc = Pc::new();
        pc.start(8, None, FOX);
        pc.start(12, Some(8), FOX);
        pc.show(&[(8, None)]);
        change(&mut pc);
        pc.look()[0].closable
    };
    let no = Sig::Value(false);
    assert_eq!(closable(|_| {}), Sig::Value(true));
    let against: [fn(&mut Pc); 9] = [
        |pc| pc.show(&[]),
        |pc| pc.row(12).session = 2,
        |pc| pc.row(12).name = "Explorer.EXE".into(),
        |pc| pc.identify(12, |identity| identity.core = true),
        |pc| pc.identify(12, |identity| identity.same_user = Sig::Value(false)),
        |pc| pc.identify(12, |identity| identity.elevated = Sig::Value(true)),
        |pc| pc.identify(12, |identity| identity.critical = Sig::Value(true)),
        |pc| pc.security.folders = vec![r"c:\program files\fox browser".into()],
        // One certain "no" is enough, whatever else is unknown.
        |pc| {
            pc.identify(8, |identity| {
                identity.elevated = Sig::Unavailable(Why::AccessDenied)
            });
            pc.identify(12, |identity| identity.elevated = Sig::Value(true));
        },
    ];
    for (place, change) in against.into_iter().enumerate() {
        assert_eq!(closable(change), no, "{place}");
    }
    let unknown: [fn(&mut Pc); 4] = [
        |pc| pc.identify(12, |it| it.same_user = Sig::Unavailable(Why::AccessDenied)),
        |pc| pc.identify(12, |it| it.elevated = Sig::Unavailable(Why::AccessDenied)),
        |pc| pc.identify(12, |it| it.critical = Sig::Unavailable(Why::AccessDenied)),
        // Without its path, nobody can say that it is no security program.
        |pc| pc.identify(12, |it| it.path = None),
    ];
    for (place, change) in unknown.into_iter().enumerate() {
        assert_eq!(
            closable(change),
            Sig::Unavailable(Why::AccessDenied),
            "{place}"
        );
    }
}

#[test]
fn tasklumen_never_offers_to_close_itself() {
    let mut pc = Pc::new();
    pc.start(OWN.pid, None, r"C:\Program Files\Tasklumen\tasklumen.exe");
    pc.row(OWN.pid).id = OWN;
    let identity = pc.identities.drain().next().unwrap().1;
    pc.identities.insert(OWN, identity);
    pc.show(&[(OWN.pid, None)]);
    let table = pc.look();
    assert_eq!(
        (table[0].section, table[0].closable),
        (Section::App, Sig::Value(false))
    );
}

#[test]
fn a_sum_says_when_a_part_of_it_is_missing_and_never_goes_over_the_whole() {
    let mut pc = Pc::new();
    for pid in [8, 12, 16] {
        pc.start(pid, (pid > 8).then_some(8), FOX);
        let row = pc.row(pid);
        row.cpu = Sig::Value(Ratio::try_from(0.334).unwrap());
        row.commit = u64::MAX / 2;
        row.threads = 7;
    }
    let table = pc.look();
    let sum = &table[0].sum;
    assert_eq!(
        (sum.cpu.value, sum.cpu.partial),
        (Sig::Value(Ratio::FULL), false)
    );
    assert_eq!((sum.commit, sum.threads), (u64::MAX, 21));
    assert_eq!(sum.io.value, Sig::Unavailable(Why::NotSampledYet));
    pc.row(12).cpu = Sig::Unavailable(Why::NotSampledYet);
    let sum = &pc.look()[0].sum;
    assert!(sum.cpu.partial);
    assert!((sum.cpu.value.into_value().unwrap().get() - 0.668).abs() < 1e-6);
}
