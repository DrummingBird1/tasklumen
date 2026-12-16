//! The program has to start on a PC that has nothing but Windows.

#![cfg(windows)]

#[test]
fn no_library_of_visual_cpp_is_needed() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_tasklumen")).unwrap();
    // The names of the libraries that a program needs are stored as text that ends with a zero.
    let needs = |library: &[u8]| {
        program.split(|byte| *byte == 0).any(|text| {
            text.len() >= library.len()
                && text[text.len() - library.len()..].eq_ignore_ascii_case(library)
        })
    };
    assert!(needs(b"kernel32.dll"), "the search finds nothing at all");
    for library in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"] {
        assert!(
            !needs(library.as_bytes()),
            "{library} is missing on a new PC, see .cargo/config.toml"
        );
    }
}
