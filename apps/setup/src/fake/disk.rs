//! Files in memory, with the rules of Windows for files in use.

use super::{Clock, FakePc};
use crate::problem::Problem;
use crate::system::{Disk, Kind};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tasklumen_ipc::names::file;
use tasklumen_ipc::win::error::{Result, WinError};
use tasklumen_ipc::win::file::sha256_of;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_FILE_TOO_LARGE,
    ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, WIN32_ERROR,
};

pub struct Files {
    clock: Rc<Clock>,
    tree: RefCell<Tree>,
    /// Every state since the last one that is surely on the disk, the present one included, each
    /// with the number of [`Clock::saves`] at that time. When Windows saves the registry, all
    /// earlier changes of names are on the disk too, because NTFS writes them down in their order.
    unsaved: RefCell<Vec<(usize, Tree)>>,
    /// Programs run from these files, by their number.
    running: RefCell<BTreeSet<u64>>,
    /// Somebody has these files open and does not let anybody rename them, for this time.
    held: RefCell<BTreeMap<u64, Duration>>,
    /// Somebody opens the next file that comes to this place.
    held_next: RefCell<Option<(PathBuf, Duration)>>,
}

#[derive(Clone, Default, PartialEq)]
struct Tree {
    nodes: BTreeMap<PathBuf, Node>,
    /// What Windows does at its next start.
    later: Vec<(PathBuf, Option<PathBuf>)>,
    next: u64,
}

#[derive(Clone, PartialEq)]
enum Node {
    Folder,
    Link,
    /// It keeps its number when it gets another name.
    File(u64, String),
}

fn error<T>(code: WIN32_ERROR) -> Result<T> {
    Err(WinError::new("the disk of the test", code))
}

impl Files {
    pub fn new(clock: Rc<Clock>) -> Self {
        Self::of(clock, Tree::default())
    }

    fn of(clock: Rc<Clock>, tree: Tree) -> Self {
        Self {
            unsaved: RefCell::new(vec![(clock.saves.get(), tree.clone())]),
            clock,
            tree: RefCell::new(tree),
            running: RefCell::default(),
            held: RefCell::default(),
            held_next: RefCell::default(),
        }
    }

    pub fn with_clock(self, clock: Rc<Clock>) -> Self {
        let copy = Self::of(clock, self.tree.into_inner());
        copy.running.replace(self.running.into_inner());
        copy.held.replace(self.held.into_inner());
        copy
    }

    /// Programs go on while setup ends.
    pub fn copy(&self) -> Self {
        let copy = Self::of(Rc::clone(&self.clock), self.tree.borrow().clone());
        copy.running.replace(self.running.borrow().clone());
        copy.held.replace(self.held.borrow().clone());
        copy
    }

    pub fn after_power_cut(&self) -> Vec<Self> {
        let unsaved = self.unsaved.borrow();
        let saves = self.clock.saves.get();
        // The last state before the registry was saved, and all later ones.
        let first = unsaved
            .iter()
            .rposition(|(before, _)| *before < saves)
            .unwrap_or(0);
        let mut trees: Vec<Tree> = unsaved[first..]
            .iter()
            .map(|(_, tree)| tree.clone())
            .collect();
        for tree in &mut trees {
            tree.start_windows();
        }
        trees.dedup();
        trees
            .into_iter()
            .map(|tree| Self::of(Rc::clone(&self.clock), tree))
            .collect()
    }

    /// The content of every file after the next start of Windows.
    pub fn after_restart(&self) -> BTreeMap<String, String> {
        let mut tree = self.tree.borrow().clone();
        tree.start_windows();
        let text = |node| match node {
            Node::Folder => "a folder".to_owned(),
            Node::Link => "a link".to_owned(),
            Node::File(_, text) => text,
        };
        let nodes = tree.nodes.into_iter();
        nodes
            .map(|(path, node)| (path.display().to_string(), text(node)))
            .collect()
    }

    /// The folder and the lock, as every setup creates them at its start.
    pub fn open(&self, folder: &Path) {
        let mut tree = self.tree.borrow_mut();
        tree.nodes.entry(folder.to_owned()).or_insert(Node::Folder);
        let lock = folder.join(file::LOCK);
        tree.nodes
            .entry(lock)
            .or_insert(Node::File(0, String::new()));
        self.unsaved
            .replace(vec![(self.clock.saves.get(), tree.clone())]);
    }

    pub fn remove_lock(&self, path: &Path) -> Result<()> {
        self.change(false, |tree| {
            tree.nodes.remove(path);
            Ok(())
        })
    }

