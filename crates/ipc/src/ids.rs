//! What identifies a process, a request, a plan or an entry on the wire.
//!
//! None of these gives a right. The service decides by the connection and its tokens.

use crate::hex;
use serde::{Deserialize, Serialize};
use std::{fmt, hint::black_box, str::FromStr};

pub use tasklumen_core::model::{Mono, ProcId};

/// A pending request for administrator rights. Random, for one connection, for one use.
#[derive(Clone, Copy, Debug, Eq, Serialize, Deserialize)]
pub struct GrantRequestId(pub [u8; 16]);

/// The time of a comparison does not tell how many bytes were right.
impl PartialEq for GrantRequestId {
    fn eq(&self, other: &Self) -> bool {
        let pairs = self.0.iter().zip(&other.0);
        black_box(pairs.fold(0, |difference, (a, b)| difference | (a ^ b))) == 0
    }
}

/// A plan of one connection. It can be used once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlanId(pub u64);

/// A service or a startup entry of the current list: the first 16 bytes of SHA-256 over a byte for
/// the kind and the name in UTF-16, little endian. Both sides compute it with [`EntryId::of_service`]
/// and [`EntryId::of_startup`]. The byte is 0 for a service, 1 for `Run` of the 64-bit registry, 2
/// for that of the 32-bit one, and 3 for the startup folder of all users, where the name is that of
/// the file with its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntryId(pub [u8; 16]);

#[cfg(windows)]
impl EntryId {
    /// `name` as Windows knows the service, such as `wuauserv`.
    pub fn of_service(name: &str) -> crate::win::error::Result<Self> {
        Self::of(0, name)
    }

    pub fn of_startup(
        source: crate::msg::StartupSource,
        name: &str,
    ) -> crate::win::error::Result<Self> {
        use crate::msg::StartupSource;
        let kind = match source {
            StartupSource::Run64 => 1,
            StartupSource::Run32 => 2,
            StartupSource::CommonFolder => 3,
        };
        Self::of(kind, name)
    }

    fn of(kind: u8, name: &str) -> crate::win::error::Result<Self> {
        let bytes: Vec<u8> = std::iter::once(kind)
            .chain(name.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let hash = crate::win::file::sha256_of(&bytes)?;
        let mut id = [0; 16];
        id.copy_from_slice(&hash[..16]);
        Ok(Self(id))
    }
}

/// A random number in the name of an event or a pipe, so that nobody can guess the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Nonce(pub [u8; 16]);

/// The text is not 32 lowercase hexadecimal digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAnId;

impl fmt::Display for NotAnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not 32 lowercase hexadecimal digits")
    }
}

impl std::error::Error for NotAnId {}

macro_rules! as_text {
    ($($id:ident)+) => {$(
        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&hex::encode(&self.0))
            }
        }

        impl FromStr for $id {
            type Err = NotAnId;

            fn from_str(text: &str) -> Result<Self, NotAnId> {
                hex::decode(text).map(Self).ok_or(NotAnId)
            }
        }
    )+};
}

// These two are passed on a command line.
as_text!(GrantRequestId Nonce);

#[cfg(test)]
mod tests {
    use super::*;

    /// The values come from another implementation of SHA-256, so both sides can be checked.
    #[cfg(windows)]
    #[test]
    fn an_entry_has_the_id_of_its_kind_and_name() {
        use crate::msg::StartupSource;
        let hex = |id: EntryId| crate::hex::encode(&id.0);
        assert_eq!(
            hex(EntryId::of_service("wuauserv").unwrap()),
            "c89d4dc44a714e51b6b5325eafe7adac"
        );
        let link = EntryId::of_startup(StartupSource::CommonFolder, "Contoso.lnk").unwrap();
        assert_eq!(hex(link), "7b83534bc076b520b70a4f26100df99a");
        let other = EntryId::of_startup(StartupSource::Run64, "Contoso.lnk").unwrap();
        assert_ne!(other, link);
    }

    #[test]
    fn a_request_is_equal_only_if_every_byte_is() {
        let id = GrantRequestId([7; 16]);
        assert_eq!(id, GrantRequestId([7; 16]));
        for place in 0..16 {
            let mut other = id;
            other.0[place] ^= 0x80;
            assert_ne!(id, other);
        }
    }

    #[test]
    fn an_id_survives_the_command_line() {
        let nonce = Nonce(std::array::from_fn(|n| n as u8 * 17));
        let text = nonce.to_string();
        assert_eq!(text, "00112233445566778899aabbccddeeff");
        assert_eq!(text.parse(), Ok(nonce));
        assert_eq!(text.to_uppercase().parse::<Nonce>(), Err(NotAnId));
        assert_eq!(text[1..].parse::<GrantRequestId>(), Err(NotAnId));
    }
}
