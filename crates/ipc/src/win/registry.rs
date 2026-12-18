//! The registry, behind a trait, so that a test can use something else. The names of our keys and
//! values are in [`crate::names::registry`].

use super::error::{Context, Result, WinError};
use super::sid::Sid;
use super::wide::{Wide, from_units};
use std::fmt;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATATYPE, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS,
    ERROR_SUCCESS,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_CREATE_SUB_KEY,
    KEY_ENUMERATE_SUB_KEYS, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    REG_BINARY, REG_CREATE_KEY_DISPOSITION, REG_CREATED_NEW_KEY, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_OPTION_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegDeleteValueW, RegEnumKeyExW, RegEnumValueW,
    RegFlushKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::{PCWSTR, PWSTR};

/// No value of ours or of another tool that we keep is longer.
pub const MAX_VALUE: usize = 64 * 1024;

/// Keys are paths without a root, such as `SOFTWARE\Tasklumen`. Upper and lower case mean the same.
pub trait Registry {
    /// `None`: the value or its key does not exist.
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>>;

    /// Creates or replaces a value. The key must exist.
    fn write(&self, key: &str, name: &str, value: &Value) -> Result<()>;

    /// No error if the value or its key does not exist.
    fn delete(&self, key: &str, name: &str) -> Result<()>;

    /// Creates a key and those above it. Returns whether it is new.
    fn create_key(&self, key: &str, lasting: Lasting) -> Result<bool>;

    /// Deletes a key that has neither keys nor values. Returns whether it is gone, also if it did
    /// not exist.
    fn delete_empty_key(&self, key: &str) -> Result<bool>;

    /// The names of the keys directly below. None if the key does not exist.
    fn keys(&self, key: &str) -> Result<Vec<String>>;

    /// The names of the values. The nameless one is "".
    fn values(&self, key: &str) -> Result<Vec<String>>;

    /// Returns when everything that was changed until now, in the file of Windows to which this key
    /// belongs, is on the disk. Without it a power cut may undo the last seconds, but it never
    /// keeps a change and loses an earlier one.
    fn flush(&self, key: &str) -> Result<()>;

    /// `None`: the value does not exist. One that is no text is an error.
    fn text(&self, key: &str, name: &str) -> Result<Option<String>> {
        self.read(key, name)?
            .map(|value| value.as_text().ok_or_else(wrong_kind))
            .transpose()
    }

    /// `None`: the value does not exist. One that is no number is an error.
    fn number(&self, key: &str, name: &str) -> Result<Option<u32>> {
        self.read(key, name)?
            .map(|value| value.as_number().ok_or_else(wrong_kind))
            .transpose()
    }
}

