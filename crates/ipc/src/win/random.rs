//! Numbers that nobody can guess.

use super::error::{Context, Result};
use crate::ids::Nonce;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

pub fn bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    // SAFETY: the call writes only into the buffer. No algorithm is named, as this flag wants it.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .context("get a random number")?;
    Ok(bytes)
}

pub fn nonce() -> Result<Nonce> {
    bytes().map(Nonce)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_one_is_new() {
        let all: std::collections::HashSet<_> = (0..1000).map(|_| nonce().unwrap().0).collect();
        assert_eq!(all.len(), 1000);
    }
}
