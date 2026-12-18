//! The finished programs have the manifest and the linker options that they should have.
#![cfg(windows)]

use tasklumen_build::{Level, check};

#[test]
fn the_launcher_is_built_as_it_should_be() {
    check(env!("CARGO_BIN_EXE_tasklumen-launcher"), Level::AsInvoker);
}

#[test]
fn the_shim_is_built_as_it_should_be() {
    check(env!("CARGO_BIN_EXE_tasklumen-shim"), Level::AsInvoker);
}
