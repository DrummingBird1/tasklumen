//! The finished program has the manifest and the linker options that it should have.
#![cfg(windows)]

use tasklumen_build::{Level, check};

#[test]
fn it_is_built_as_it_should_be() {
    check(
        env!("CARGO_BIN_EXE_tasklumen-elevate"),
        Level::RequireAdministrator,
    );
}