fn wrong_kind() -> WinError {
    WinError::new("understand a value of the registry", ERROR_INVALID_DATATYPE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasting {
    Always,
    /// Windows calls it volatile.
    UntilRestart,
}

/// With its kind and byte for byte, so that the value of another tool can be put back exactly.
#[derive(Clone, PartialEq, Eq)]
pub struct Value {
    /// `REG_SZ` and so on.
    pub kind: u32,
    pub data: Vec<u8>,
}

impl Value {
    /// A text must not contain a 0.
    pub fn from_text(text: &str) -> Self {
        Self {
            kind: REG_SZ.0,
            data: text
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }

    pub fn from_number(number: u32) -> Self {
        Self {
            kind: REG_DWORD.0,
            data: number.to_le_bytes().to_vec(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            kind: REG_BINARY.0,
            data: bytes.to_vec(),
        }
    }

    /// Only of the kind `REG_SZ`, and only if every reader sees the same: valid, and with zeros at
    /// the end alone. Anybody can write something else.
    pub fn as_text(&self) -> Option<String> {
        let (pairs, []) = self.data.as_chunks::<2>() else {
            return None;
        };
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        let text = String::from_utf16(&units).ok()?;
        let text = text.trim_end_matches('\0');
        (self.kind == REG_SZ.0 && !text.contains('\0')).then(|| text.to_owned())
    }

    /// Only of the kind `REG_DWORD`.
    pub fn as_number(&self) -> Option<u32> {
        let bytes = self.data.as_slice().try_into().ok()?;
        (self.kind == REG_DWORD.0).then(|| u32::from_le_bytes(bytes))
    }

    /// Only of the kind `REG_BINARY`.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        (self.kind == REG_BINARY.0).then_some(&self.data)
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(text) = self.as_text() {
            write!(f, "{text:?}")
        } else if let Some(number) = self.as_number() {
            write!(f, "{number}")
        } else {
            write!(f, "kind {} {:02x?}", self.kind, self.data)
        }
    }
}

/// A part of the registry of this PC.
#[derive(Clone, Debug)]
pub struct Hive {
    root: Root,
    /// Before every key, with a backslash at the end.
    above: String,
    view: REG_SAM_FLAGS,
}

#[derive(Clone, Copy, Debug)]
enum Root {
    Machine,
    CurrentUser,
    Users,
}

impl Hive {
    /// The settings of the PC, as 64-bit programs see them.
    pub fn machine() -> Self {
        Self::new(Root::Machine, String::new())
    }

    /// The same as 32-bit programs see it. Only to check what they get.
    pub fn machine_32() -> Self {
        Self {
            view: KEY_WOW64_32KEY,
            ..Self::machine()
        }
    }

    /// The settings of the user of this process. With administrator rights that may be another
    /// account than the one that is signed in: see [`Hive::user`].
    pub fn current_user() -> Self {
        Self::new(Root::CurrentUser, String::new())
    }

    /// The settings of a user who is signed in.
    pub fn user(user: &Sid) -> Self {
        Self::new(Root::Users, format!("{user}\\"))
    }

    fn new(root: Root, above: String) -> Self {
        Self {
            root,
            above,
            view: KEY_WOW64_64KEY,
        }
    }

    /// Only the keys below this one, for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn below(self, key: &str) -> Self {
        Self {
            above: format!("{}{key}", self.above),
            ..self
        }
    }

    fn root(&self) -> HKEY {
        match self.root {
            Root::Machine => HKEY_LOCAL_MACHINE,
            Root::CurrentUser => HKEY_CURRENT_USER,
            Root::Users => HKEY_USERS,
        }
    }

    fn path(&self, key: &str) -> Result<Wide> {
        Wide::new(format!("{}{key}", self.above))
    }

    /// `None`: it does not exist.
    fn open(&self, key: &str, rights: REG_SAM_FLAGS, what: &'static str) -> Result<Option<Key>> {
        let path = self.path(key)?;
        let mut opened = HKEY::default();
        // SAFETY: the path ends with a 0, and `opened` outlives the call.
        let result = unsafe {
            RegOpenKeyExW(
                self.root(),
                path.pcwstr(),
                None,
                rights | self.view,
                &raw mut opened,
            )
        };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        result.context(what)?;
        Ok(Some(Key(opened)))
    }
}

/// A key that we have opened.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is ours alone and is closed only here.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Registry for Hive {
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>> {
        let what = "read from the registry";
        let Some(key) = self.open(key, KEY_QUERY_VALUE, what)? else {
            return Ok(None);
        };
        let name = Wide::new(name)?;
        // The size may change between two calls. The second size is enough for everything that we
        // accept.
        for size in [1024, MAX_VALUE] {
            let mut data = vec![0_u8; size];
            let mut length = size as u32;
            let mut kind = REG_VALUE_TYPE::default();
            // SAFETY: the key is open, the name ends with a 0, the two results outlive the call,
            // and Windows may write as many bytes as `data` has.
            let result = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.pcwstr(),
                    None,
                    Some(&raw mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&raw mut length),
                )
            };
            match result {
                ERROR_FILE_NOT_FOUND => return Ok(None),
                ERROR_MORE_DATA => {}
                _ => {
                    result.context(what)?;
                    data.truncate(length as usize);
                    return Ok(Some(Value { kind: kind.0, data }));
                }
            }
        }
        Err(WinError::new(what, ERROR_MORE_DATA))
    }

    fn write(&self, key: &str, name: &str, value: &Value) -> Result<()> {
        let what = "write to the registry";
        let key = self.open(key, KEY_SET_VALUE, what)?;
        let key = key.ok_or(WinError::new(what, ERROR_FILE_NOT_FOUND))?;
        let name = Wide::new(name)?;
        // SAFETY: the key is open, the name ends with a 0, and the call only reads the data.
        unsafe {
            RegSetValueExW(
                key.0,
                name.pcwstr(),
                None,
                REG_VALUE_TYPE(value.kind),
                Some(&value.data),
            )
        }
        .context(what)
    }

    fn delete(&self, key: &str, name: &str) -> Result<()> {
        let what = "delete from the registry";
        let Some(key) = self.open(key, KEY_SET_VALUE, what)? else {
            return Ok(());
        };
        let name = Wide::new(name)?;
        // SAFETY: the key is open, and the name ends with a 0.
        match unsafe { RegDeleteValueW(key.0, name.pcwstr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            result => result.context(what),
        }
    }

    fn create_key(&self, key: &str, lasting: Lasting) -> Result<bool> {
        let path = self.path(key)?;
        let options = match lasting {
            Lasting::Always => REG_OPTION_NON_VOLATILE,
            Lasting::UntilRestart => REG_OPTION_VOLATILE,
        };
        let mut created = HKEY::default();
        let mut found = REG_CREATE_KEY_DISPOSITION::default();
        // SAFETY: the path ends with a 0, and the two results outlive the call.
        unsafe {
            RegCreateKeyExW(
                self.root(),
                path.pcwstr(),
                None,
                PCWSTR::null(),
                options,
                KEY_CREATE_SUB_KEY | self.view,
                None,
                &raw mut created,
                Some(&raw mut found),
            )
        }
        .context("create a key of the registry")?;
        drop(Key(created));
        Ok(found == REG_CREATED_NEW_KEY)
    }

    fn delete_empty_key(&self, key: &str) -> Result<bool> {
        // Windows would also delete one with values.
        if !self.keys(key)?.is_empty() || !self.values(key)?.is_empty() {
            return Ok(false);
        }
        let path = self.path(key)?;
        // SAFETY: the path ends with a 0.
        match unsafe { RegDeleteKeyExW(self.root(), path.pcwstr(), self.view.0, None) } {
            ERROR_FILE_NOT_FOUND => Ok(true),
            result => result
                .context("delete a key of the registry")
                .map(|()| true),
        }
    }

    fn keys(&self, key: &str) -> Result<Vec<String>> {
        let what = "list the keys of the registry";
        let Some(key) = self.open(key, KEY_ENUMERATE_SUB_KEYS, what)? else {
            return Ok(Vec::new());
        };
        list(what, |index, name, length| {
            // SAFETY: the key is open, and Windows may write as many characters as `length` says.
            unsafe { RegEnumKeyExW(key.0, index, Some(name), length, None, None, None, None) }
        })
    }

    fn values(&self, key: &str) -> Result<Vec<String>> {
        let what = "list the values of the registry";
        let Some(key) = self.open(key, KEY_QUERY_VALUE, what)? else {
            return Ok(Vec::new());
        };
        list(what, |index, name, length| {
            // SAFETY: the key is open, and Windows may write as many characters as `length` says.
            unsafe { RegEnumValueW(key.0, index, Some(name), length, None, None, None, None) }
        })
    }

    fn flush(&self, key: &str) -> Result<()> {
        let what = "save the registry";
        let key = self.open(key, KEY_QUERY_VALUE, what)?;
        let key = key.ok_or(WinError::new(what, ERROR_FILE_NOT_FOUND))?;
        // SAFETY: the key is open.
        unsafe { RegFlushKey(key.0) }.context(what)
    }
}

