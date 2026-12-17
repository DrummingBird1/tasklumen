//! Programs of Windows that play ours in the tests.

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use tasklumen_ipc::win::folders::system32;

/// Copies `find.exe` there and starts it. It runs until its input ends.
pub fn running(path: &Path) -> Child {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(system32().unwrap().join("find.exe"), path).unwrap();
    // It reads the quotes itself, so they must arrive as they are.
    Command::new(path)
        .raw_arg("\"\"")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// Fails if it has ended before.
pub fn end(mut program: Child) {
    assert_eq!(program.try_wait().unwrap(), None);
    drop(program.stdin.take());
    program.wait().unwrap();
}
