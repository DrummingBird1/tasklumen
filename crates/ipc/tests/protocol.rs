//! Rules that hold for every message, also for one that is added later.

use proptest::prelude::*;
use serde::de::{self, IntoDeserializer, Visitor, value::Error};
use serde::forward_to_deserialize_any;
use std::fmt::Debug;
use tasklumen_ipc::frame::{self, Frame, FrameError, FrameReader, HEADER, Kind, Message, Side};
use tasklumen_ipc::instance::{AppReply, AppRequest};
use tasklumen_ipc::msg::{Event, Reply, Request};

/// Makes a value of any type that can be sent. Each number makes one choice, for example which
/// variant it is or how long a list is, and 0 stands for the smallest one.
struct Choices<'a> {
    numbers: std::slice::Iter<'a, u64>,
    /// Only letters that are allowed in the name of a rule.
    plain: bool,
    in_array: bool,
}

impl Choices<'_> {
    fn next(&mut self) -> u64 {
        self.numbers.next().copied().unwrap_or(0)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    /// Numbers of every size, not only very large ones.
    fn number(&mut self) -> u64 {
        let number = self.next();
        number >> (number % 64)
    }

    fn text(&mut self) -> String {
        let letters = if self.plain {
            ["a", "Z", "0", ".", "-", "_", "[", "]"]
        } else {
            ["a", " ", "\0", "\n", "%", "ש", "\u{202e}", "🦀"]
        };
        let length = usize::from(self.plain) + self.below(8);
        (0..length).map(|_| letters[self.below(8)]).collect()
    }
}

struct Elements<'a, 'b> {
    choices: &'a mut Choices<'b>,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for Elements<'_, '_> {
    type Error = Error;

    fn next_element_seed<S: de::DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Error> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.choices).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

macro_rules! numbers {
    ($($method:ident $visit:ident $type:ty,)*) => {
        $(fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            visitor.$visit(self.number() as $type)
        })*
    };
}

impl<'de> de::Deserializer<'de> for &mut Choices<'_> {
    type Error = Error;

    numbers! {
        deserialize_u16 visit_u16 u16,
        deserialize_u32 visit_u32 u32,
        deserialize_u64 visit_u64 u64,
        deserialize_i64 visit_i64 i64,
        // A whole number: the rules compare messages, and some fractions differ from themselves.
        deserialize_f32 visit_f32 f32,
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        // Alone it is a set of flags, and most of them do not exist.
        let limit = if self.in_array { 256 } else { 4 };
        visitor.visit_u8(self.below(limit) as u8)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_bool(self.below(2) == 1)
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_char(['C', 'ש', '🦀'][self.below(3)])
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_str(&self.text())
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.below(2) {
            0 => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let left = self.below(3);
        visitor.visit_seq(Elements {
            choices: self,
            left,
        })
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        left: usize,
        visitor: V,
    ) -> Result<V::Value, Error> {
        let before = std::mem::replace(&mut self.in_array, true);
        let value = visitor.visit_seq(Elements {
            choices: self,
            left,
        });
        self.in_array = before;
        value
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        let left = fields.len();
        visitor.visit_seq(Elements {
            choices: self,
            left,
        })
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        left: usize,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_seq(Elements {
            choices: self,
            left,
        })
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        let index = self.below(variants.len()) as u32;
        visitor.visit_enum(Variant {
            choices: self,
            index,
        })
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Error> {
        panic!("a new kind of value: add it above")
    }

    forward_to_deserialize_any! {
        i8 i16 i32 i128 u128 f64 string bytes byte_buf unit unit_struct map identifier ignored_any
    }
}

struct Variant<'a, 'b> {
    choices: &'a mut Choices<'b>,
    index: u32,
}

impl<'de, 'a, 'b> de::EnumAccess<'de> for Variant<'a, 'b> {
    type Error = Error;
    type Variant = &'a mut Choices<'b>;

    fn variant_seed<S: de::DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, Self::Variant), Error> {
        let variant = seed.deserialize(self.index.into_deserializer())?;
        Ok((variant, self.choices))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Choices<'_> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        Ok(())
    }

    fn newtype_variant_seed<S: de::DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Error> {
        seed.deserialize(self)
    }

    fn tuple_variant<V: Visitor<'de>>(self, left: usize, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(Elements {
            choices: self,
            left,
        })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        self.tuple_variant(fields.len(), visitor)
    }
}

