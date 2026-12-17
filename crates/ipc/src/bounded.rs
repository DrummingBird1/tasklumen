//! Texts and lists with an upper limit that is part of their type.
//!
//! The other side of a pipe can claim any length. So a limit is checked first, and memory is
//! reserved after that.

use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{borrow::Borrow, fmt, marker::PhantomData, ops::Deref};

/// Longer than the type allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("longer than allowed")
    }
}

impl std::error::Error for TooLong {}

/// A text of at most `N` bytes in UTF-8.
#[derive(Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BStr<const N: usize>(String);

impl<const N: usize> BStr<N> {
    pub fn new(text: &str) -> Result<Self, TooLong> {
        if text.len() > N {
            return Err(TooLong);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<const N: usize> Deref for BStr<N> {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl<const N: usize> Borrow<str> for BStr<N> {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl<const N: usize> TryFrom<&str> for BStr<N> {
    type Error = TooLong;

    fn try_from(text: &str) -> Result<Self, TooLong> {
        Self::new(text)
    }
}

impl<const N: usize> fmt::Debug for BStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<const N: usize> fmt::Display for BStr<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<const N: usize> Serialize for BStr<N> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.0)
    }
}

impl<'de, const N: usize> Deserialize<'de> for BStr<N> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Checked<const N: usize>;

        impl<const N: usize> Visitor<'_> for Checked<N> {
            type Value = BStr<N>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a text of at most {N} bytes")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<BStr<N>, E> {
                BStr::new(text).map_err(E::custom)
            }
        }

        // Asks for a borrowed text: it still lies in the received bytes, so nothing is copied
        // before its length has been checked.
        from.deserialize_str(Checked)
    }
}

/// A list of at most `N` elements.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct BVec<T, const N: usize>(Vec<T>);

impl<T, const N: usize> BVec<T, N> {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Gives the value back if the list is full.
    pub fn push(&mut self, value: T) -> Result<(), T> {
        if self.0.len() >= N {
            return Err(value);
        }
        self.0.push(value);
        Ok(())
    }

    /// Takes as much as fits, for lists that may end early. The rest is dropped.
    pub fn first_of(values: impl IntoIterator<Item = T>) -> Self {
        Self(values.into_iter().take(N).collect())
    }

    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T, const N: usize> Default for BVec<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> Deref for BVec<T, N> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T, const N: usize> TryFrom<Vec<T>> for BVec<T, N> {
    type Error = TooLong;

    fn try_from(values: Vec<T>) -> Result<Self, TooLong> {
        if values.len() > N {
            return Err(TooLong);
        }
        Ok(Self(values))
    }
}

impl<T, const N: usize> IntoIterator for BVec<T, N> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T, const N: usize> IntoIterator for &'a BVec<T, N> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<T: fmt::Debug, const N: usize> fmt::Debug for BVec<T, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<T: Serialize, const N: usize> Serialize for BVec<T, N> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(&self.0)
    }
}

/// What the claim "this list is long" can make the receiver reserve. The list grows beyond it with
/// the elements that really arrive.
const FOR_A_CLAIM: usize = 16 * 1024;

impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for BVec<T, N> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Checked<T, const N: usize>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for Checked<T, N> {
            type Value = BVec<T, N>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a list of at most {N} elements")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let claimed = seq.size_hint().unwrap_or(0);
                if claimed > N {
                    return Err(A::Error::custom(TooLong));
                }
                let cheap = FOR_A_CLAIM.checked_div(size_of::<T>()).unwrap_or(0);
                let mut list = BVec(Vec::with_capacity(claimed.min(cheap)));
                // A decoder that gives no length in advance is stopped here.
                while let Some(value) = seq.next_element()? {
                    if list.push(value).is_err() {
                        return Err(A::Error::custom(TooLong));
                    }
                }
                Ok(list)
            }
        }

        from.deserialize_seq(Checked(PhantomData))
    }
}

/// A text for the screen only. It never identifies anything, so it may be cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Text<const N: usize> {
    pub s: BStr<N>,
    /// The end is missing.
    pub truncated: bool,
}

impl<const N: usize> Text<N> {
    pub fn new(text: &str) -> Self {
        let end = text.floor_char_boundary(N);
        Self {
            s: BStr(text.get(..end).unwrap_or_default().to_owned()),
            truncated: end < text.len(),
        }
    }

    /// From a text of Windows. Half of a pair, which Windows allows in names, becomes U+FFFD.
    pub fn from_wide(units: &[u16]) -> Self {
        let mut text = String::new();
        for letter in char::decode_utf16(units.iter().copied()) {
            let letter = letter.unwrap_or(char::REPLACEMENT_CHARACTER);
            if N.saturating_sub(text.len()) < letter.len_utf8() {
                return Self {
                    s: BStr(text),
                    truncated: true,
                };
            }
            text.push(letter);
        }
        Self {
            s: BStr(text),
            truncated: false,
        }
    }
}

/// The stable name of a rule, a signal or a column, such as `R01` or `disk[].active`.
///
/// Because it holds only letters and digits of ASCII and `.-_[]`, it can never be a sentence that
/// another program wants to put on our screen.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Word<const N: usize>(BStr<N>);

/// The text is empty, too long or holds something else than a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAWord;

impl fmt::Display for NotAWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not the name of something in this program")
    }
}

