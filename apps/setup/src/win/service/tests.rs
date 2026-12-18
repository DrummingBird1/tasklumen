use super::*;
use tasklumen_ipc::win::testing::only_on_a_disposable_machine;
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::Storage::FileSystem::READ_CONTROL;

#[test]
fn the_settings_of_a_service_are_read_as_they_are() {
    // Services that every Windows has, and that every user may look at.
    for (name, needs) in [("EventLog", None), ("Schedule", Some("RPCSS"))] {
        let service = open_named(name, SERVICE_QUERY_CONFIG).unwrap().unwrap();
        let found = Settings::read(&service);
        // Reading the access list needs one more right.
        assert!(found.unwrap_err().is(ERROR_ACCESS_DENIED));

        let service = open_named(name, SERVICE_QUERY_CONFIG | READ_CONTROL.0);
        let found = Settings::read(&service.unwrap().unwrap()).unwrap();
        let line = found.line.to_string_lossy().to_lowercase();
        assert!(line.contains(r"\system32\svchost.exe -k "), "{found:?}");
        let has = |text: &str| found.needs.iter().any(|one| one.eq_ignore_ascii_case(text));
        assert!(needs.is_none_or(has), "{found:?}");
        assert!(
            found
                .privileges
                .iter()
                .any(|one| one == "SeChangeNotifyPrivilege")
        );
        assert!(
            !found.actions.is_empty() && found.access.starts_with("D:"),
            "{found:?}"
        );
    }
}

#[test]
fn a_list_has_an_end() {
    for wanted in [&[][..], &["a"], &["one", "two"]] {
        let mut list = List::new(wanted).unwrap();
        assert!(list.0.ends_with(&[0, 0]));
        // SAFETY: the list still lives.
        assert_eq!(unsafe { texts(list.pwstr()) }, wanted);
    }
    // SAFETY: null is allowed.
    assert!(unsafe { texts(PWSTR::null()) }.is_empty());
}

#[test]
fn without_our_service_there_is_nothing_to_do() {
    let install = Install::of_this_pc().unwrap();
    if open(SERVICE_QUERY_STATUS).unwrap().is_none() {
        assert_eq!(program(), Ok(None));
        assert_eq!(stop(&install), Ok(()));
    }
}

#[test]
#[ignore = "changes the PC"]
fn windows_keeps_every_setting() {
    only_on_a_disposable_machine();
    let install = Install::of_this_pc().unwrap();
    let program_of = |version: &str| {
        let version = AppVersion::new(version).unwrap();
        install.version_folder(&version).join(file::SERVICE)
    };
    let (old, new) = (program_of("0.0.1"), program_of("0.0.2"));
    set_up(&old).unwrap();
    assert_eq!(program(), Ok(Some(old)));
    // What somebody has changed by hand does not stay.
    let service = open(SERVICE_ALL_ACCESS).unwrap().unwrap();
    write_actions(&service, 1, &[]).unwrap();
    set_up(&new).unwrap();
    let found = Settings::read(&service).unwrap();
    assert_eq!(found, Settings::of(&new).unwrap());
    assert_eq!(stop(&install), Ok(()));

    // The service goes although this is still open, and comes back when it is not.
    delete().unwrap();
    assert!(
        set_up(&new)
            .unwrap_err()
            .is(ERROR_SERVICE_MARKED_FOR_DELETE)
    );
    drop(service);
    set_up(&new).unwrap();
    delete().unwrap();
    assert_eq!(program(), Ok(None));
    delete().unwrap();
}
