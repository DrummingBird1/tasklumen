//! One frame on a pipe: a header of 12 bytes, then one message.
//!
//! | offset | size | field |
//! |---|---|---|
//! | 0 | 4 | length of the message in bytes |
//! | 4 | 1 | version of this layout, 1 |
//! | 5 | 1 | kind: 0 request, 1 reply, 2 event |
//! | 6 | 2 | flags, 0 |
//! | 8 | 4 | number: rises with each request, a reply repeats it, an event has 0 |
//!
//! Numbers are little endian. Whoever receives something else closes the connection and does not
//! say why.

use serde::{Serialize, de::DeserializeOwned};
use std::fmt;

/// The longest request. No request holds a name or a path.
pub const MAX_C2S: u32 = 4 * 1024;
/// The longest reply or event. Every message fits into one frame.
pub const MAX_S2C: u32 = 1024 * 1024;

pub const HEADER: usize = 12;
const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Request = 0,
    Reply = 1,
    Event = 2,
}

impl Kind {
    const fn limit(self) -> u32 {
        match self {
            Self::Request => MAX_C2S,
            Self::Reply | Self::Event => MAX_S2C,
        }
    }
}

/// What can travel in a frame.
pub trait Message: Serialize + DeserializeOwned {
    const KIND: Kind;
}

/// What is wrong with a frame. For the log and for tests; the other side never gets to know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    Version,
    /// Unknown, or sent by the wrong side.
    Kind,
    Flags,
    /// Longer than its kind may be.
    TooLong,
    /// A number that does not rise, or that its kind must not have.
    Sequence,
    /// Not exactly one message.
    Payload,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Version => "unknown version of the frame",
            Self::Kind => "wrong kind of frame",
            Self::Flags => "unknown flags",
            Self::TooLong => "frame too long",
            Self::Sequence => "wrong frame number",
            Self::Payload => "not a message",
        })
    }
}

impl std::error::Error for FrameError {}

/// The end of the pipe that receives. It decides what may arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Requests only.
    Server,
    /// Replies and events.
    Client,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    len: u32,
    kind: Kind,
    seq: u32,
}

impl Header {
    fn to_bytes(self) -> [u8; HEADER] {
        let [l0, l1, l2, l3] = self.len.to_le_bytes();
        let [s0, s1, s2, s3] = self.seq.to_le_bytes();
        let kind = self.kind as u8;
        [l0, l1, l2, l3, VERSION, kind, 0, 0, s0, s1, s2, s3]
    }

    /// Checks everything that can be known before the message itself is there.
    fn read(bytes: [u8; HEADER], side: Side) -> Result<Self, FrameError> {
        let [l0, l1, l2, l3, version, kind, f0, f1, s0, s1, s2, s3] = bytes;
        if version != VERSION {
            return Err(FrameError::Version);
        }
        let kind = match (side, kind) {
            (Side::Server, 0) => Kind::Request,
            (Side::Client, 1) => Kind::Reply,
            (Side::Client, 2) => Kind::Event,
            _ => return Err(FrameError::Kind),
        };
        if [f0, f1] != [0, 0] {
            return Err(FrameError::Flags);
        }
        let seq = u32::from_le_bytes([s0, s1, s2, s3]);
        if (seq == 0) != (kind == Kind::Event) {
            return Err(FrameError::Sequence);
        }
        let len = u32::from_le_bytes([l0, l1, l2, l3]);
        if len > kind.limit() {
            return Err(FrameError::TooLong);
        }
        // Even the shortest message has one byte, which says what it is.
        if len == 0 {
            return Err(FrameError::Payload);
        }
        Ok(Self { len, kind, seq })
    }
}

/// A complete frame for one write. `seq` is 0 for an event and nothing else.
pub fn encode<M: Message>(seq: u32, message: &M) -> Result<Vec<u8>, FrameError> {
    if (seq == 0) != (M::KIND == Kind::Event) {
        return Err(FrameError::Sequence);
    }
    let frame = postcard::to_extend(message, vec![0; HEADER]);
    let mut frame = frame.map_err(|_| FrameError::Payload)?;
    let len = u32::try_from(frame.len().saturating_sub(HEADER)).unwrap_or(u32::MAX);
    if len > M::KIND.limit() {
        return Err(FrameError::TooLong);
    }
    let header = Header {
        len,
        kind: M::KIND,
        seq,
    };
    if let Some(place) = frame.first_chunk_mut() {
        *place = header.to_bytes();
    }
    Ok(frame)
}

