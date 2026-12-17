//! Security identifiers: users, groups and levels of integrity.

use std::fmt;
use windows::Win32::Security::{GetLengthSid, IsValidSid, PSID};

/// The longest one: 8 bytes, then 15 numbers.
const WORDS: usize = 17;

/// A copy of a security identifier. What is not used is 0, so two equal ones are equal bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sid([u32; WORDS]);

impl Sid {
    /// The account of the service.
    pub const SYSTEM: Self = Self::nt(&[18]);
    pub const ADMINISTRATORS: Self = Self::nt(&[32, 544]);
    /// The account that owns the files of Windows.
    pub const TRUSTED_INSTALLER: Self = Self::nt(&[
        80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464,
    ]);
    /// Somebody who did not say who he is.
    pub const ANONYMOUS: Self = Self::nt(&[7]);

    /// `S-1-5-…`, the accounts of Windows.
    #[cfg_attr(
        not(test),
        expect(
            clippy::arithmetic_side_effects,
            clippy::indexing_slicing,
            reason = "only the compiler runs it, and for it a mistake is an error"
        )
    )]
    const fn nt(numbers: &[u32]) -> Self {
        let mut words = [0; WORDS];
        // The version, the count and the authority 5, whose bytes are in big-endian order.
        words[0] = 1 | (numbers.len() as u32) << 8;
        words[1] = 5_u32.swap_bytes();
        let mut index = 0;
        while index < numbers.len() {
            words[index + 2] = numbers[index];
            index += 1;
        }
        Self(words)
    }

    /// Copies a security identifier of Windows. `None`: it is not valid.
    ///
    /// # Safety
    ///
    /// The pointer must be null or lead to a security identifier, as Windows returns it.
    pub unsafe fn copy(sid: PSID) -> Option<Self> {
        // SAFETY: the function accepts null and checks the rest, which the caller promises to be
        // readable.
        if sid.0.is_null() || !unsafe { IsValidSid(sid) }.as_bool() {
            return None;
        }
        // SAFETY: the identifier is valid.
        let length = usize::try_from(unsafe { GetLengthSid(sid) }).ok()?;
        let mut words = [0; WORDS];
        if length > size_of_val(&words) {
            return None;
        }
        // SAFETY: `length` bytes can be read, they fit, and the two places do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(sid.0.cast::<u8>(), words.as_mut_ptr().cast(), length);
        }
        Some(Self(words))
    }

    /// For a call to Windows. Valid while `self` is.
    pub fn psid(&self) -> PSID {
        PSID(self.0.as_ptr().cast_mut().cast())
    }

    fn numbers(&self) -> &[u32] {
        let [first, _, numbers @ ..] = &self.0;
        let count = usize::from(first.to_le_bytes()[1]);
        numbers.get(..count).unwrap_or(numbers)
    }

    /// The last number. For a level of integrity it is the level.
    pub fn last_number(&self) -> Option<u32> {
        self.numbers().last().copied()
    }
}

impl fmt::Display for Sid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [first, second, ..] = self.0;
        let [version, _, a0, a1] = first.to_le_bytes();
        let [a2, a3, a4, a5] = second.to_le_bytes();
        let authority = u64::from_be_bytes([0, 0, a0, a1, a2, a3, a4, a5]);
        if authority > u64::from(u32::MAX) {
            write!(f, "S-{version}-{authority:#x}")?;
        } else {
            write!(f, "S-{version}-{authority}")?;
        }
        self.numbers()
            .iter()
            .try_for_each(|number| write!(f, "-{number}"))
    }
}

impl fmt::Debug for Sid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// `S-1-5-…`, for tests.
#[cfg(test)]
pub(crate) fn nt(numbers: &[u32]) -> Sid {
    Sid::nt(numbers)
}

/// A level of integrity, for tests.
#[cfg(test)]
pub(crate) fn integrity(level: u32) -> Sid {
    let mut words = Sid::nt(&[level]).0;
    words[1] = 16_u32.swap_bytes();
    Sid(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::handle::LocalMem;
    use crate::win::wide::{Wide, from_pwstr};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
    use windows::core::PWSTR;

    /// What Windows makes of a text.
    fn parse(text: &str) -> Sid {
        let mut sid = PSID::default();
        let wide = Wide::new(text).unwrap();
        // SAFETY: the text ends with a 0, and `sid` outlives the call.
        unsafe { ConvertStringSidToSidW(wide.pcwstr(), &raw mut sid) }.unwrap();
        // SAFETY: the memory is freed with `LocalFree`, and nobody else has it.
        let memory = unsafe { LocalMem::own(sid.0) };
        // SAFETY: Windows has just written it, and `memory` still lives.
        unsafe { Sid::copy(PSID(memory.as_ptr())) }.unwrap()
    }

    fn text(sid: &Sid) -> String {
        let mut text = PWSTR::null();
        // SAFETY: `sid` is valid, and `text` outlives the call.
        unsafe { ConvertSidToStringSidW(sid.psid(), &raw mut text) }.unwrap();
        // SAFETY: the memory is freed with `LocalFree`, and nobody else has it.
        let _memory = unsafe { LocalMem::own(text.0.cast()) };
        // SAFETY: Windows has written a text with a 0 at the end, and `_memory` still lives.
        unsafe { from_pwstr(text) }.into_string().unwrap()
    }

    #[test]
    fn windows_and_we_mean_the_same_accounts() {
        for (ours, name) in [
            (Sid::SYSTEM, "SY"),
            (Sid::ADMINISTRATORS, "BA"),
            (Sid::ANONYMOUS, "AN"),
            (
                Sid::TRUSTED_INSTALLER,
                "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
            ),
        ] {
            assert_eq!(ours, parse(name));
            assert_eq!(ours.to_string(), text(&ours));
        }
        assert_ne!(Sid::SYSTEM, parse("S-1-5-19"));
        assert_ne!(Sid::SYSTEM, parse("S-1-5-18-0"));
    }

    #[test]
    fn every_length_comes_back() {
        for name in [
            "S-1-0-0",
            "S-1-16-8192",
            "S-1-5-21-1-2-3-4294967295",
            "S-1-15-2-1-2-3-4-5-6-7",
            "S-1-5-1-2-3-4-5-6-7-8-9-10-11-12-13-14-15",
        ] {
            assert_eq!(parse(name).to_string(), name);
        }
        assert_eq!(parse("S-1-16-8192").last_number(), Some(8192));
    }

    #[test]
    fn what_is_no_identifier_is_not_copied() {
        // SAFETY: null is allowed.
        assert_eq!(unsafe { Sid::copy(PSID::default()) }, None);
        let wrong_version = Sid([2; WORDS]);
        // SAFETY: the memory is readable, and long enough for every count.
        assert_eq!(unsafe { Sid::copy(wrong_version.psid()) }, None);
    }
}
