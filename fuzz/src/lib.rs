//! Everything that reads what another program wrote, as functions that take any bytes.
//!
//! None of them may panic, reserve more memory than its messages need, or accept something that it
//! would write in another way.
//!
//! ```text
//! cargo fuzz run frame -- -malloc_limit_mb=4     on Linux, until something is found
//! cargo run --bin frame -- crash-1234            the same input once, also on Windows
//! cargo test                                     every target with its corpus and broken copies
//! ```

use std::collections::HashSet;
use std::path::Path;
use tasklumen_ipc::frame::{
    self, Frame, FrameError, FrameReader, HEADER, Kind, MAX_C2S, MAX_S2C, Message, Side,
};
use tasklumen_ipc::instance::{AppReply, AppRequest};
use tasklumen_ipc::msg::{Event, Reply, Request};
use tasklumen_ipc::names::arg;
use tasklumen_launcher::entry::Entry;
use tasklumen_update::package::{MAX_FILES, Package, Payload};
use tasklumen_update::testing::parse_release;

/// The program of a target.
#[macro_export]
macro_rules! target {
    ($target:path) => {
        #[cfg(fuzzing)]
        libfuzzer_sys::fuzz_target!(|data: &[u8]| $target(data));

        #[cfg(not(fuzzing))]
        fn main() {
            for file in std::env::args_os().skip(1) {
                $target(&std::fs::read(file).expect("a file with an input"));
            }
        }
    };
}

/// What comes through a pipe, however it is cut into pieces.
pub fn frame(data: &[u8]) {
    for side in [Side::Server, Side::Client] {
        let whole = receive(side, data, usize::MAX);
        assert_eq!(receive(side, data, 1 + data.len() % 7), whole);
    }
}

/// All frames, and the error that ended the connection.
fn receive(side: Side, mut data: &[u8], piece: usize) -> (Vec<Frame>, Option<FrameError>) {
    let limit = match side {
        Side::Server => MAX_C2S,
        Side::Client => MAX_S2C,
    };
    let mut reader = FrameReader::new(side);
    let mut frames = Vec::new();
    while !data.is_empty() {
        let space = reader.space();
        assert!((1..=limit as usize).contains(&space.len()));
        let (now, later) = data.split_at(space.len().min(piece).min(data.len()));
        space[..now.len()].copy_from_slice(now);
        match reader.filled(now.len()) {
            Ok(frame) => frames.extend(frame),
            Err(error) => {
                assert!(reader.space().is_empty());
                assert_eq!(reader.filled(0), Err(error));
                return (frames, Some(error));
            }
        }
        data = later;
    }
    (frames, None)
}

/// What a client sends to the service or to a running app.
pub fn request(data: &[u8]) {
    message::<Request>(data);
    message::<AppRequest>(data);
}

/// What the app and `tl` believe about the other end of their pipe.
pub fn reply(data: &[u8]) {
    message::<Reply>(data);
    message::<Event>(data);
    message::<AppReply>(data);
}

fn message<M: Message>(data: &[u8]) {
    let Some(message) = read::<M>(data) else {
        return;
    };
    let written = write(&message);
    let again = read::<M>(&written[HEADER..]).expect("we can read what we write");
    // The bytes and not the messages: a number that is none differs from itself.
    assert_eq!(write(&again), written);
}

fn write<M: Message>(message: &M) -> Vec<u8> {
    let seq = u32::from(M::KIND != Kind::Event);
    frame::encode(seq, message).expect("what was accepted can be sent again")
}

fn read<M: Message>(payload: &[u8]) -> Option<M> {
    let seq = u32::from(M::KIND != Kind::Event);
    let side = match M::KIND {
        Kind::Request => Side::Server,
        Kind::Reply | Kind::Event => Side::Client,
    };
    let mut bytes = u32::try_from(payload.len()).ok()?.to_le_bytes().to_vec();
    bytes.extend([1, M::KIND as u8, 0, 0]);
    bytes.extend(seq.to_le_bytes());
    bytes.extend(payload);
    let (frames, _) = receive(side, &bytes, usize::MAX);
    frames.first()?.read().ok()
}

