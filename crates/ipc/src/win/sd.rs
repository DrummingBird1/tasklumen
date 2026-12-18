//! Who may do what with the things that our programs share: access lists in the text form of
//! Windows.

use super::error::{Context, Result, WinError};
use super::handle::{LocalMem, raw};
use super::sid::Sid;
use super::wide::{Wide, from_pwstr};
use std::ffi::c_void;
use std::os::windows::io::AsHandle;
use windows::Win32::Foundation::ERROR_INVALID_SID;
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_OBJECT_TYPE,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetSecurityDescriptorOwner,
    LABEL_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows::core::{BOOL, PWSTR};

/// The pipe of the service. Network, anonymous users and guests are refused. Signed-in users and
/// administrators may read and write data, and nothing else: `0x120083` is `READ_DATA`,
/// `WRITE_DATA`, `READ_ATTRIBUTES`, `READ_CONTROL` and `SYNCHRONIZE`. The bit `0x4` is missing on
/// purpose, because with it they could create an end of the pipe and play the service. The label
/// keeps programs out that Windows trusts less than normal ones. It needs all three words: without
/// `NX` they could still connect and take the place of somebody else, only not say anything. Apps
/// from the Store are refused, because no entry names them.
pub const PIPE_SDDL: &str = concat!(
    "O:SYG:SYD:P(D;;GA;;;NU)(D;;GA;;;AN)(D;;GA;;;BG)",
    "(A;;GA;;;SY)(A;;0x120083;;;IU)(A;;0x120083;;;BA)",
    "S:(ML;;NWNRNX;;;ME)"
);

/// What a client asks for when it opens the pipe of the service or of a running instance. Not
/// `GENERIC_WRITE`, because that contains the missing bit.
pub const PIPE_CLIENT_ACCESS: u32 = 0x12_0083;

/// The events in [`crate::names::object`]. A program with administrator rights or of another
/// account in this Windows session must be able to wait for them and to set them.
pub const EVENT_SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x100002;;;IU)S:(ML;;NW;;;ME)";

/// The service: users may start it and ask for its state, not stop or change it.
pub const SERVICE_SDDL: &str = concat!(
    "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)",
    "(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;LCRPRC;;;IU)"
);

/// The install folder: users may read and run what is in it.
pub const INSTALL_SDDL: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

/// The file whose open handle is the lock of setup. A user who could read it could also hold it.
pub const LOCK_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)";

/// The folder of our scheduled tasks: users may read and run what is in it.
pub const TASK_FOLDER_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;BU)";

/// A scheduled task: users may read and run it.
pub const TASK_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;BU)";

/// The object that says which instance is running. Everybody else in the Windows session gets
/// "access denied" and knows from that that there is one.
pub fn instance_section(user: &Sid) -> String {
    format!("D:P(A;;GA;;;{user})(A;;GR;;;SY)(A;;GR;;;BA)S:(ML;;NWNRNX;;;ME)")
}

/// The pipe of a running instance. The user has every right, because the instance itself needs
/// the right to create the next end of the pipe.
pub fn instance_pipe(user: &Sid) -> String {
    format!("D:P(D;;GA;;;NU)(A;;GA;;;{user})(A;;0x120083;;;BA)S:(ML;;NWNRNX;;;ME)")
}

/// A security descriptor, made from one of the texts above.
#[derive(Debug)]
pub struct LocalSd {
    memory: LocalMem,
    attributes: SECURITY_ATTRIBUTES,
}

