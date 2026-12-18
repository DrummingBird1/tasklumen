//! Names and folders, compared the way Windows does it.

/// Windows ignores case in names.
pub(crate) fn same_name(one: &str, other: &str) -> bool {
    let lower = |text: &str| {
        text.chars()
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    one.eq_ignore_ascii_case(other)
        || (!(one.is_ascii() && other.is_ascii()) && lower(one) == lower(other))
}

/// The folder of a file. Of a file at the top of a drive it is only `C:`.
pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once(['\\', '/'])
        .map_or("", |(folder, _)| folder)
}

/// Where the file lies below this folder, at any depth. `None` if it does not.
pub(crate) fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(['\\', '/']);
    let mut ends = path.match_indices(['\\', '/']);
    let (end, _) = ends.find(|(end, _)| *end > 0 && same_name(&path[..*end], folder))?;
    Some(&path[end + 1..])
}

pub(crate) fn is_inside(path: &str, folder: &str) -> bool {
    below(path, folder).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_not_the_one_with_a_longer_name() {
        let path = r"C:\Program Files\Contoso\bin\app.exe";
        assert_eq!(folder_of(path), r"C:\Program Files\Contoso\bin");
        assert_eq!(
            below(path, r"c:\PROGRAM FILES\contoso\"),
            Some(r"bin\app.exe")
        );
        assert!(is_inside(path, "C:"));
        for other in [r"C:\Program Files\Con", r"C:\Program", path, "", r"\"] {
            assert!(!is_inside(path, other), "{other}");
        }
        assert_eq!(folder_of(r"C:\app.exe"), "C:");
        assert_eq!(folder_of("app.exe"), "");
    }

    #[test]
    fn letters_of_every_language_have_two_cases() {
        assert!(same_name("Überwachung.EXE", "überwachung.exe"));
        assert!(!same_name("Überwachung.exe", "Uberwachung.exe"));
        assert!(is_inside(r"C:\ÄPFEL\a.exe", r"c:\äpfel"));
    }
}
