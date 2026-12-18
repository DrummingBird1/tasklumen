//! See the library of this package.

use tasklumen_release::cli;

fn main() -> anyhow::Result<()> {
    cli::run(&cli::command().get_matches())
}