fn make<M: Message>(numbers: &[u64]) -> M {
    let with = |plain| {
        M::deserialize(&mut Choices {
            numbers: numbers.iter(),
            plain,
            in_array: false,
        })
    };
    // A message with the name of a rule in it cannot be made with every letter.
    with(false).or_else(|_| with(true)).unwrap()
}

fn choices() -> impl Strategy<Value = Vec<u64>> {
    prop::collection::vec(any::<u64>(), 0..120)
}

/// What the other side gets when these bytes arrive.
fn receive(kind: Kind, mut bytes: &[u8]) -> Result<Option<Frame>, FrameError> {
    let mut reader = FrameReader::new(match kind {
        Kind::Request => Side::Server,
        Kind::Reply | Kind::Event => Side::Client,
    });
    while !bytes.is_empty() {
        let space = reader.space();
        let now;
        (now, bytes) = bytes.split_at(space.len().min(bytes.len()));
        space[..now.len()].copy_from_slice(now);
        if let Some(frame) = reader.filled(now.len())? {
            assert!(bytes.is_empty(), "more than one frame");
            return Ok(Some(frame));
        }
    }
    Ok(None)
}

fn read<M: Message>(bytes: &[u8]) -> Result<M, FrameError> {
    receive(M::KIND, bytes)?
        .ok_or(FrameError::Payload)?
        .read::<M>()
}

/// A frame around `payload`.
fn around<M: Message>(payload: &[u8]) -> Vec<u8> {
    let number = u8::from(M::KIND != Kind::Event);
    let mut bytes = u32::try_from(payload.len()).unwrap().to_le_bytes().to_vec();
    bytes.extend([1, M::KIND as u8, 0, 0, number, 0, 0, 0]);
    bytes.extend(payload);
    bytes
}

fn comes_back<M: Message + PartialEq + Debug>(numbers: &[u64]) {
    let message: M = make(numbers);
    let bytes = frame::encode(u32::from(M::KIND != Kind::Event), &message).unwrap();
    let length = frame::wire_len(&message).unwrap();
    assert_eq!(bytes.len(), HEADER + length);
    assert_eq!(read::<M>(&bytes).as_ref(), Ok(&message));

    // Neither shorter nor longer than its frame.
    let payload = &bytes[HEADER..];
    assert_eq!(around::<M>(payload), bytes);
    for shorter in 0..length {
        let cut = around::<M>(&payload[..shorter]);
        assert_eq!(read::<M>(&cut), Err(FrameError::Payload), "{shorter}");
    }
    for more in [0, 1, 0xff] {
        let longer = around::<M>(&[payload, &[more]].concat());
        assert_eq!(read::<M>(&longer), Err(FrameError::Payload), "{more}");
    }
}

fn is_stable<M: Message + PartialEq + Debug>(payload: &[u8]) {
    let Ok(message) = read::<M>(&around::<M>(payload)) else {
        return;
    };
    let bytes = frame::encode(u32::from(M::KIND != Kind::Event), &message).unwrap();
    assert_eq!(read::<M>(&bytes), Ok(message));
}

/// Some bytes of a right message are changed. What can still be read must be a message like every
/// other one.
fn survives<M: Message + PartialEq + Debug>(numbers: &[u64], changes: &[(u16, u8)]) {
    let message: M = make(numbers);
    let number = u32::from(M::KIND != Kind::Event);
    let mut bytes = frame::encode(number, &message).unwrap();
    let payload = &mut bytes[HEADER..];
    for (place, value) in changes {
        let place = usize::from(*place) % payload.len();
        payload[place] = *value;
    }
    // This one is not equal to itself.
    if !format!("{:?}", read::<M>(&around::<M>(payload))).contains("NaN") {
        is_stable::<M>(payload);
    }
}

