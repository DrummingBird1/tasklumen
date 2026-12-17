//! Checked access to a block of bytes.

/// Bytes that the kernel wrote.
///
/// Every function returns `None` if what it has to read is not completely inside. Numbers are put
/// together from single bytes, because nobody promises that they lie at a round address.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block<'a> {
    bytes: &'a [u8],
    /// Where the first byte was when the kernel wrote it. The kernel puts addresses into its lists.
    address: u64,
}

macro_rules! numbers {
    ($($name:ident)*) => {
        $(
            pub(crate) fn $name(self, offset: usize) -> Option<$name> {
                self.bytes(offset).map($name::from_le_bytes)
            }
        )*
    };
}

impl<'a> Block<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self::written_at(bytes.as_ptr().addr() as u64, bytes)
    }

    /// For a copy of a block: `address` is where the kernel wrote it.
    pub(crate) fn written_at(address: u64, bytes: &'a [u8]) -> Self {
        Self { bytes, address }
    }

    pub(crate) fn len(self) -> usize {
        self.bytes.len()
    }

    numbers! { u8 u16 u32 u64 i16 i32 }

    pub(crate) fn bytes<const N: usize>(self, offset: usize) -> Option<[u8; N]> {
        self.part(offset, N)?.bytes.try_into().ok()
    }

    /// `length` bytes from `offset`, as a block of their own.
    pub(crate) fn part(self, offset: usize, length: usize) -> Option<Self> {
        let end = offset.checked_add(length)?;
        let bytes = self.bytes.get(offset..end)?;
        Some(Self::written_at(self.address_of(offset)?, bytes))
    }

    /// Everything from `offset` on.
    pub(crate) fn rest(self, offset: usize) -> Option<Self> {
        self.part(offset, self.len().checked_sub(offset)?)
    }

    /// `count` entries of `size` bytes each, one after the other. `None` if not all of them fit.
    pub(crate) fn entries(
        self,
        offset: usize,
        count: usize,
        size: usize,
    ) -> Option<impl ExactSizeIterator<Item = Self>> {
        let size = size.max(1);
        let list = self.part(offset, count.checked_mul(size)?)?;
        Some((0..count).map(move |number| {
            let place = number.saturating_mul(size);
            // It cannot fail, because the whole list fits.
            list.part(place, size).unwrap_or(list)
        }))
    }

    /// The `length` bytes to which an address in the block points. `None` if they lie outside.
    pub(crate) fn at(self, address: u64, length: usize) -> Option<Self> {
        self.part(self.offset_of(address)?, length)
    }

    /// How far an address lies behind the beginning. It can lie behind the end too.
    pub(crate) fn offset_of(self, address: u64) -> Option<usize> {
        usize::try_from(address.checked_sub(self.address)?).ok()
    }

    /// Text of `length` bytes to which an address in the block points. Halves of characters become
    /// a replacement character.
    pub(crate) fn text(self, address: u64, length: usize) -> Option<String> {
        let units = self.at(address, length)?.bytes.as_chunks::<2>().0;
        let units = units.iter().map(|unit| u16::from_le_bytes(*unit));
        Some(
            char::decode_utf16(units)
                .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
        )
    }

    /// The first `length` bytes as text.
    pub(crate) fn text_at_start(self, length: usize) -> Option<String> {
        self.text(self.address, length)
    }

    fn address_of(self, offset: usize) -> Option<u64> {
        self.address.checked_add(u64::try_from(offset).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn numbers_are_read_where_they_lie() {
        let bytes = [1, 2, 3, 4, 5, 6, 7, 8, 0xFF];
        let block = Block::new(&bytes);
        assert_eq!(block.u16(1), Some(0x0302));
        assert_eq!(block.u64(0), Some(0x0807_0605_0403_0201));
        // One byte too far.
        assert_eq!(block.u64(2), None);
        assert_eq!(block.u32(usize::MAX), None);
        assert_eq!(block.part(3, 4).unwrap().u16(2), Some(0x0706));
        assert_eq!(block.rest(9).unwrap().len(), 0);
        assert!(block.rest(10).is_none());
    }

    #[test]
    fn an_address_leads_only_into_the_block() {
        let text = "name";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let block = Block::written_at(0x1000, &bytes);
        assert_eq!(block.text(0x1000, 8).unwrap(), text);
        // An address means the same in every part of the block.
        assert_eq!(block.rest(2).unwrap().text(0x1004, 4).unwrap(), "me");
        assert_eq!(block.text(0x0FFE, 4), None);
        assert_eq!(block.text(0x1006, 4), None);
        assert_eq!(block.text(u64::MAX, 2), None);
        assert_eq!(block.text(0, 0), None);
    }

    proptest! {
        /// It never reads outside, whatever the numbers in the list say.
        #[test]
        fn nothing_outside_is_ever_read(
            bytes in prop::collection::vec(any::<u8>(), 0..64),
            offset in prop_oneof![0..80_usize, any::<usize>()],
            count in prop_oneof![0..20_usize, any::<usize>()],
            size in prop_oneof![0..20_usize, any::<usize>()],
        ) {
            let block = Block::new(&bytes);
            let fits = |length: usize| {
                offset.checked_add(length).is_some_and(|end| end <= bytes.len())
            };
            prop_assert_eq!(block.u64(offset).is_some(), fits(8));
            prop_assert_eq!(block.part(offset, count).is_some(), fits(count));
            let address = (bytes.as_ptr().addr() as u64).checked_add(offset as u64);
            let text = address.and_then(|address| block.text(address, count));
            prop_assert_eq!(text.is_some(), address.is_some() && fits(count));
            if let Some(entries) = block.entries(offset, count, size) {
                prop_assert_eq!(entries.len(), count);
                let length: usize = entries.map(Block::len).sum();
                prop_assert!(fits(length));
            }
        }
    }
}