impl LocalSd {
    pub fn new(sddl: &str) -> Result<Self> {
        let sddl = Wide::new(sddl)?;
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text ends with a 0, and `descriptor` outlives the call.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.pcwstr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                None,
            )
        }
        .context("read an access list")?;
        Ok(Self {
            // SAFETY: the function's result is freed with `LocalFree`, and nobody else has it.
            memory: unsafe { LocalMem::own(descriptor.0) },
            attributes: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                // No handle of ours goes to a child process by itself.
                bInheritHandle: BOOL(0),
            },
        })
    }

    /// For a call that creates something.
    pub fn attributes(&self) -> &SECURITY_ATTRIBUTES {
        &self.attributes
    }

    /// For a call to Windows. Valid while `self` is.
    pub fn psd(&self) -> PSECURITY_DESCRIPTOR {
        PSECURITY_DESCRIPTOR(self.memory.as_ptr())
    }
}

/// Reads from an object that was opened with `READ_CONTROL`.
fn read(
    object: &impl AsHandle,
    kind: SE_OBJECT_TYPE,
    parts: OBJECT_SECURITY_INFORMATION,
) -> Result<LocalMem> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the object is open during the call, and `descriptor` outlives it.
    unsafe {
        GetSecurityInfo(
            raw(object),
            kind,
            parts,
            None,
            None,
            None,
            None,
            Some(&raw mut descriptor),
        )
    }
    .context("read who may use an object")?;
    // SAFETY: the function's result is freed with `LocalFree`, and nobody else has it.
    Ok(unsafe { LocalMem::own(descriptor.0) })
}

/// The owner of an object that was opened with `READ_CONTROL`. `SE_FILE_OBJECT` is for files and
/// folders, `SE_KERNEL_OBJECT` for pipes and everything else.
pub fn owner(object: &impl AsHandle, kind: SE_OBJECT_TYPE) -> Result<Sid> {
    let what = "read the owner of an object";
    let memory = read(object, kind, OWNER_SECURITY_INFORMATION)?;
    let mut sid = PSID::default();
    let mut defaulted = BOOL(0);
    // SAFETY: Windows has written the security descriptor, `memory` still lives, and the two
    // results outlive the call.
    unsafe {
        GetSecurityDescriptorOwner(
            PSECURITY_DESCRIPTOR(memory.as_ptr()),
            &raw mut sid,
            &raw mut defaulted,
        )
    }
    .context(what)?;
    // SAFETY: the pointer leads into `memory`, or it is null because there is no owner.
    unsafe { Sid::copy(sid) }.ok_or(WinError::new(what, ERROR_INVALID_SID))
}

/// Owner, group, access list and label of an object that was opened with `READ_CONTROL`, in the
/// spelling of Windows. To compare with what was meant.
pub fn describe(object: &impl AsHandle, kind: SE_OBJECT_TYPE) -> Result<String> {
    let memory = read(object, kind, ALL_PARTS)?;
    // SAFETY: Windows has written the security descriptor, and `memory` still lives.
    unsafe { to_text(memory.as_ptr(), ALL_PARTS) }
}

/// An access list as Windows writes it back, for a test that compares: Windows writes `LA`, for
/// example, for the account of the built-in administrator, under which GitHub runs its machines.
#[doc(hidden)]
pub fn spelled(sddl: &str) -> Result<String> {
    let descriptor = LocalSd::new(sddl)?;
    // SAFETY: the pointer leads to a security descriptor that lives until the end of this function.
    unsafe { to_text(descriptor.psd().0, ALL_PARTS) }
}

const ALL_PARTS: OBJECT_SECURITY_INFORMATION = OBJECT_SECURITY_INFORMATION(
    OWNER_SECURITY_INFORMATION.0
        | GROUP_SECURITY_INFORMATION.0
        | DACL_SECURITY_INFORMATION.0
        | LABEL_SECURITY_INFORMATION.0,
);

