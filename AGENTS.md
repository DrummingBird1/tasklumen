# Tasklumen

Instructions for coding agents. People start with [README.md](README.md) and
[CONTRIBUTING.md](CONTRIBUTING.md).

A task manager for Windows 10 22H2 and Windows 11 (x64 and ARM64), written in Rust. It will open with one
sentence that says what is slowing the PC down. Today it opens a window without data;
[ROADMAP.md](ROADMAP.md) says what comes next. Public repository, MIT OR Apache-2.0, all documents and code
in English.

<!-- BEGIN core-rules v2 (generated from the shared core-rules.md; do not edit by hand) -->

## Core rules (apply to every agent)

- Read this file first. If `HANDOFF.local.md` or `NOTES.local.md` exist next to it, read them too (local only, not in git).
- Never push, force-push or create remotes unless the owner explicitly asks. Work on a branch named `agent/<tool>-<topic>`; merge to `main` only through a pull request.
- Never commit or print secrets (`.env`, keys, tokens). Keep personal paths, emails and private repo names out of tracked files.
- Package managers: JavaScript uses the one the repo's lockfile shows (`npm` for `package-lock.json`, otherwise `pnpm`), Python uses `uv`. Do not switch without being asked.
- Dev servers listen on `127.0.0.1` only, unless the owner asks otherwise.
- Do not delete or overwrite user data. Move it to an archive folder or ask first, and do a dry run before bulk changes.
- Make the smallest change that solves the task. Run this project's own check and test commands (see Run and Test in this file) and say what you ran and what you could not verify.
- If you have no access to the repository (a chat-only agent), return a unified diff or complete files, and list what the owner should verify.

<!-- END core-rules -->

## Run and test

Needs Windows, rustup, the C++ build tools and a Windows SDK (`fxc.exe`).

| What | Command |
|---|---|
| Run the app | `cargo run --profile quick -p tasklumen` |
| Format | `cargo fmt`; if it changed a file in `vendor/`, run `bash vendor/check.sh --save` |
| Lint | `cargo clippy --workspace --all-targets --features tasklumen/fault-switches --locked -- -D warnings` |
| Test, also starts that go wrong | `cargo test --workspace --features tasklumen/fault-switches --locked` |
| Licenses and advisories | `cargo deny check` |
| Crates in the service | `cargo deny --manifest-path apps/service/Cargo.toml --config apps/service/deny.toml check bans` |
| Fuzz targets with their examples | `cargo test --manifest-path fuzz/Cargo.toml --locked` |
| Patched crates | `bash vendor/check.sh` |
| Setup and portable ZIP for one kind of PC | `cargo xtask package --arch x64` (`--quick` for tests; result in `target\package\x64`) |
| Time to the first frame | `target\quick\tasklumen.exe --startup-bench \| Out-Host` prints one line of JSON |
| Time of a change of page | `target\quick\tasklumen.exe --page-bench \| Out-Host` turns every page twice and prints one line of JSON |

The first build compiles several hundred crates. With little memory, add `-j 4`.

## Map

| Folder | Contents |
|---|---|
| `crates/core` | types, the rules behind "why is it slow", a simulated PC for tests. No I/O, no clock, no Windows |
| `crates/probe` | reads everything from Windows. The only crate of ours with calls for it, besides the app |
| `crates/history` | the last 30 days in one local file |
| `crates/ui` | the views. No Windows calls: the browser demo will use the same code |
| `crates/ipc` | how the programs talk to each other, the names they share, and the Windows calls of those with administrator rights |
| `crates/update` | new versions: signature, order, package, download |
| `apps/tasklumen` | the app: start, window, and the connection between the parts |
| `apps/service`, `apps/elevate` | the optional service, and the program that approves a connection to it |
| `apps/launcher` | opens the app, or Windows Task Manager if that does not work |
| `apps/setup` | installs, updates and removes, and turns the replacement of Windows Task Manager on and off |
| `tools/build`, `tools/release` | build settings of the programs with administrator rights; packs and signs a release |
| `fuzz` | fuzz targets with their examples, a workspace of its own |
| `vendor` | two patched crates of the drawing library, see [vendor/README.md](vendor/README.md) |
| `docs/ARCHITECTURE.md` | how the parts fit together, and the rules they share |

## Rules of this project

- A value that cannot be read is missing, never zero: use `Sig` and keep the reason.
- A PID alone never identifies a process: use `ProcId`.
- The app suggests and the user decides. No code path ends or changes anything without a click, and
  nothing is sent except what [PRIVACY.md](PRIVACY.md) lists.
- The window must not have administrator rights. Code that runs with them is small, separate and never
  continues after a panic.
- Whoever asks for a task manager gets one. Every failure before the first frame goes through
  `startup::fail`, which opens Windows Task Manager.
- The first frame comes before everything else. Nothing that can wait runs before it: no disk writes,
  no network, no services. Do not load the graphics driver in parallel with the first frame; it was
  measured and is slower.
- Every `unsafe` block of ours has a `// SAFETY:` comment, also in `vendor/`.
- Every version is pinned in `Cargo.lock`. The `gpui` crates move together, only on purpose.
- Never copy code from projects under the GPL, AGPL or similar terms, and do not read their source for
  ideas.
- Claims about speed, processor time or memory come with how they were measured.

## Pull requests

- Use the template. Say what you ran and what you could not check.
- `ci-ok` must be green. Nobody pushes to `main`.
- A user-visible change adds a line to `CHANGELOG.md`.
