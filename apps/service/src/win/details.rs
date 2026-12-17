//! What an administrator can see of any process: its program, its command line and its user.

use super::failure;
use crate::os::Failure;
use std::ptr::null_mut;
use tasklumen_ipc::bounded::Text;
use tasklumen_ipc::ids::ProcId;
use tasklumen_ipc::msg::{ProcDetails, Refusal};
use tasklumen_ipc::win::handle::raw;
use tasklumen_ipc::win::process::Process;
use tasklumen_ipc::win::sid::Sid;
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING,
};
use windows::Win32::Security::TOKEN_ACCESS_MASK;
use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;

/// Opens a process only to read something. It must be the one that the client means.
pub(super) fn open(id: ProcId, rights: PROCESS_ACCESS_RIGHTS) -> Result<Process, Failure> {
    let gone = Failure::Refused(Refusal::Gone);
    let process = Process::open(id.pid, rights).map_err(|error| {
        if error.is(ERROR_INVALID_PARAMETER) {
            gone
        } else {
            failure(error)
        }
    })?;
    if process.id().map_err(failure)? != id {
        return Err(Failure::Refused(Refusal::IdentityChanged));
    }
    if !process.is_running().map_err(failure)? {
        return Err(gone);
    }
    Ok(process)
}

/// Called with the rights of the administrator. What he may not see is missing. The name of the
/// user takes longer to find out, so here is only his number.
pub(super) fn read(id: ProcId) -> Result<(ProcDetails, Option<Sid>), Failure> {
    let process = open(id, PROCESS_ACCESS_RIGHTS(0))?;
    let token = process.token(TOKEN_ACCESS_MASK(0));
    let facts = token.and_then(|token| token.facts()).ok();
    let path = process.image().ok();
    let details = ProcDetails {
        id,
        path: path.map(|path| Text::new(&path.to_string_lossy())),
        command_line: command_line(&process).map(|text| Text::from_wide(&text)),
        user: None,
        elevated: facts.map(|facts| facts.elevated),
    };
    Ok((details, facts.map(|facts| facts.user)))
}

/// Windows copies it out of the memory of the process, so the process itself decides what is
/// written there.
fn command_line(process: &Process) -> Option<Vec<u16>> {
    let query = |answer: *mut u64, size: u32| {
        let mut needed = 0;
        // SAFETY: the process is open, Windows may write `size` bytes to `answer`, and `needed`
        // outlives the call.
        let status = unsafe {
            NtQueryInformationProcess(
                raw(process),
                ProcessCommandLineInformation,
                answer.cast(),
                size,
                &raw mut needed,
            )
        };
        (status, needed)
    };
    let (status, needed) = query(null_mut(), 0);
    if status != STATUS_INFO_LENGTH_MISMATCH {
        return None;
    }
    // The structure begins with a pointer, so its place must be aligned for that. Its length is a
    // number of 16 bits, so it cannot be large.
    let mut answer = vec![0_u64; (needed as usize).div_ceil(8)];
    let size = u32::try_from(size_of_val(answer.as_slice())).ok()?;
    if size_of_val(answer.as_slice()) < size_of::<UNICODE_STRING>() {
        return None;
    }
    let (status, _) = query(answer.as_mut_ptr(), size);
    if status.is_err() {
        return None;
    }
    // SAFETY: Windows has filled the structure at the beginning of `answer`, which is aligned and
    // long enough for it.
    let text = unsafe { answer.as_ptr().cast::<UNICODE_STRING>().read() };
    // The text lies behind the structure, in the same memory.
    let start = text.Buffer.0.addr().checked_sub(answer.as_ptr().addr())?;
    // SAFETY: the memory of the numbers can be read as units of 16 bits, and nobody writes to it.
    let (_, units, _) = unsafe { answer.align_to::<u16>() };
    let start = start.checked_div(2)?;
    let end = start.checked_add(usize::from(text.Length).checked_div(2)?)?;
    Some(units.get(start..end)?.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tests::Child;
    use windows::Win32::System::Threading::PROCESS_QUERY_INFORMATION;

    #[test]
    fn a_program_is_described_as_it_was_started() {
        let child = Child::start();
        let (details, user) = read(child.id()).unwrap();
        assert_eq!(details.id, child.id());
        let path = details.path.unwrap().s.as_str().to_lowercase();
        assert!(path.ends_with(r"\system32\cmd.exe"), "{path}");
        let command_line = details.command_line.unwrap();
        let command_line = command_line.s.as_str();
        assert!(command_line.ends_with(Child::ARGUMENTS), "{command_line}");
        let this = Process::current().unwrap().token(TOKEN_ACCESS_MASK(0));
        let this = this.unwrap().facts().unwrap();
        assert_eq!(user, Some(this.user));
        assert_eq!(details.elevated, Some(this.elevated));
    }

    #[test]
    fn another_process_with_the_same_number_is_not_shown() {
        let child = Child::start();
        let mut id = child.id();
        id.start += 1;
        let changed = Failure::Refused(Refusal::IdentityChanged);
        assert_eq!(read(id).err(), Some(changed));

        // Somebody still has a handle, so the process is there and has ended.
        let id = child.id();
        let handle = Process::open(id.pid, PROCESS_QUERY_INFORMATION).unwrap();
        drop(child);
        assert!(handle.wait(None).unwrap());
        let gone = Failure::Refused(Refusal::Gone);
        assert_eq!(read(id).err(), Some(gone));
        // No PC has that many processes.
        let nobody = ProcId {
            pid: 0xffff_fff0,
            start: 1,
        };
        assert_eq!(read(nobody).err(), Some(gone));
    }
}
