//! Recordings: what was measured in a few minutes, as text, to be played again.

use super::{Arch, Caps, Sig, Snapshot};
use serde::{Deserialize, Serialize};
use std::{error::Error, fmt};

/// A recording has one line with facts about the PC, and then one line for each snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub header: RecordingHeader,
    pub snapshots: Vec<Snapshot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordingHeader {
    /// [`Recording::FORMAT`] when it was made.
    pub format: u32,
    pub os_build: u32,
    pub arch: Arch,
    /// Bytes of memory.
    pub ram: Sig<u64>,
    /// Logical processors.
    pub logical: u32,
    pub caps: Caps,
}

impl Recording {
    /// It goes up when recordings that were made before can no longer be read.
    pub const FORMAT: u32 = 1;

    /// Reads UTF-8, and also UTF-16 with a byte order mark, because Windows PowerShell writes that
    /// when the output of a program goes into a file.
    pub fn parse(bytes: &[u8]) -> Result<Self, RecordingError> {
        let text = decode(bytes).ok_or_else(|| RecordingError::new(1, "this is not text"))?;
        let mut lines = text
            .lines()
            .zip(1..)
            .filter(|(line, _)| !line.trim().is_empty());
        let (line, number) = lines
            .next()
            .ok_or_else(|| RecordingError::new(1, "it is empty"))?;
        let header: RecordingHeader = read(line, number)?;
        if header.format != Self::FORMAT {
            let problem = format!("format {} is not supported", header.format);
            return Err(RecordingError::new(number, problem));
        }
        let lines: Vec<_> = lines.collect();
        let mut snapshots = Vec::with_capacity(lines.len());
        for (place, (line, number)) in lines.iter().enumerate() {
            match read(line, *number) {
                Ok(snapshot) => snapshots.push(snapshot),
                // The program stopped while it wrote this line. The others are good.
                Err(_) if place + 1 == lines.len() && !text.ends_with('\n') => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self { header, snapshots })
    }
}

impl RecordingHeader {
    /// The first line of a recording, without the end of the line.
    pub fn to_line(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }
}

impl Snapshot {
    /// One more line of a recording, without the end of the line.
    pub fn to_line(&self) -> serde_json::Result<String> {
        serde_json::to_string(self)
    }
}

/// Why a recording cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingError {
    /// Counted from 1.
    pub line: usize,
    pub problem: String,
}

impl RecordingError {
    fn new(line: usize, problem: impl Into<String>) -> Self {
        Self {
            line,
            problem: problem.into(),
        }
    }
}

impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {} of the recording: {}", self.line, self.problem)
    }
}

impl Error for RecordingError {}

fn read<'a, T: Deserialize<'a>>(line: &'a str, number: usize) -> Result<T, RecordingError> {
    serde_json::from_str(line).map_err(|error| RecordingError::new(number, error.to_string()))
}

fn decode(bytes: &[u8]) -> Option<String> {
    let wide = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let (pairs, rest) = bytes.as_chunks();
        let units: Vec<u16> = pairs.iter().copied().map(unit).collect();
        rest.is_empty().then(|| String::from_utf16(&units).ok())?
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok(),
        _ => String::from_utf8(bytes.to_vec()).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mono, Why};

    fn example() -> Recording {
        let snapshot = |seq| Snapshot::empty(seq, Mono(seq * 1000), 0, Why::NotSampledYet);
        Recording {
            header: RecordingHeader {
                format: Recording::FORMAT,
                os_build: 26200,
                arch: Arch::Arm64,
                ram: Sig::Value(16 << 30),
                logical: 8,
                caps: Caps::unknown(),
            },
            snapshots: vec![snapshot(1), snapshot(2)],
        }
    }

    fn text(recording: &Recording) -> String {
        let mut lines = vec![recording.header.to_line().unwrap()];
        lines.extend(recording.snapshots.iter().map(|s| s.to_line().unwrap()));
        lines.join("\r\n") + "\r\n"
    }

    #[test]
    fn it_reads_every_encoding_that_a_shell_writes() {
        let recording = example();
        let text = text(&recording);
        let utf16 = |bom: &[u8], unit: fn(u16) -> [u8; 2]| {
            let units = text.encode_utf16().flat_map(unit);
            bom.iter().copied().chain(units).collect::<Vec<u8>>()
        };
        let forms = [
            text.clone().into_bytes(),
            [b"\xEF\xBB\xBF", text.as_bytes()].concat(),
            utf16(b"\xFF\xFE", u16::to_le_bytes),
            utf16(b"\xFE\xFF", u16::to_be_bytes),
        ];
        for form in forms {
            assert_eq!(Recording::parse(&form).as_ref(), Ok(&recording));
        }
    }

    #[test]
    fn a_line_that_was_cut_off_costs_only_itself() {
        let recording = example();
        let text = text(&recording);
        let cut = Recording::parse(&text.as_bytes()[..text.len() - 20]).unwrap();
        assert_eq!(cut.snapshots, recording.snapshots[..1]);
    }

    #[test]
    fn it_says_which_line_is_wrong() {
        let mut text = text(&example());
        text.push_str("{\"seq\": 3}\n");
        assert_eq!(Recording::parse(text.as_bytes()).unwrap_err().line, 4);
        let other = text.replacen("\"format\":1", "\"format\":99", 1);
        let error = Recording::parse(other.as_bytes()).unwrap_err();
        assert_eq!((error.line, error.problem.contains("99")), (1, true));
        assert_eq!(Recording::parse(b"").unwrap_err().line, 1);
        assert_eq!(Recording::parse(b"\xFF\xFEa").unwrap_err().line, 1);
    }
}