/// # Safety
///
/// The pointer must lead to a security descriptor.
unsafe fn to_text(descriptor: *mut c_void, parts: OBJECT_SECURITY_INFORMATION) -> Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller promises a security descriptor, and `text` outlives the call.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            PSECURITY_DESCRIPTOR(descriptor),
            SDDL_REVISION_1,
            parts,
            &raw mut text,
            None,
        )
    }
    .context("write an access list as text")?;
    // SAFETY: the function's result is freed with `LocalFree`, and nobody else has it.
    let _memory = unsafe { LocalMem::own(text.0.cast()) };
    // SAFETY: Windows has written a text with a 0 at the end, and `_memory` still lives.
    Ok(unsafe { from_pwstr(text) }.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::handle::own;
    use crate::win::sid;
    use crate::win::token::{Integrity, Token};
    use std::os::windows::io::OwnedHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::Authorization::SE_FILE_OBJECT;
    use windows::Win32::Security::{
        AccessCheck, CheckTokenMembership, CreateRestrictedToken, DuplicateTokenEx,
        GENERIC_MAPPING, LUA_TOKEN, PRIVILEGE_SET, SID_AND_ATTRIBUTES, SecurityIdentification,
        SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenImpersonation, TokenIntegrityLevel,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    };
    use windows::Win32::System::SystemServices::MAXIMUM_ALLOWED;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// The user of this test without administrator rights, in a program with this much trust.
    fn somebody(trust: Integrity) -> OwnedHandle {
        let access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT;
        let mut process = HANDLE::default();
        // SAFETY: the first argument stands for this process, and the token outlives the call.
        unsafe { OpenProcessToken(GetCurrentProcess(), access, &raw mut process) }.unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let process = unsafe { own(process, "a token") }.unwrap();
        let mut limited = HANDLE::default();
        // SAFETY: the token is open, and the new one outlives the call.
        unsafe {
            CreateRestrictedToken(raw(&process), LUA_TOKEN, None, None, None, &raw mut limited)
        }
        .unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        let limited = unsafe { own(limited, "a token") }.unwrap();
        let level = sid::integrity(trust.0);
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: level.psid(),
                Attributes: 0x20,
            },
        };
        // SAFETY: the token is open, and the structure and what it points to outlive the call.
        unsafe {
            SetTokenInformation(
                raw(&limited),
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of_val(&label) as u32,
            )
        }
        .unwrap();
        let mut copy = HANDLE::default();
        // SAFETY: the token is open, and the copy outlives the call.
        unsafe {
            DuplicateTokenEx(
                raw(&limited),
                TOKEN_QUERY,
                None,
                SecurityIdentification,
                TokenImpersonation,
                &raw mut copy,
            )
        }
        .unwrap();
        // SAFETY: the call succeeded, so this is a new handle that only we have.
        unsafe { own(copy, "a token") }.unwrap()
    }

    fn is_signed_in(token: &OwnedHandle) -> bool {
        let interactive = sid::nt(&[4]);
        let mut member = BOOL(0);
        // SAFETY: the token is open, and the identifier and the answer outlive the call.
        unsafe { CheckTokenMembership(Some(raw(token)), interactive.psid(), &raw mut member) }
            .unwrap();
        member.as_bool()
    }

    /// Everything that the access list gives to this token.
    fn granted(sddl: &str, token: &OwnedHandle) -> u32 {
        // Windows checks only a complete one.
        let whole = if sddl.starts_with("O:") {
            sddl.to_owned()
        } else {
            format!("O:SYG:SY{sddl}")
        };
        // Windows replaces the general rights when it creates something. For a pipe by these.
        let descriptor = LocalSd::new(&whole.replace("GA", "FA").replace("GR", "FR")).unwrap();
        // What the general rights mean for a file or a pipe. Windows needs it for the label too.
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ.0,
            GenericWrite: FILE_GENERIC_WRITE.0,
            GenericExecute: FILE_GENERIC_EXECUTE.0,
            GenericAll: FILE_ALL_ACCESS.0,
        };
        let mut set = PRIVILEGE_SET::default();
        let mut set_length = size_of_val(&set) as u32;
        let (mut granted, mut allowed) = (0, BOOL(0));
        // SAFETY: the descriptor and the token live during the call, and so do all results.
        unsafe {
            AccessCheck(
                descriptor.psd(),
                raw(token),
                MAXIMUM_ALLOWED,
                &raw const mapping,
                Some(&raw mut set),
                &raw mut set_length,
                &raw mut granted,
                &raw mut allowed,
            )
        }
        .unwrap();
        if allowed.as_bool() { granted } else { 0 }
    }

    #[test]
    fn a_normal_user_gets_what_was_meant_and_no_more() {
        let normal = somebody(Integrity::MEDIUM);
        let signed_in = |rights: u32| if is_signed_in(&normal) { rights } else { 0 };
        assert_eq!(granted(PIPE_SDDL, &normal), signed_in(PIPE_CLIENT_ACCESS));
        assert_eq!(granted(EVENT_SDDL, &normal), signed_in(0x10_0002));
        // Ask for the state, start, and read the access list.
        assert_eq!(granted(SERVICE_SDDL, &normal), signed_in(0x2_0014));
        assert_eq!(granted(INSTALL_SDDL, &normal), 0x12_00a9);
        assert_eq!(granted(LOCK_SDDL, &normal), 0);
        assert_eq!(granted(TASK_SDDL, &normal), 0x12_00a9);
        assert_eq!(granted(TASK_FOLDER_SDDL, &normal), 0x12_00a9);
        let user = Token::of_this_process().unwrap().facts().unwrap().user;
        assert_eq!(
            granted(&instance_section(&user), &normal),
            FILE_ALL_ACCESS.0
        );
        assert_eq!(granted(&instance_pipe(&user), &normal), FILE_ALL_ACCESS.0);
        // Another account of this Windows session.
        let other = Sid::TRUSTED_INSTALLER;
        assert_eq!(granted(&instance_section(&other), &normal), 0);
        assert_eq!(granted(&instance_pipe(&other), &normal), 0);
    }

    #[test]
    fn every_text_is_in_the_spelling_of_windows() {
        let user = Sid::TRUSTED_INSTALLER;
        for sddl in [
            PIPE_SDDL,
            EVENT_SDDL,
            INSTALL_SDDL,
            LOCK_SDDL,
            SERVICE_SDDL,
            &instance_section(&user),
            &instance_pipe(&user),
        ] {
            let descriptor = LocalSd::new(sddl).unwrap();
            // SAFETY: the pointer leads to a security descriptor that still lives.
            let text = unsafe { to_text(descriptor.psd().0, ALL_PARTS) };
            assert_eq!(text.unwrap(), sddl);
        }
    }

    #[test]
    fn a_program_with_less_trust_stays_outside() {
        let low = somebody(Integrity::LOW);
        let user = Token::of_this_process().unwrap().facts().unwrap().user;
        for sddl in [PIPE_SDDL, &instance_section(&user), &instance_pipe(&user)] {
            assert_eq!(granted(sddl, &low), 0, "{sddl}");
        }
        // It may wait for an event and not set it.
        assert_eq!(granted(EVENT_SDDL, &low) & 0x2, 0);
    }

    #[test]
    fn what_is_created_has_the_list_that_was_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        let user = Token::of_this_process().unwrap().facts().unwrap().user;
        let wanted = spelled(&format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})")).unwrap();
        let access = LocalSd::new(&wanted).unwrap();
        let file = crate::win::file::create_new(&path, Some(&access)).unwrap();
        // An administrator's files belong to the group.
        let owner = owner(&file, SE_FILE_OBJECT).unwrap();
        assert!(owner == user || owner == Sid::ADMINISTRATORS, "{owner}");
        let found = describe(&file, SE_FILE_OBJECT).unwrap();
        assert!(found.starts_with("O:"), "{found}");
        assert!(found.ends_with(&wanted), "{found}");
    }

    #[test]
    fn a_text_with_a_mistake_is_an_error() {
        assert!(LocalSd::new("D:(A;;GA;;;XX)").is_err());
        assert!(LocalSd::new("D:(A;;GA;;;SY)\0").is_err());
    }
}