/// How long a value is inside a message.
pub fn wire_len<T: Serialize>(value: &T) -> Result<usize, FrameError> {
    postcard::serialize_with_flavor(value, postcard::ser_flavors::Size::default())
        .map_err(|_| FrameError::Payload)
}

/// A received frame. Its header is right; what it carries has not been read yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: Kind,
    pub seq: u32,
    payload: Vec<u8>,
}

impl Frame {
    /// Exactly one message of this type: no byte less and no byte more.
    pub fn read<M: Message>(&self) -> Result<M, FrameError> {
        if self.kind != M::KIND {
            return Err(FrameError::Kind);
        }
        match postcard::take_from_bytes(&self.payload) {
            Ok((message, [])) => Ok(message),
            _ => Err(FrameError::Payload),
        }
    }
}

/// Puts frames together from the pieces that a pipe delivers.
///
/// ```text
/// loop {
///     let n = read_from_pipe(reader.space());
///     if let Some(frame) = reader.filled(n)? { handle(frame) }
/// }
/// ```
#[derive(Debug)]
pub struct FrameReader {
    side: Side,
    header: [u8; HEADER],
    /// Set while the message itself is arriving.
    current: Option<Header>,
    payload: Vec<u8>,
    /// How much of the header or of the message has arrived.
    have: usize,
    /// The number of the last request.
    last: u32,
    broken: Option<FrameError>,
}