proptest! {
    #[test]
    fn every_message_comes_back_and_fills_its_frame(numbers in choices()) {
        comes_back::<Request>(&numbers);
        comes_back::<Reply>(&numbers);
        comes_back::<Event>(&numbers);
        comes_back::<AppRequest>(&numbers);
        comes_back::<AppReply>(&numbers);
    }

    #[test]
    fn a_damaged_message_is_refused_or_whole(
        numbers in choices(),
        changes in prop::collection::vec(any::<(u16, u8)>(), 1..6),
    ) {
        survives::<Request>(&numbers, &changes);
        survives::<Reply>(&numbers, &changes);
        survives::<Event>(&numbers, &changes);
        survives::<AppRequest>(&numbers, &changes);
        survives::<AppReply>(&numbers, &changes);
    }

    #[test]
    fn any_bytes_are_either_a_frame_or_an_error(
        mut bytes in prop::collection::vec(any::<u8>(), 0..64),
        right in any::<bool>(),
    ) {
        if right && bytes.len() >= 8 {
            bytes[1..8].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0]);
        }
        for kind in [Kind::Request, Kind::Reply] {
            let mut reader = FrameReader::new(match kind {
                Kind::Request => Side::Server,
                _ => Side::Client,
            });
            for byte in &bytes {
                let space = reader.space();
                prop_assert!(space.len() <= frame::MAX_S2C as usize);
                let Some(first) = space.first_mut() else { break };
                *first = *byte;
                let _ = reader.filled(1);
            }
        }
    }
}

/// How many messages of this type exist. Every other one must be refused.
fn kinds<M: Message>() -> usize {
    let known = |index: &u8| {
        let mut payload = vec![*index];
        // Enough for each of them: zeros are the smallest value of everything.
        payload.resize(4096, 0);
        postcard::take_from_bytes::<M>(&payload).is_ok()
    };
    let count = (0..=0x7f).take_while(known).count();
    assert!((0..=0x7f).skip(count).all(|index| !known(&index)));
    // The same numbers, written with more bytes than necessary or with other bits.
    for high in 1..=0x7f {
        assert!(postcard::take_from_bytes::<M>(&[0x80, high, 0, 0, 0, 0, 0, 0]).is_err());
    }
    count
}

#[test]
fn a_message_that_does_not_exist_is_refused() {
    assert_eq!(kinds::<Request>(), 13);
    assert_eq!(kinds::<Reply>(), 10);
    assert_eq!(kinds::<Event>(), 4);
    assert_eq!(kinds::<AppRequest>(), 3);
    assert_eq!(kinds::<AppReply>(), 3);
}

/// The bytes of many messages that are always the same, as one number.
fn fingerprint<M: Message>() -> u64 {
    let mut state = 1_u64;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for _ in 0..2000 {
        let numbers: Vec<u64> = std::iter::from_fn(|| {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            Some(state >> 7)
        })
        .take(60)
        .collect();
        let message: M = make(&numbers);
        let bytes = frame::encode(u32::from(M::KIND != Kind::Event), &message).unwrap();
        for byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// If this fails, an older or newer program no longer understands this one. During an upgrade both
/// run side by side. So either undo the change, or raise [`tasklumen_ipc::msg::PROTO`] (the first
/// three) or the version in the name of the pipe (the last two), and then put the new number here.
#[test]
fn the_bytes_of_the_messages_have_not_changed() {
    assert_eq!(
        [
            fingerprint::<Request>(),
            fingerprint::<Reply>(),
            fingerprint::<Event>(),
            fingerprint::<AppRequest>(),
            fingerprint::<AppReply>(),
        ],
        [
            14816648627646657379,
            14458717319668908220,
            6186650278119567276,
            5976950391759261104,
            15650961949278015301,
        ]
    );
}

#[test]
fn the_generator_reaches_every_message() {
    let mut seen = std::collections::BTreeSet::new();
    for first in 0..13 {
        let message: Request = make(&[first]);
        seen.insert(format!("{message:?}"));
    }
    assert_eq!(seen.len(), 13);
}
