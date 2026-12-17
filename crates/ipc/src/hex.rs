//! Bytes as text, two digits per byte.
//!
//! Only lowercase digits are read, so each value has exactly one spelling. That matters where the
//! text becomes a part of a name, such as that of a pipe or an event.

use std::fmt::Write;

pub fn encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing into a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// `None` unless the text has exactly two lowercase digits for each of the `N` bytes.
pub fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if pairs.len() != N || !rest.is_empty() {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, [high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (digit(*high)? << 4) | digit(*low)?;
    }
    Some(bytes)
}

fn digit(letter: u8) -> Option<u8> {
    if letter.is_ascii_uppercase() {
        return None;
    }
    u8::try_from(char::from(letter).to_digit(16)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_come_back() {
        let bytes = [0x00, 0x1f, 0xa0, 0xff];
        assert_eq!(encode(&bytes), "001fa0ff");
        assert_eq!(decode("001fa0ff"), Some(bytes));
        assert_eq!(decode::<0>(""), Some([]));
    }

    #[test]
    fn every_other_spelling_is_refused() {
        for text in [
            "", "0", "001", "00110", "0A11", "0g11", " 011", "0x11", "+011", "é11", "00\u{0}1",
        ] {
            assert_eq!(decode::<2>(text), None, "{text:?}");
        }
    }
}
