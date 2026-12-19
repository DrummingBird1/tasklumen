# Tasklumen

**A task manager for Windows that tells you why your PC is slow.**

[![CI](https://github.com/solvaris-studio/tasklumen/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/solvaris-studio/tasklumen/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue)](#license)
![Platform: Windows 10 and 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)

> **Public beta.** Version 0.1.0-beta.2 is the newest one to try:
> [download it](https://github.com/solvaris-studio/tasklumen/releases). It is not finished. The
> [roadmap](ROADMAP.md) says what comes next.

Tasklumen starts with a conclusion: one plain sentence about what is slowing the PC down, the evidence
for it, and what you can do. The numbers are one click away.

## What it does

- **Says what is going on.** Memory that is full, a disk that cannot keep up, a processor that slows
  down because of heat, an update in the background. When there is no clear cause, it says so.
- **The pages of Task Manager:** processes, performance, app history, startup apps, users, details
  and services. The history of 30 days stays on your PC, and Settings turns it off or deletes it.
- **Looks back.** What made the PC slow ten minutes ago, or last Tuesday? Look back shows each time
  something slowed it down, with what Tasklumen said then.
- **Asks before it ends anything.** "Ask to close" comes first; "End task" says what will be lost.

Tasklumen suggests and you decide: it never ends or changes anything on its own. A value it cannot read
is shown as missing, never as zero. It installs no driver.

## What comes next

- **Find the culprit** that holds a file, a folder or a network port.
- **Work outside the window:** a tray icon with a quick view, a small floating widget, and a command
  line tool, `tl`, with JSON output.
- **Ctrl+Shift+Esc**, if you want Tasklumen there instead of Task Manager.
- More languages, and updates that install themselves.

## Install

Download setup or the portable ZIP from the [releases](https://github.com/solvaris-studio/tasklumen/releases),
for x64 or ARM64. The programs have no code signature yet, so Windows warns at the first start: choose
*More info*, then *Run anyway*. The release says how to check a download.

## Build it

You need Windows 10 22H2 or Windows 11 (x64 or ARM64) and:

- [Rust](https://rustup.rs). The right version is installed on first use, see `rust-toolchain.toml`.
- Visual Studio Build Tools with the C++ workload and a Windows SDK. The build uses `fxc.exe` from the
  SDK to compile shaders.

```powershell
cargo run --profile quick -p tasklumen
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md): the parts and the rules between them
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md) and [privacy](PRIVACY.md)

Tasklumen is made by Solvaris. Most of the code is written with AI tools. Every change has to pass
automated tests before it is merged.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), whichever you prefer. `vendor/` holds modified
copies of two crates of GPUI Fast, by Longbridge and Zed Industries, under Apache-2.0 with small parts
under MIT; see [vendor/README.md](vendor/README.md).

Tasklumen is an independent project, not affiliated with Microsoft. Microsoft and Windows are trademarks
of the Microsoft group of companies.
