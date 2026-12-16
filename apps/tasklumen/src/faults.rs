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