    pub fn text(&self, path: &Path) -> Option<String> {
        match self.tree.borrow().nodes.get(path) {
            Some(Node::File(_, text)) => Some(text.clone()),
            _ => None,
        }
    }

    /// Somebody else puts something there.
    pub fn put(&self, path: &Path, text: &str) {
        let mut tree = self.tree.borrow_mut();
        let number = tree.number();
        tree.nodes
            .insert(path.to_owned(), Node::File(number, text.to_owned()));
        self.unsaved
            .replace(vec![(self.clock.saves.get(), tree.clone())]);
    }

    pub fn put_link(&self, path: &Path) {
        self.tree
            .borrow_mut()
            .nodes
            .insert(path.to_owned(), Node::Link);
    }

    pub fn delete(&self, path: &Path) {
        self.tree.borrow_mut().nodes.remove(path);
    }

    fn number(&self, path: &Path) -> Option<u64> {
        match self.tree.borrow().nodes.get(path) {
            Some(Node::File(number, _)) => Some(*number),
            _ => None,
        }
    }

    /// A program starts from this file. Returns the number of the file.
    pub fn start(&self, path: &Path) -> u64 {
        let number = self.number(path).expect("there is no such program");
        self.running.borrow_mut().insert(number);
        number
    }

    pub fn end(&self, path: &Path) {
        self.end_file(self.number(path));
    }

    pub fn end_file(&self, number: Option<u64>) {
        self.running.borrow_mut().retain(|one| Some(*one) != number);
    }

    pub fn hold(&self, path: &Path, time: Duration) {
        let number = self.number(path).expect("there is no such file");
        self.held.borrow_mut().insert(number, time);
    }

    pub fn hold_next(&self, path: &Path, time: Duration) {
        self.held_next.replace(Some((path.to_owned(), time)));
    }

    /// A file has come to this place.
    fn has_come(&self, path: &Path) {
        let next = self
            .held_next
            .borrow_mut()
            .take_if(|(wanted, _)| wanted == path);
        if let Some((path, time)) = next {
            self.hold(&path, time);
        }
    }

    pub fn pause(&self, time: Duration) {
        for left in self.held.borrow_mut().values_mut() {
            *left = left.saturating_sub(time);
        }
        self.held.borrow_mut().retain(|_, left| !left.is_zero());
    }

    fn is_running(&self, path: &Path) -> bool {
        self.number(path)
            .is_some_and(|number| self.running.borrow().contains(&number))
    }

    fn is_held(&self, path: &Path) -> bool {
        self.number(path)
            .is_some_and(|number| self.held.borrow().contains_key(&number))
    }

    /// `is_saved`: Windows returns only when it is on the disk.
    fn change<T>(&self, is_saved: bool, change: impl FnOnce(&mut Tree) -> Result<T>) -> Result<T> {
        self.clock.change()?;
        let mut tree = self.tree.borrow_mut();
        let result = change(&mut tree)?;
        let mut unsaved = self.unsaved.borrow_mut();
        if is_saved {
            unsaved.clear();
        }
        unsaved.push((self.clock.saves.get(), tree.clone()));
        Ok(result)
    }
}

impl Tree {
    fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn start_windows(&mut self) {
        for (from, to) in std::mem::take(&mut self.later) {
            match (self.nodes.get(&from).cloned(), to) {
                (Some(file @ Node::File(..)), Some(to)) => {
                    self.nodes.remove(&from);
                    self.nodes.insert(to, file);
                }
                (Some(Node::Folder), None) if !self.is_empty(&from) => {}
                (Some(_), None) => _ = self.nodes.remove(&from),
                _ => {}
            }
        }
    }

    fn is_empty(&self, folder: &Path) -> bool {
        !self.nodes.keys().any(|path| path.parent() == Some(folder))
    }

    fn create(&mut self, path: &Path, node: Node) -> Result<()> {
        let parent = path.parent().unwrap();
        if self.nodes.contains_key(path) {
            return error(ERROR_ALREADY_EXISTS);
        }
        match self.nodes.get(parent) {
            Some(Node::Folder) => {}
            Some(_) => panic!("{} leads through a link", path.display()),
            // The folder above ours belongs to Windows.
            None if parent.ends_with("Program Files") => {}
            None => return error(ERROR_PATH_NOT_FOUND),
        }
        self.nodes.insert(path.to_owned(), node);
        Ok(())
    }
}

/// Every change below passes here.
impl FakePc {
    fn change_file<T>(
        &self,
        path: &Path,
        is_saved: bool,
        change: impl FnOnce(&mut Tree) -> Result<T>,
    ) -> Result<T> {
        self.check_old_files(path);
        let result = self.files.change(is_saved, change)?;
        self.check_guard();
        Ok(result)
    }
}

