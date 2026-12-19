//! Starts that go wrong on request, so that tests can see what the user gets then.

/// Does what the variable `TASKLUMEN_START` says: `fails`, `hangs` or `panics`.
pub(crate) fn before_graphics() -> anyhow::Result<()> {
    match std::env::var("TASKLUMEN_START").as_deref() {
        Ok("fails") => anyhow::bail!("a simulated failure"),
        Ok("hangs") => loop {
            std::thread::park();
        },
        Ok("panics") => panic!("a simulated panic"),
        _ => Ok(()),
    }
}

/// The name of the entry of the one Tasklumen from the variable `TASKLUMEN_INSTANCE`, so that a
/// test never meets the Tasklumen of the user.
pub(crate) fn instance() -> Option<String> {
    std::env::var("TASKLUMEN_INSTANCE").ok()
}

/// The folder for the files of the user from the variable `TASKLUMEN_DATA`, so that a test never
/// writes into the history of the user.
pub(crate) fn data() -> Option<std::path::PathBuf> {
    std::env::var_os("TASKLUMEN_DATA").map(Into::into)
}
