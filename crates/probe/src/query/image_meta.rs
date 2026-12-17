//! What a program file says about itself.

use super::path_filter::LocalPath;
use crate::late::query::VersionInfo;
use std::sync::Arc;
use tasklumen_core::model::Why;

/// Anybody can write anything there, so it is never proof of who made the program. `None`: the file
/// says nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImageMeta {
    pub(crate) company: Option<Arc<str>>,
    pub(crate) description: Option<Arc<str>>,
    pub(crate) product: Option<Arc<str>>,
    pub(crate) version: Option<Arc<str>>,
}

pub(crate) fn read(path: &LocalPath) -> Result<ImageMeta, Why> {
    /// Some programs do not say in which language their texts are: English, in two ways of writing.
    const USUAL: [(u16, u16); 3] = [(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)];
    let Some(info) = VersionInfo::of(path.as_str())? else {
        return Ok(ImageMeta::default());
    };
    let mut languages = info.languages();
    languages.truncate(8);
    languages.extend(USUAL);
    let words = |name| {
        let all = languages.iter();
        all.filter_map(|language| clean(&info.words(*language, name)?))
            .next()
    };
    Ok(ImageMeta {
        company: words("CompanyName"),
        description: words("FileDescription"),
        product: words("ProductName"),
        version: words("FileVersion"),
    })
}

/// One short line. Characters that nobody sees could turn the text around them.
fn clean(words: &str) -> Option<Arc<str>> {
    const LONGEST: usize = 200;
    let is_hidden = |letter: &char| {
        letter.is_control()
            || matches!(letter, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
    };
    let words = words.trim().chars().filter(|letter| !is_hidden(letter));
    let words: String = words.take(LONGEST).collect();
    let words = words.trim();
    (!words.is_empty()).then(|| words.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::system_folder;

    #[test]
    fn windows_programs_say_who_made_them() {
        let path = LocalPath::check(&format!(r"{}\taskmgr.exe", system_folder())).unwrap();
        let meta = read(&path).unwrap();
        assert_eq!(meta.company.as_deref(), Some("Microsoft Corporation"));
        assert!(meta.description.is_some() && meta.product.is_some());
        assert!(meta.version.unwrap().starts_with("10."));
    }

    #[test]
    fn a_file_without_texts_says_nothing() {
        let hosts = format!(r"{}\drivers\etc\hosts", system_folder());
        let path = LocalPath::check(&hosts).unwrap();
        // Windows calls it no program, or says that it has no such part.
        assert!(read(&path).is_ok_and(|meta| meta == ImageMeta::default()) || read(&path).is_err());
    }

    #[test]
    fn hidden_characters_are_left_out() {
        assert_eq!(
            clean(" \u{202E}exe.\u{200F}a\r\nb ").as_deref(),
            Some("exe.ab")
        );
        assert_eq!(clean("\u{200B} \0"), None);
        assert_eq!(clean(&"x".repeat(500)).unwrap().len(), 200);
    }
}