/// A `release.json` whose signature is right.
pub fn release(data: &[u8]) {
    let Ok(release) = parse_release(data) else {
        return;
    };
    let text = serde_json::to_vec(&release).expect("a release can be written");
    assert_eq!(parse_release(&text), Ok(release));
}

/// A package, and the table of files in it.
pub fn package(data: &[u8]) {
    if let Ok(package) = Package::parse(data.to_vec()) {
        let _ = package.signed();
    }
    let Ok(payload) = Payload::parse(data) else {
        return;
    };
    let files = payload.files();
    assert!(files.len() <= MAX_FILES);
    assert!(files.iter().map(|file| file.bytes.len()).sum::<usize>() <= data.len());
    let names: HashSet<_> = files.iter().map(|file| file.name).collect();
    assert_eq!(names.len(), files.len());
    for name in names {
        let usual = |c| matches!(c, 'a'..='z' | '0'..='9' | '-' | '_' | '.');
        assert!((1..=64).contains(&name.len()) && name.chars().all(usual));
        assert!(name.starts_with(|c: char| c.is_ascii_lowercase()) && !name.ends_with('.'));
        let file = Path::new("folder").join(name);
        assert_eq!(file.parent(), Some(Path::new("folder")));
    }
}

/// The command line of the launcher, with a zero byte between two words.
pub fn launcher(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    Entry::of(text.split('\0'));
    // Windows puts this word first. Behind it nothing chooses another way.
    let by_windows = Entry::of([arg::IFEO].into_iter().chain(text.split('\0')));
    assert!(matches!(by_windows, Entry::Ifeo | Entry::SelfTest(_)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::catch_unwind;

    fn corpus(target: &str) -> Vec<Vec<u8>> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus");
        let files = folder.join(target).read_dir().unwrap();
        files
            .map(|file| std::fs::read(file.unwrap().path()).unwrap())
            .collect()
    }

    /// A target that refuses everything in its corpus would never find a mistake.
    #[test]
    fn the_corpus_still_has_real_messages() {
        let requests = corpus("request");
        assert!(requests.iter().any(|data| read::<Request>(data).is_some()));
        assert!(
            requests
                .iter()
                .any(|data| read::<AppRequest>(data).is_some())
        );
        let replies = corpus("reply");
        assert!(replies.iter().any(|data| read::<Reply>(data).is_some()));
        assert!(replies.iter().any(|data| read::<Event>(data).is_some()));
        assert!(replies.iter().any(|data| read::<AppReply>(data).is_some()));
        for side in [Side::Server, Side::Client] {
            let frames = |data: &Vec<u8>| receive(side, data, usize::MAX).0.len();
            assert!(corpus("frame").iter().any(|data| frames(data) > 1));
        }
    }

    /// That finds no deep mistake, but it shows without `cargo fuzz` that the targets are right.
    #[test]
    fn every_target_passes_with_its_corpus_and_broken_copies_of_it() {
        let targets = [
            ("frame", frame as fn(&[u8])),
            ("request", request),
            ("reply", reply),
            ("release", release),
            ("package", package),
            ("launcher", launcher),
        ];
        for (name, target) in targets {
            let try_out = |input: &[u8]| {
                let passed = catch_unwind(|| target(input)).is_ok();
                assert!(passed, "{name}: {input:02x?}");
            };
            for seed in corpus(name) {
                try_out(&seed);
                try_out(&seed.repeat(2));
                for place in 0..seed.len() {
                    try_out(&seed[..place]);
                    for byte in [0, 1, 0x7f, 0x80, 0xff] {
                        let mut broken = seed.clone();
                        broken[place] = byte;
                        try_out(&broken);
                    }
                }
            }
        }
    }
}
