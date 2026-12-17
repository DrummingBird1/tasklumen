//! What Windows starts when somebody signs in, where it is not written in the registry.

use super::{ComMemory, OrWhy, text, wide};
use tasklumen_core::model::Why;
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, VARIANT_BOOL},
        Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            TaskScheduler::{
                IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_ACTION_EXEC,
                TASK_TRIGGER_LOGON, TaskScheduler,
            },
            Variant::VARIANT,
        },
        UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
    },
    core::{BSTR, GUID, Interface, PCWSTR, PWSTR, Result},
};

/// Where a link on the desktop or in the start menu leads to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shortcut {
    pub(crate) program: String,
    pub(crate) arguments: String,
}

/// Reads only the file with the link, and looks for nothing. Its path has to be checked before. The
/// thread has to have COM.
pub(crate) fn shortcut(path: &str) -> core::result::Result<Shortcut, Why> {
    let path = wide(path);
    let mut program = [0; 1024];
    let mut arguments = vec![0; 32 * 1024];
    let mut read = || -> Result<()> {
        // SAFETY: this is the class of a link, and the objects live as long as they are used. The
        // path ends with a zero. Windows writes no more than each buffer holds.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
            link.GetPath(&mut program, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            link.GetArguments(&mut arguments)
        }
    };
    read().or_why()?;
    Ok(Shortcut {
        program: text(&program),
        arguments: text(&arguments),
    })
}

/// A known folder of this user, such as the one for what starts by itself.
pub(crate) fn known_folder(folder: &GUID) -> core::result::Result<String, Why> {
    use crate::late::Function;
    use windows::{Win32::Foundation::HANDLE, core::HRESULT};
    type Find = unsafe extern "system" fn(*const GUID, u32, HANDLE, *mut PWSTR) -> HRESULT;
    // SAFETY: this is the type of the function.
    static FIND: Function<Find> = unsafe { Function::new("shell32.dll", c"SHGetKnownFolderPath") };
    let find = FIND.get()?;
    let mut path = PWSTR::null();
    // SAFETY: Windows reads the number of the folder and writes one address. The memory has to be
    // given back also after an error. The text ends with a zero.
    unsafe {
        let found = find(folder, 0, HANDLE::default(), &mut path);
        let memory = ComMemory::own(path.0);
        found.or_why()?;
        let memory = memory.ok_or(Why::SourceFailed)?;
        Ok(text(PCWSTR(memory.raw()).as_wide()))
    }
}

/// A task that Windows starts when somebody signs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) name: String,
    pub(crate) program: String,
    pub(crate) arguments: String,
    pub(crate) enabled: bool,
}