impl Disk for FakePc {
    fn kind(&self, path: &Path) -> Result<Kind> {
        self.files.clock.look()?;
        Ok(match self.files.tree.borrow().nodes.get(path) {
            None => Kind::Nothing,
            Some(Node::Folder) => Kind::Folder,
            Some(Node::File(..)) => Kind::File,
            Some(Node::Link) => Kind::Other,
        })
    }

    fn create_folder(&self, path: &Path) -> std::result::Result<(), Problem> {
        match self.kind(path)? {
            Kind::Nothing => {
                Ok(self.change_file(path, false, |tree| tree.create(path, Node::Folder))?)
            }
            Kind::Folder => Ok(()),
            Kind::File | Kind::Other => Err(Problem::NotOurs(path.to_owned())),
        }
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        // The file is there before all of it is.
        self.change_file(path, false, |tree| {
            let number = tree.number();
            tree.create(path, Node::File(number, "half a file".to_owned()))
        })?;
        self.change_file(path, true, |tree| {
            let Some(Node::File(_, text)) = tree.nodes.get_mut(path) else {
                return error(ERROR_FILE_NOT_FOUND);
            };
            *text = String::from_utf8(bytes.to_vec()).unwrap();
            Ok(())
        })
    }

    fn read(&self, path: &Path, most: u64) -> Result<Vec<u8>> {
        self.files.clock.look()?;
        match self.files.text(path) {
            None => error(ERROR_FILE_NOT_FOUND),
            Some(text) if text.len() as u64 > most => error(ERROR_FILE_TOO_LARGE),
            Some(text) => Ok(text.into_bytes()),
        }
    }

    fn sha256(&self, path: &Path) -> Result<Option<[u8; 32]>> {
        self.files.clock.look()?;
        self.files
            .text(path)
            .map(|text| sha256_of(text.as_bytes()))
            .transpose()
    }

    fn replace(&self, from: &Path, to: &Path) -> Result<()> {
        if self.files.is_running(to) || self.files.is_held(to) {
            return error(ERROR_ACCESS_DENIED);
        }
        self.change_file(to, true, |tree| {
            let Some(file) = tree.nodes.remove(from) else {
                return error(ERROR_FILE_NOT_FOUND);
            };
            tree.nodes.insert(to.to_owned(), file);
            Ok(())
        })?;
        self.files.has_come(to);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        if self.files.is_held(from) {
            return error(ERROR_SHARING_VIOLATION);
        }
        self.change_file(from, true, |tree| {
            if tree.nodes.contains_key(to) {
                return error(ERROR_ALREADY_EXISTS);
            }
            let Some(file) = tree.nodes.remove(from) else {
                return error(ERROR_FILE_NOT_FOUND);
            };
            tree.nodes.insert(to.to_owned(), file);
            Ok(())
        })
    }

    fn remove(&self, path: &Path) -> Result<()> {
        match self.kind(path)? {
            Kind::Nothing => return Ok(()),
            Kind::Folder => return error(ERROR_ACCESS_DENIED),
            Kind::File | Kind::Other => {}
        }
        if self.files.is_running(path) || self.files.is_held(path) {
            return error(ERROR_ACCESS_DENIED);
        }
        self.change_file(path, false, |tree| {
            tree.nodes.remove(path);
            Ok(())
        })
    }

    fn remove_folder(&self, path: &Path) -> Result<bool> {
        match self.kind(path)? {
            Kind::Nothing => return Ok(true),
            Kind::Folder => {}
            kind => panic!("{} is {kind:?}", path.display()),
        }
        if !self.files.tree.borrow().is_empty(path) {
            return Ok(false);
        }
        self.change_file(path, false, |tree| {
            tree.nodes.remove(path);
            Ok(true)
        })
    }

    fn at_restart(&self, from: &Path, to: Option<&Path>) -> Result<()> {
        self.files.change(true, |tree| {
            assert!(
                tree.nodes.contains_key(from),
                "{} is not there",
                from.display()
            );
            tree.later.push((from.to_owned(), to.map(Path::to_owned)));
            Ok(())
        })
    }

    fn is_in_use(&self, path: &Path) -> Result<bool> {
        self.files.clock.look()?;
        Ok(self.files.is_running(path))
    }

    fn folders(&self, path: &Path) -> Result<Vec<String>> {
        self.files.clock.look()?;
        let tree = self.files.tree.borrow();
        let names = tree
            .nodes
            .iter()
            .filter(|(one, node)| one.parent() == Some(path) && **node == Node::Folder);
        Ok(names
            .map(|(one, _)| one.file_name().unwrap().to_str().unwrap().to_owned())
            .collect())
    }
}
