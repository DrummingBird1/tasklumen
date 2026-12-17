//! The versions of the tests and their files.

use tasklumen_ipc::names::file;
use tasklumen_ipc::version::AppVersion;
use tasklumen_update::order::Order;
use tasklumen_update::package::PackedFile;

/// This version needs one task and one right of its service more than the others.
pub(super) const BIGGER: &str = "2.0.0";

pub fn version(text: &str) -> AppVersion {
    AppVersion::new(text).unwrap()
}

/// Where the versions of the tests stand in the order of all releases.
pub fn order(text: &str) -> Order {
    let seq = if text == BIGGER { 7 } else { 5 };
    Order { epoch: 1, seq }
}

/// The files of a version. The text of each one says what it is.
#[derive(Clone)]
pub struct Package(Vec<(&'static str, String)>);

impl Package {
    pub fn new(version: &str) -> Self {
        let file = |name| (name, format!("{name} {version}"));
        Self(file::PROGRAMS.map(file).into())
    }

    /// One more file.
    pub fn and(mut self, name: &'static str) -> Self {
        self.0.push((name, format!("{name} and nothing else")));
        self
    }

    fn text(&mut self, name: &str) -> &mut String {
        let file = self.0.iter_mut().find(|(one, _)| *one == name);
        &mut file.unwrap().1
    }

    /// The programs of the test understand these words: `broken` does not even start, `mute` does
    /// not answer, `blind` shows no data.
    pub fn with_fault(mut self, name: &str, fault: &str) -> Self {
        let text = self.text(name);
        *text = format!("{text} {fault}");
        self
    }

    /// This file is the same in every version that says so.
    pub fn unchanged(mut self, name: &str) -> Self {
        *self.text(name) = format!("{name} as always");
        self
    }

    pub fn files(&self) -> Vec<PackedFile<'_>> {
        let files = self.0.iter().map(|(name, text)| PackedFile {
            name,
            bytes: text.as_bytes(),
        });
        files.collect()
    }
}