/// Those that this user may see, without the many that belong to Windows itself. The thread has to
/// have COM.
pub(crate) fn sign_in_tasks() -> core::result::Result<Vec<Task>, Why> {
    /// Folders in folders, without an end only after a mistake.
    const FOLDERS: usize = 500;
    let nothing = VARIANT::default();
    let root = || -> Result<ITaskFolder> {
        // SAFETY: this is the class of the service for tasks. The empty values mean this PC and
        // this user.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            service.Connect(&nothing, &nothing, &nothing, &nothing)?;
            service.GetFolder(&BSTR::from(r"\"))
        }
    };
    let mut folders = vec![root().or_why()?];
    let mut tasks = Vec::new();
    for _ in 0..FOLDERS {
        let Some(folder) = folders.pop() else { break };
        // Some folders may not be read. The others still can.
        folders.extend(inner_folders(&folder).unwrap_or_default());
        tasks.extend(tasks_in(&folder).unwrap_or_default());
    }
    Ok(tasks)
}

fn inner_folders(folder: &ITaskFolder) -> Result<Vec<ITaskFolder>> {
    // SAFETY: the objects live as long as the calls. The numbers begin with 1.
    unsafe {
        let all = folder.GetFolders(0)?;
        let one = |number: i32| {
            let folder = all.get_Item(&VARIANT::from(number)).ok()?;
            let of_windows = text(&folder.Path().ok()?);
            (!of_windows.eq_ignore_ascii_case(r"\Microsoft\Windows")).then_some(folder)
        };
        Ok((1..=all.Count()?).filter_map(one).collect())
    }
}

fn tasks_in(folder: &ITaskFolder) -> Result<Vec<Task>> {
    // SAFETY: as above.
    unsafe {
        let all = folder.GetTasks(0)?;
        let one = |number: i32| {
            let task = all.get_Item(&VARIANT::from(number)).ok()?;
            sign_in_task(&task).ok().flatten()
        };
        Ok((1..=all.Count()?).filter_map(one).collect())
    }
}

/// `None`: it starts at other times, or it starts no program.
fn sign_in_task(task: &IRegisteredTask) -> Result<Option<Task>> {
    // SAFETY: the objects live as long as the calls, and Windows writes one value for each of them.
    unsafe {
        let definition = task.Definition()?;
        let triggers = definition.Triggers()?;
        let mut count = 0;
        triggers.Count(&mut count)?;
        let at_sign_in = (1..=count).any(|number| {
            let Ok(trigger) = triggers.get_Item(number) else {
                return false;
            };
            let (mut kind, mut enabled) = (Default::default(), VARIANT_BOOL::default());
            trigger.Type(&mut kind).is_ok()
                && kind == TASK_TRIGGER_LOGON
                && trigger.Enabled(&mut enabled).is_ok()
                && enabled.as_bool()
        });
        if !at_sign_in {
            return Ok(None);
        }
        let actions = definition.Actions()?;
        actions.Count(&mut count)?;
        for number in 1..=count {
            let action = actions.get_Item(number)?;
            let mut kind = Default::default();
            action.Type(&mut kind)?;
            if kind != TASK_ACTION_EXEC {
                continue;
            }
            let action: IExecAction = action.cast()?;
            let [mut program, mut arguments] = [BSTR::new(), BSTR::new()];
            action.Path(&mut program)?;
            action.Arguments(&mut arguments)?;
            return Ok(Some(Task {
                name: text(&task.Name()?),
                program: text(&program),
                arguments: text(&arguments),
                enabled: task.Enabled()?.as_bool(),
            }));
        }
        Ok(None)
    }
}

/// Where the package with this name lies. `None`: this user does not have it.
pub(crate) fn package_folder(family: &str) -> Option<String> {
    let family = wide(family);
    let family = PCWSTR(family.as_ptr());
    let [mut count, mut length] = [0; 2];
    // SAFETY: the name ends with a zero, and Windows writes two numbers.
    let asked = unsafe { GetPackagesByPackageFamily(family, &mut count, None, &mut length, None) };
    if asked != ERROR_INSUFFICIENT_BUFFER || count > 64 || length > 1 << 16 {
        return None;
    }
    let mut names = vec![PWSTR::null(); count as usize];
    let mut room = vec![0_u16; length as usize];
    // SAFETY: there is room for `count` addresses and for `length` units of text.
    let asked = unsafe {
        GetPackagesByPackageFamily(
            family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut length,
            Some(PWSTR(room.as_mut_ptr())),
        )
    };
    asked.ok().ok()?;
    // The texts begin with the first name.
    let name = wide(&text(&room));
    let mut path = vec![0_u16; 32 * 1024];
    let mut length = path.len() as u32;
    // SAFETY: the name ends with a zero. Windows writes no more than `length` units, which are in
    // the room.
    let asked = unsafe {
        GetPackagePathByFullName(
            PCWSTR(name.as_ptr()),
            &mut length,
            Some(PWSTR(path.as_mut_ptr())),
        )
    };
    asked.ok().ok()?;
    Some(text(&path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::Apartment;
    use std::fs;
    use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};

    #[test]
    fn a_link_is_read_and_not_followed() {
        let _com = Apartment::enter().unwrap();
        let name = format!("tasklumen-{}.lnk", std::process::id());
        let path = std::env::temp_dir().join(name);
        let missing = r"C:\Tasklumen is not here\program.exe";
        let [file, target, arguments] = [path.to_str().unwrap(), missing, "-a \"b c\""].map(wide);
        // SAFETY: this is the class of a link, and the texts end with a zero.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(target.as_ptr())).unwrap();
            link.SetArguments(PCWSTR(arguments.as_ptr())).unwrap();
            let save: IPersistFile = link.cast().unwrap();
            save.Save(PCWSTR(file.as_ptr()), true).unwrap();
        }
        let read = shortcut(path.to_str().unwrap());
        fs::remove_file(&path).unwrap();
        let expected = Shortcut {
            program: missing.into(),
            arguments: "-a \"b c\"".into(),
        };
        assert_eq!(read, Ok(expected));
        assert!(shortcut(path.to_str().unwrap()).is_err());
    }

    #[test]
    fn the_folders_and_the_tasks_of_this_pc_can_be_read() {
        let _com = Apartment::enter().unwrap();
        for folder in [FOLDERID_Startup, FOLDERID_CommonStartup] {
            assert!(known_folder(&folder).unwrap().contains(r":\"));
        }
        for task in sign_in_tasks().unwrap() {
            assert!(!task.name.is_empty(), "{task:?}");
        }
        assert_eq!(package_folder("Tasklumen.Missing_8wekyb3d8bbwe"), None);
    }
}
