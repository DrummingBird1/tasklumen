# Contributing

Thank you for helping. Bug reports, ideas, translations and code are all welcome.

- **Questions and ideas:** [Discussions](https://github.com/solvaris-studio/tasklumen/discussions)
- **Bugs:** [Issues](https://github.com/solvaris-studio/tasklumen/issues)
- **Security problems:** not in public, see [SECURITY.md](SECURITY.md)

Please open an issue before you start on something large, so that the work is not wasted.

## Set up

Install what the [README](README.md#build-it) lists. Then, from the root of the repository:

```powershell
cargo run --profile quick -p tasklumen
```

## Before you open a pull request

```powershell
cargo fmt --check
cargo clippy --workspace --all-targets --features tasklumen/fault-switches --locked -- -D warnings
cargo test --workspace --features tasklumen/fault-switches --locked
```

CI runs the same on x64 and ARM64, and also checks licenses (`cargo deny check`), secrets, the workflows
and the patched crates (`vendor/check.sh`).

## Rules for code

- **A missing value is never zero.** Use `Sig` and keep the reason.
- **A PID alone is not a process.** Windows reuses the numbers. Use `ProcId`.
- `crates/core` does no I/O and reads no clock. Only the apps, the modules named `win` in `crates/ipc` and
  `crates/update` and, later, `crates/probe` call Windows.
- Every `unsafe` block of ours has a `// SAFETY:` comment.
- Changes that cost processor time or start-up time come with a measurement.
- Text on the screen is short and plain, and says what the user can do.

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the reasons.

## AI tools

You may use them. You are responsible for what you submit: read it, test it, and say in the pull request
if a tool wrote a large part of it.

## License

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this
project by you, as defined in the Apache-2.0 license, is licensed under MIT OR Apache-2.0, without any
additional terms or conditions. Do not copy code from projects with other terms, such as the GPL or AGPL.
