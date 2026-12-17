//! How a service is set up.

use super::failed;
use crate::win::services::Services;
use std::sync::Arc;
use tasklumen_core::model::{Found, Refused, ServiceDetails, Sig, Why};

/// [`Found::Service`]. `name` is the one that Windows uses.
pub(super) fn read(name: &str) -> Result<Found, Refused> {
    let services = Services::open().map_err(failed)?;
    let config = services.config(name).map_err(|why| match failed(why) {
        // Windows does not take every text as a name.
        Refused::NotAPath => Refused::NotFound,
        refused => refused,
    })?;
    let words = |text: String| match text.is_empty() {
        true => Sig::Unavailable(Why::NotSupported),
        false => Sig::Value(Arc::from(text)),
    };
    let names = |names: Vec<String>| names.into_iter().map(Arc::from).collect();
    Ok(Found::Service(Box::new(ServiceDetails {
        name: name.into(),
        display_name: config.display_name.into(),
        description: Sig::from(config.description).and_then(words),
        start: config.start.into(),
        command_line: words(config.command),
        account: words(config.account),
        needs: Sig::Value(names(config.needs)),
        needed_by: services.needed_by(name).map(names).into(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_of_windows_is_known() {
        let Ok(Found::Service(rpc)) = read("RpcSs") else {
            panic!("no service");
        };
        assert!(!rpc.display_name.is_empty() && rpc.command_line.value().is_some());
        assert!(rpc.account.value().is_some() && rpc.description.value().is_some());
        let has = |names: &Sig<Vec<Arc<str>>>, name: &str| {
            let mut names = names.value().unwrap().iter();
            names.any(|one| one.eq_ignore_ascii_case(name))
        };
        assert!(has(&rpc.needs, "DcomLaunch"), "{rpc:?}");
        // Windows does not say it about services that it protects, such as that one.
        let Ok(Found::Service(log)) = read("EventLog") else {
            panic!("no service");
        };
        assert!(!log.needed_by.value().unwrap().is_empty(), "{log:?}");
        for name in ["TasklumenMissing", "a/b", ""] {
            assert_eq!(read(name), Err(Refused::NotFound), "{name}");
        }
    }
}
