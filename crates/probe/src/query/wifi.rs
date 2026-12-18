//! The wireless network of an adapter.

use super::failed;
use crate::late::query::wifi;
use tasklumen_core::model::{Found, NicId, Ratio, Refused, WiFi};
use windows::Win32::Foundation::ERROR_INVALID_DATA;

/// [`Found::WiFi`]. Windows can ask the user for consent, so this is called only after a click.
pub(super) fn read(nic: NicId) -> Result<Found, Refused> {
    let (name, quality) = wifi(nic.0).map_err(failed)?.ok_or(Refused::NotFound)?;
    let signal = Ratio::of(quality.into(), 100.).into_value();
    Ok(Found::WiFi(WiFi {
        name: name.into(),
        signal: signal.ok_or(Refused::Failed(ERROR_INVALID_DATA.0))?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapter_that_is_not_there_has_no_network() {
        assert!(read(NicId(0)).is_err());
    }
}
