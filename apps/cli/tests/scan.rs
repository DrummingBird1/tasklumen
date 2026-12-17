//! The search for open files, in its own process and with all programs of this PC.
#![cfg(windows)]

use std::{
    fs,
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn an_open_file_is_found_in_time() {
    let folder = std::env::temp_dir().join(format!("tasklumen-tl-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = fs::File::create(folder.join("open file.txt")).unwrap();
    // Windows gives no answer about a pipe while somebody waits for input from it.
    let mut waits = Command::new("more.com")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = waits.stdout.take().unwrap();
    let reader = thread::spawn(move || output.read_to_end(&mut Vec::new()));
    let start = Instant::now();
    let mut search = Command::new(env!("CARGO_BIN_EXE_tl"))
        .arg("__scan")
        .arg(&folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = search.stdout.take().unwrap();
    let (send, all) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let _ = lines.read_to_string(&mut text);
        let _ = send.send(text);
    });
    let text = all.recv_timeout(Duration::from_secs(20));
    let time = start.elapsed();
    let _ = search.kill();
    let _ = search.wait();
    let _ = waits.kill();
    let _ = waits.wait();
    let _ = reader.join();
    drop(file);
    fs::remove_dir_all(&folder).unwrap();
    let text = text.expect("the search has an end");
    println!("{time:?}\n{text}");
    let own = format!("file {} ", std::process::id());
    assert!(
        text.lines()
            .any(|line| line.starts_with(&own) && line.ends_with(" open file.txt")),
        "{text}"
    );
    assert!(
        text.lines()
            .last()
            .is_some_and(|line| line.starts_with("end "))
    );
}
