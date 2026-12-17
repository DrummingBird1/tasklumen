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
/// the kind and the name in UTF-16, little endian. Both sides compute it with the same function of
/// the crate `tasklumen-probe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntryId(pub [u8; 16]);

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