impl FrameReader {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            header: [0; HEADER],
            current: None,
            payload: Vec::new(),
            have: 0,
            last: 0,
            broken: None,
        }
    }

    /// Where the next bytes belong. Never empty, except after an error.
    pub fn space(&mut self) -> &mut [u8] {
        let whole = match self.current {
            _ if self.broken.is_some() => &mut [],
            None => self.header.as_mut_slice(),
            Some(_) => self.payload.as_mut_slice(),
        };
        whole.get_mut(self.have..).unwrap_or_default()
    }

    /// `n` bytes have been written to the start of [`Self::space`]. Gives a frame when its last
    /// byte was among them. An error is final: the connection must be closed.
    pub fn filled(&mut self, n: usize) -> Result<Option<Frame>, FrameError> {
        if let Some(error) = self.broken {
            return Err(error);
        }
        let frame = self.advance(n);
        if let Err(error) = frame {
            self.broken = Some(error);
            self.payload = Vec::new();
        }
        frame
    }

    fn advance(&mut self, n: usize) -> Result<Option<Frame>, FrameError> {
        let missing = self.space().len();
        let Some(missing) = missing.checked_sub(n) else {
            return Err(FrameError::TooLong);
        };
        self.have = self.have.saturating_add(n);
        if missing > 0 {
            return Ok(None);
        }
        self.have = 0;
        if let Some(Header { kind, seq, .. }) = self.current.take() {
            let payload = std::mem::take(&mut self.payload);
            return Ok(Some(Frame { kind, seq, payload }));
        }
        let header = Header::read(self.header, self.side)?;
        if header.kind == Kind::Request {
            if header.seq <= self.last {
                return Err(FrameError::Sequence);
            }
            self.last = header.seq;
        }
        // The length has been checked, so this is the first moment to reserve memory for it.
        self.payload = vec![0; usize::try_from(header.len).map_err(|_| FrameError::TooLong)?];
        self.current = Some(header);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Question(Vec<u8>);

    impl Message for Question {
        const KIND: Kind = Kind::Request;
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct News(bool);

    impl Message for News {
        const KIND: Kind = Kind::Event;
    }

    /// Feeds `bytes` in pieces of at most `piece` bytes.
    fn receive(
        reader: &mut FrameReader,
        mut bytes: &[u8],
        piece: usize,
    ) -> Result<Vec<Frame>, FrameError> {
        let mut frames = Vec::new();
        while !bytes.is_empty() {
            let space = reader.space();
            let n = space.len().min(piece).min(bytes.len());
            let (now, later) = bytes.split_at(n);
            space[..n].copy_from_slice(now);
            frames.extend(reader.filled(n)?);
            bytes = later;
        }
        Ok(frames)
    }

    fn header(change: impl FnOnce(&mut [u8; HEADER])) -> [u8; HEADER] {
        let mut bytes = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
        change(&mut bytes);
        bytes
    }

    #[test]
    fn frames_arrive_whole_however_the_pipe_cuts_them() {
        let questions = [Question(vec![1, 2, 3]), Question(vec![]), Question(vec![9])];
        let mut bytes = Vec::new();
        for (seq, question) in (1..).zip(&questions) {
            bytes.extend(encode(seq, question).unwrap());
        }
        for piece in 1..=bytes.len() {
            let mut reader = FrameReader::new(Side::Server);
            let frames = receive(&mut reader, &bytes, piece).unwrap();
            let read: Vec<Question> = frames.iter().map(|f| f.read().unwrap()).collect();
            assert_eq!(read, questions);
            assert!(frames.iter().map(|frame| frame.seq).eq(1..=3));
        }
    }

    #[test]
    fn a_wrong_header_ends_the_connection() {
        let bad = [
            (header(|h| h[4] = 2), FrameError::Version),
            (header(|h| h[4] = 0), FrameError::Version),
            (header(|h| h[5] = 1), FrameError::Kind),
            (header(|h| h[5] = 3), FrameError::Kind),
            (header(|h| h[6] = 1), FrameError::Flags),
            (header(|h| h[7] = 0x80), FrameError::Flags),
            (header(|h| h[8] = 0), FrameError::Sequence),
            (header(|h| h[0] = 0), FrameError::Payload),
            (header(|h| h[..4].fill(0xff)), FrameError::TooLong),
        ];
        for (bytes, error) in bad {
            let mut reader = FrameReader::new(Side::Server);
            assert_eq!(receive(&mut reader, &bytes, 12), Err(error));
            assert_eq!(reader.payload.capacity(), 0, "memory for a wrong frame");
            // Nothing that follows can repair it.
            assert!(reader.space().is_empty());
            assert_eq!(reader.filled(0), Err(error));
        }
    }

    #[test]
    fn each_side_has_its_own_limit() {
        let [l0, l1, l2, l3] = MAX_C2S.to_le_bytes();
        let longest = header(|h| h[..4].copy_from_slice(&[l0, l1, l2, l3]));
        let mut server = FrameReader::new(Side::Server);
        assert_eq!(receive(&mut server, &longest, 12), Ok(vec![]));
        assert_eq!(server.space().len(), MAX_C2S as usize);

        for (len, right) in [(MAX_S2C, true), (MAX_S2C + 1, false)] {
            let bytes = header(|h| {
                h[..4].copy_from_slice(&len.to_le_bytes());
                h[5] = 1;
            });
            let mut client = FrameReader::new(Side::Client);
            assert_eq!(receive(&mut client, &bytes, 12).is_ok(), right);
        }
        let too_long = Question(vec![0; MAX_C2S as usize]);
        assert_eq!(encode(1, &too_long), Err(FrameError::TooLong));
    }

    #[test]
    fn the_numbers_of_requests_must_rise() {
        for (numbers, right) in [
            ([1, 2], true),
            ([5, 900], true),
            ([2, 2], false),
            ([2, 1], false),
        ] {
            let mut reader = FrameReader::new(Side::Server);
            let frames = numbers.map(|seq| encode(seq, &Question(vec![])).unwrap());
            let result = receive(&mut reader, &frames.concat(), 64);
            assert_eq!(result.is_ok(), right, "{numbers:?}");
        }
    }

    #[test]
    fn only_an_event_has_the_number_0() {
        assert_eq!(encode(0, &Question(vec![])), Err(FrameError::Sequence));
        assert_eq!(encode(1, &News(true)), Err(FrameError::Sequence));
        let mut reader = FrameReader::new(Side::Client);
        let frames = receive(&mut reader, &encode(0, &News(true)).unwrap(), 5).unwrap();
        assert_eq!(frames[0].read(), Ok(News(true)));
        assert_eq!(frames[0].read::<Question>(), Err(FrameError::Kind));
    }

    #[test]
    fn a_message_is_neither_shorter_nor_longer_than_its_frame() {
        let frame = |payload: &[u8]| Frame {
            kind: Kind::Event,
            seq: 0,
            payload: payload.to_vec(),
        };
        assert_eq!(frame(&[1]).read(), Ok(News(true)));
        for wrong in [&[][..], &[1, 0], &[2]] {
            assert_eq!(frame(wrong).read::<News>(), Err(FrameError::Payload));
        }
    }

    #[test]
    fn more_bytes_than_there_was_room_for_are_an_error() {
        let mut reader = FrameReader::new(Side::Server);
        assert_eq!(reader.filled(HEADER + 1), Err(FrameError::TooLong));
    }
}
