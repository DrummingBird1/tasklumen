//! Parts of Windows that answer through COM. The thread needs an [`super::Apartment`].

use super::{OrWhy, text};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::REGDB_E_CLASSNOTREG,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            SecurityCenter::{IWSCProductList, WSC_SECURITY_PROVIDER, WSCProductList},
            UpdateAgent::{ISystemInformation, SystemInformation},
        },
    },
    core::{GUID, Interface},
};

/// Whether an update waits for a restart.
pub(crate) fn restart_pending() -> Result<bool, Why> {
    let system: ISystemInformation = make(&SystemInformation)?;
    // SAFETY: COM is ready on this thread, because there is an object.
    let pending = unsafe { system.RebootRequired() }.or_why()?;
    Ok(pending.as_bool())
}

/// Where the programs are that registered themselves as protection of this kind. Some give a link
/// instead of a path.
pub(crate) fn security_programs(kind: WSC_SECURITY_PROVIDER) -> Result<Vec<String>, Why> {
    let list: IWSCProductList = make(&WSCProductList)?;
    // SAFETY: COM is ready on this thread, because there is an object. This comes before everything
    // else that is asked of it.
    let count = unsafe {
        list.Initialize(kind).or_why()?;
        list.Count().or_why()?
    };
    let path = |place| {
        // SAFETY: as above.
        unsafe { list.get_Item(place).or_why()?.RemediationPath().or_why() }.map(|path| text(&path))
    };
    // Nobody has more than a few. One that cannot be read makes the list wrong.
    (0..u32::try_from(count).unwrap_or_default().min(64))
        .map(path)
        .collect()
}

fn make<T: Interface>(class: &GUID) -> Result<T, Why> {
    // SAFETY: without COM on this thread, it gives an error.
    match unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) } {
        Err(error) if error.code() == REGDB_E_CLASSNOTREG => Err(Why::NotSupported),
        made => made.or_why(),
    }
}