impl std::error::Error for NotAWord {}

impl<const N: usize> Word<N> {
    pub fn new(text: &str) -> Result<Self, NotAWord> {
        BStr::new(text).map_err(|_| NotAWord)?.try_into()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<const N: usize> TryFrom<BStr<N>> for Word<N> {
    type Error = NotAWord;

    fn try_from(text: BStr<N>) -> Result<Self, NotAWord> {
        let allowed = |letter: u8| letter.is_ascii_alphanumeric() || b".-_[]".contains(&letter);
        if text.is_empty() || !text.bytes().all(allowed) {
            return Err(NotAWord);
        }
        Ok(Self(text))
    }
}

impl<const N: usize> fmt::Debug for Word<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<const N: usize> fmt::Display for Word<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<'de, const N: usize> Deserialize<'de> for Word<N> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        BStr::deserialize(from)?
            .try_into()
            .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::value::{Error, SeqDeserializer};

    /// Claims a length and then delivers what it has.
    struct Claims<I> {
        length: usize,
        elements: I,
    }

    impl<'de, I: Iterator<Item = u32>> SeqAccess<'de> for Claims<I> {
        type Error = Error;

        fn next_element_seed<S: serde::de::DeserializeSeed<'de>>(
            &mut self,
            seed: S,
        ) -> Result<Option<S::Value>, Error> {
            use serde::de::IntoDeserializer;
            let next = self.elements.next();
            next.map(|value| seed.deserialize(value.into_deserializer()))
                .transpose()
        }

        fn size_hint(&self) -> Option<usize> {
            Some(self.length)
        }
    }

    fn read<const N: usize>(
        length: usize,
        elements: impl Iterator<Item = u32>,
    ) -> Result<BVec<u32, N>, Error> {
        let claims = Claims { length, elements };
        BVec::deserialize(serde::de::value::SeqAccessDeserializer::new(claims))
    }

    #[test]
    fn a_list_that_claims_too_much_is_refused_before_its_first_element() {
        let elements = std::iter::from_fn(|| panic!("an element was read"));
        assert!(read::<8>(9, elements).is_err());
    }

    #[test]
    fn a_claim_alone_reserves_little_memory() {
        let list = read::<{ 1 << 30 }>(1 << 30, std::iter::empty()).unwrap();
        assert!(list.0.capacity() * size_of::<u32>() <= FOR_A_CLAIM);
    }

    #[test]
    fn a_list_without_a_length_is_stopped_at_the_limit() {
        let endless = Claims {
            length: 0,
            elements: std::iter::repeat(1),
        };
        let from = serde::de::value::SeqAccessDeserializer::new(endless);
        assert!(BVec::<u32, 8>::deserialize(from).is_err());
        let eight: SeqDeserializer<_, Error> = SeqDeserializer::new(0..8_u32);
        assert_eq!(BVec::<u32, 8>::deserialize(eight).unwrap().len(), 8);
    }

    #[test]
    fn a_full_list_gives_the_value_back() {
        let mut list = BVec::<_, 1>::new();
        assert_eq!(list.push("a"), Ok(()));
        assert_eq!(list.push("b"), Err("b"));
        assert_eq!(*list, ["a"]);
        assert_eq!(BVec::<_, 1>::try_from(vec![1, 2]), Err(TooLong));
        assert_eq!(*BVec::<_, 2>::first_of(0..), [0, 1]);
    }

    #[test]
    fn a_text_is_cut_between_two_letters() {
        // Two bytes per letter, so the limit falls into the middle of the third one.
        let cut = Text::<5>::new("שלום");
        assert_eq!((cut.s.as_str(), cut.truncated), ("של", true));
        let whole = Text::<8>::new("שלום");
        assert_eq!((whole.s.as_str(), whole.truncated), ("שלום", false));
        assert_eq!(Text::<0>::new(""), Text::default());
        assert!(BStr::<7>::new("שלום").is_err());
    }

    #[test]
    fn a_name_of_windows_is_cut_the_same_way() {
        let name = "進程🦀.exe";
        let units: Vec<u16> = name.encode_utf16().collect();
        assert_eq!(Text::<64>::from_wide(&units).s.as_str(), name);
        for limit in [
            Text::<9>::from_wide(&units).s.len(),
            Text::<9>::new(name).s.len(),
        ] {
            assert_eq!(limit, "進程".len());
        }
        // The limits are three times those of Windows, so a legal name always fits.
        let longest = [0xd800; 255];
        let text = Text::<{ 3 * 255 }>::from_wide(&longest);
        assert!(!text.truncated);
        assert_eq!(text.s.chars().count(), 255);
    }

    #[test]
    fn a_word_is_never_a_sentence() {
        for good in ["R01", "disk[].active", "cpu-one-core", "CpuTime"] {
            assert_eq!(Word::<16>::new(good).unwrap().as_str(), good);
        }
        for bad in ["", "Call us now", "a/b", "ä", "a\n", "12345678901234567"] {
            assert_eq!(Word::<16>::new(bad), Err(NotAWord), "{bad:?}");
        }
        let hostile: serde::de::value::StrDeserializer<'_, Error> =
            serde::de::IntoDeserializer::into_deserializer("Call us now");
        assert!(Word::<16>::deserialize(hostile).is_err());
    }
}
