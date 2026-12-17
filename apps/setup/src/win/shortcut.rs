//! Our entry in the Start menu.

use std::fs::OpenOptions;
use std::mem::ManuallyDrop;
use std::path::Path;
use tasklumen_ipc::names::APP_USER_MODEL_ID;
use tasklumen_ipc::win::error::{Context, Result};
use tasklumen_ipc::win::handle::Com;
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, SHStrDupW, ShellLink};
use windows::core::Interface;

/// Writes the entry over an older one. It carries the identity of our windows, so that the taskbar
/// shows them where the user has pinned this. `words` must not need any quotes.
pub fn write(path: &Path, program: &Path, words: &[&str]) -> Result<()> {
    let what = "write the entry in the Start menu";
    let (file, program) = (Wide::new(path)?, Wide::new(program)?);
    let words = Wide::new(words.join(" "))?;
    let _com = Com::new()?;
    // SAFETY: COM runs on this thread longer than the object lives.
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.context(what)?;
    // SAFETY: both texts end with a 0 and outlive the calls.
    unsafe {
        link.SetPath(program.pcwstr()).context(what)?;
        link.SetArguments(words.pcwstr()).context(what)?;
    }
    let values: IPropertyStore = link.cast().context(what)?;
    let identity = text_value(APP_USER_MODEL_ID)?;
    // SAFETY: the name and the value outlive the calls, and the object copies them.
    unsafe {
        values
            .SetValue(&PKEY_AppUserModel_ID, &raw const identity)
            .context(what)?;
        values.Commit().context(what)?;
    }
    let link: IPersistFile = link.cast().context(what)?;
    // SAFETY: the path ends with a 0 and outlives the call.
    unsafe { link.Save(file.pcwstr(), true) }.context(what)?;
    // Setup says in its journal that it is there.
    let file = OpenOptions::new().write(true).open(path).context(what)?;
    file.sync_all().context(what)
}

/// The kind of text that this value must have. The conversion of the `windows` crate makes another
/// kind.
fn text_value(text: &str) -> Result<PROPVARIANT> {
    let text = Wide::new(text)?;
    // SAFETY: the text ends with a 0.
    let copy = unsafe { SHStrDupW(text.pcwstr()) }.context("copy a text")?;
    // When it is dropped, it frees the copy with `CoTaskMemFree`, as `SHStrDupW` wants it.
    Ok(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { pwszVal: copy },
            }),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tasklumen_ipc::win::folders::system32;
    use tasklumen_ipc::win::wide::from_units;
    use windows::Win32::System::Com::STGM_READ;

    fn read(path: &Path) -> (PathBuf, String, PROPVARIANT) {
        let file = Wide::new(path).unwrap();
        let (mut program, mut words) = ([0; 300], [0; 300]);
        // SAFETY: COM runs on this thread, and everything outlives the calls.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let saved: IPersistFile = link.cast().unwrap();
            saved.Load(file.pcwstr(), STGM_READ).unwrap();
            link.GetPath(&mut program, std::ptr::null_mut(), 0).unwrap();
            link.GetArguments(&mut words).unwrap();
            let values: IPropertyStore = link.cast().unwrap();
            let identity = values.GetValue(&PKEY_AppUserModel_ID).unwrap();
            let words = from_units(&words).into_string().unwrap();
            (from_units(&program).into(), words, identity)
        }
    }

    #[test]
    fn the_start_menu_finds_everything_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Tasklumen.lnk");
        let program = system32().unwrap().join("find.exe");
        write(&path, &system32().unwrap(), &[]).unwrap();
        write(&path, &program, &["--open", "--again"]).unwrap();
        let _com = Com::new().unwrap();
        let (found, words, identity) = read(&path);
        // Windows writes the names of its own folders in its own way.
        assert!(
            found.as_os_str().eq_ignore_ascii_case(&program),
            "{found:?}"
        );
        assert_eq!(words, "--open --again");
        assert_eq!(identity, text_value(APP_USER_MODEL_ID).unwrap());
        assert!(write(&folder.path().join(r"missing\a.lnk"), &program, &[]).is_err());
    }
}
