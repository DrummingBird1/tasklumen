//! The program file carries the product, the version and the company (contracts C55).

#[cfg(windows)]
#[test]
fn the_program_says_what_it_is() {
    tasklumen_build::check_version(env!("CARGO_BIN_EXE_tasklumen"));
}