/// Calls `next` with 0, 1, 2 and so on until Windows has no more names.
fn list(
    what: &'static str,
    next: impl Fn(u32, PWSTR, *mut u32) -> windows::Win32::Foundation::WIN32_ERROR,
) -> Result<Vec<String>> {
    // The longest name of a value, with a 0 at the end. Names of keys are shorter.
    let mut name = vec![0_u16; 16_384];
    let mut names = Vec::new();
    for index in 0.. {
        let mut length = name.len() as u32;
        match next(index, PWSTR(name.as_mut_ptr()), &raw mut length) {
            ERROR_NO_MORE_ITEMS => break,
            result if result != ERROR_SUCCESS => return Err(WinError::new(what, result)),
            _ => names.push(from_units(&name).to_string_lossy().into_owned()),
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::testing::{FakeRegistry, TestHive};
    use crate::win::token::Token;

    const KEY: &str = r"A\b";

    /// What every registry must do, the real one and the one for tests.
    fn behaves(registry: &impl Registry) {
        let text = Value::from_text("שלום");
        // Nothing is there.
        assert_eq!(registry.read(KEY, "x"), Ok(None));
        assert_eq!(registry.delete(KEY, "x"), Ok(()));
        assert_eq!(registry.keys(KEY), Ok(vec![]));
        assert_eq!(registry.values(KEY), Ok(vec![]));
        assert_eq!(registry.delete_empty_key(KEY), Ok(true));
        let missing = registry.write(KEY, "x", &text).unwrap_err();
        assert!(missing.is(ERROR_FILE_NOT_FOUND));
        assert!(registry.flush(KEY).unwrap_err().is(ERROR_FILE_NOT_FOUND));

        // Names count without upper and lower case.
        assert_eq!(registry.create_key(KEY, Lasting::Always), Ok(true));
        assert_eq!(registry.create_key(r"a\B", Lasting::Always), Ok(false));
        assert_eq!(registry.keys("A"), Ok(vec!["b".to_owned()]));
        registry.write(KEY, "Name", &text).unwrap();
        assert_eq!(registry.read(r"a\B", "nAME"), Ok(Some(text)));
        registry.write(KEY, "NAME", &Value::from_number(7)).unwrap();
        assert_eq!(registry.number(KEY, "Name"), Ok(Some(7)));
        assert_eq!(registry.values(KEY), Ok(vec!["Name".to_owned()]));
        assert!(
            registry
                .text(KEY, "Name")
                .unwrap_err()
                .is(ERROR_INVALID_DATATYPE)
        );

        // Whatever somebody has written there comes back as it was.
        for strange in [
            Value {
                kind: 0,
                data: vec![],
            },
            Value {
                kind: 1,
                data: vec![1],
            },
            Value {
                // With its zero: Windows Server adds one to a text without it, Windows 11 does not.
                kind: 2,
                data: b"%\0P\0%\0\0\0".to_vec(),
            },
            Value {
                kind: 77,
                data: vec![9; MAX_VALUE],
            },
        ] {
            registry.write(KEY, "", &strange).unwrap();
            assert_eq!(registry.read(KEY, ""), Ok(Some(strange)));
            assert!(registry.text(KEY, "").is_err());
        }
        let long = Value::from_bytes(&vec![9; MAX_VALUE + 1]);
        registry.write(KEY, "", &long).unwrap();
        assert!(registry.read(KEY, "").unwrap_err().is(ERROR_MORE_DATA));

        // Only an empty key goes.
        registry.flush(KEY).unwrap();
        assert_eq!(registry.delete_empty_key("A"), Ok(false));
        assert_eq!(registry.delete_empty_key(KEY), Ok(false));
        registry.delete(KEY, "").unwrap();
        registry.delete(KEY, "name").unwrap();
        assert_eq!(registry.delete_empty_key(KEY), Ok(true));
        assert_eq!(registry.delete_empty_key("A"), Ok(true));
        assert_eq!(registry.create_key("A", Lasting::UntilRestart), Ok(true));
        assert_eq!(registry.keys("A"), Ok(vec![]));
    }

    #[test]
    fn the_real_one_and_the_one_for_tests_do_the_same() {
        behaves(&*TestHive::new());
        behaves(&FakeRegistry::new());
    }

    #[test]
    fn a_text_means_the_same_for_every_reader() {
        let read = |kind, data: &[u8]| {
            let data = data.to_vec();
            Value { kind, data }.as_text()
        };
        assert_eq!(Value::from_text("ab").data, b"a\0b\0\0\0");
        assert_eq!(Value::from_text("ab").as_text().unwrap(), "ab");
        // Some programs forget the zero at the end, and some write two.
        assert_eq!(read(1, b"a\0").unwrap(), "a");
        assert_eq!(read(1, b"a\0\0\0\0\0").unwrap(), "a");
        assert_eq!(read(1, b"").unwrap(), "");
        // Something behind the first zero, half a character, and a kind with variables.
        assert_eq!(read(1, b"a\0\0\0b\0\0\0"), None);
        assert_eq!(read(1, b"a\0b"), None);
        assert_eq!(read(1, b"\0\xd8"), None);
        assert_eq!(read(2, b"a\0"), None);
    }

    #[test]
    fn the_settings_of_a_user_are_found_by_his_name() {
        let test = TestHive::new();
        test.create_key("A", Lasting::UntilRestart).unwrap();
        let user = Token::of_this_process().unwrap().facts().unwrap().user;
        let key = format!("{}A", test.path());
        assert_eq!(Hive::user(&user).delete_empty_key(&key), Ok(true));
        assert_eq!(test.keys(""), Ok(vec![]));
    }

    #[test]
    fn the_machine_has_two_views() {
        let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
        let folder = |hive: Hive| hive.text(key, "ProgramFilesDir").unwrap().unwrap();
        assert!(!folder(Hive::machine()).ends_with("(x86)"));
        assert!(folder(Hive::machine_32()).ends_with("(x86)"));
    }
}
