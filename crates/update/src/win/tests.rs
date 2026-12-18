use super::exchange::{Exchange, tidy};
use super::*;
use crate::order::{Installed, Offer, Order, judge};
use crate::release::{Artifact, Kind, Target};
use crate::testing::example::{self, PUBLISHED, keys, release, release_key};
use crate::verify::verify_with;
use std::fs::{self, File};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use tasklumen_ipc::win::handle::raw;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;

const FILES: [(&str, &[u8]); 2] = [("tasklumen.exe", b"new app"), ("tl.exe", b"new cli")];

fn package() -> Package {
    let payload = example::payload(&FILES);
    let mut release = release("1.5.0", 1, 6);
    release.artifacts = vec![Artifact::new(Target::THIS, Kind::Portable, &payload)];
    example::package(&release, &release_key(), &payload)
}

/// From the file that was downloaded to the running files, as the app does it.
#[test]
fn a_package_becomes_the_new_version() {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("a.pkg");
    fs::write(&path, package().as_bytes()).unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (name, _) in FILES {
        fs::write(folder.path().join(name), "old").unwrap();
    }

    let package = open(&path).unwrap();
    // It is in memory now.
    fs::remove_file(&path).unwrap();
    let release = verify_with(&package.signed().unwrap(), &keys(), &[]).unwrap();
    let installed = Installed {
        version: "1.4.0".parse().unwrap(),
        order: Order { epoch: 1, seq: 5 },
    };
    assert_eq!(judge(&release, &installed, PUBLISHED), Ok(Offer::Install));
    let payload = release.payload(&package, Kind::Portable).unwrap();
    drop(Exchange::new(folder.path(), payload.files()).unwrap());
    tidy(folder.path()).unwrap();
    for (name, bytes) in FILES {
        assert_eq!(fs::read(folder.path().join(name)).unwrap(), bytes);
    }
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), FILES.len());
}

#[test]
fn a_file_of_ten_gigabytes_is_not_read() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.pkg");
    let file = File::create(&path).unwrap();
    // It needs no room on the disk.
    // SAFETY: the file is open during the call, which has neither input nor output.
    unsafe { DeviceIoControl(raw(&file), FSCTL_SET_SPARSE, None, 0, None, 0, None, None) }.unwrap();
    file.set_len(10 << 30).unwrap();
    drop(file);
    assert_eq!(open(&path).unwrap_err(), UpdateError::TooLarge.into());

    fs::write(&path, "").unwrap();
    assert_eq!(open(&path).unwrap_err(), UpdateError::Malformed.into());
}

/// Somebody writes another package into the file again and again while it is opened.
fn race(attempts: usize) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.pkg");
    let good = package().into_bytes();
    let mut bad = good.clone();
    let length = bad.len();
    bad[length - FILES[0].1.len()..].fill(b'x');
    let is_over = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(Ordering::Relaxed) {
                for bytes in [&good, &bad] {
                    // It fails as long as the file is being read.
                    let _ = fs::write(&path, bytes);
                }
            }
        });
        let (mut accepted, mut refused) = (0, 0);
        while accepted + refused < attempts {
            // It fails as long as the file is being written.
            let Ok(package) = open(&path) else { continue };
            let signed = package.signed().unwrap();
            let release = verify_with(&signed, &keys(), &[]).unwrap();
            match release.payload(&package, Kind::Portable) {
                Ok(payload) => {
                    let files = payload.files().iter();
                    assert!(files.map(|file| (file.name, file.bytes)).eq(FILES));
                    accepted += 1;
                }
                Err(error) => {
                    assert_eq!(error, UpdateError::HashMismatch);
                    assert!(package.as_bytes() == bad, "half of each");
                    refused += 1;
                }
            }
        }
        is_over.store(true, Ordering::Relaxed);
        assert!(accepted > 0 && refused > 0, "{accepted} and {refused}");
    });
}

#[test]
fn whoever_exchanges_the_file_changes_nothing() {
    race(200);
}

#[test]
#[ignore = "takes about a minute"]
fn whoever_exchanges_the_file_ten_thousand_times_changes_nothing() {
    race(10_000);
}
