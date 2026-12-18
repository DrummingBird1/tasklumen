use std::path::PathBuf;

/// The program that people download contains all files of Tasklumen, so nothing beside it is read.
/// They are packed by `tools/release`. Without them, as in the program that gets installed, setup
/// can only work with a package.
const PAYLOAD: &str = "TASKLUMEN_PAYLOAD";

fn main() {
    tasklumen_build::program("program.manifest");
    tasklumen_build::version("tasklumen-setup", "Tasklumen setup");

    println!("cargo::rerun-if-env-changed={PAYLOAD}");
    let payload = match std::env::var_os(PAYLOAD) {
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(path.is_absolute(), "{PAYLOAD} must be an absolute path");
            println!("cargo::rerun-if-changed={}", path.display());
            format!("Some(include_bytes!({path:?}))")
        }
        None => "None".to_owned(),
    };
    let folder = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    std::fs::write(folder.join("payload.rs"), payload).expect("the folder is ours");
}
