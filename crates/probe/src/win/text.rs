//! Text and folders of Windows.

use std::sync::LazyLock;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};

/// Text for a call into Windows, with a zero at the end.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text from Windows, up to the first zero. Names can hold halves of characters; they become a
/// replacement character.
pub(crate) fn text(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied().take_while(|unit| *unit != 0))
        .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// The folder of the system programs, such as `C:\Windows\System32`.
pub(crate) fn system_folder() -> &'static str {
    static FOLDER: LazyLock<String> = LazyLock::new(|| {
        // SAFETY: Windows writes no more than the buffer holds.
        folder(|buffer| unsafe { GetSystemDirectoryW(Some(buffer)) })
    });
    &FOLDER
}

/// The folder of Windows, such as `C:\Windows`. It is the same for every user.
pub(crate) fn windows_folder() -> &'static str {
    static FOLDER: LazyLock<String> = LazyLock::new(|| {
        // SAFETY: Windows writes no more than the buffer holds.
        folder(|buffer| unsafe { GetSystemWindowsDirectoryW(Some(buffer)) })
    });
    &FOLDER
}

/// Both folders are short: setup allows no long path for Windows. If the buffer were too small,
/// nothing would be written, and the result would be empty.
fn folder(read: impl Fn(&mut [u16]) -> u32) -> String {
    let mut buffer = [0; 260];
    read(&mut buffer);
    text(&buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn text_survives_the_way_to_windows_and_back() {
        for example in ["", "notepad.exe", "\u{5d0}\u{5d1} \u{1F600}"] {
            assert_eq!(text(&wide(example)), example);
        }
        // The buffer can hold older text behind the end.
        assert_eq!(text(&[65, 0, 66]), "A");
        assert_eq!(text(&[65, 0xD800, 66]), "A\u{FFFD}B");
    }

    #[test]
    fn the_folders_of_windows_exist() {
        assert!(Path::new(system_folder()).join("kernel32.dll").is_file());
        assert!(Path::new(windows_folder()).join("explorer.exe").is_file());
        assert!(!system_folder().ends_with('\\'));
    }
}
