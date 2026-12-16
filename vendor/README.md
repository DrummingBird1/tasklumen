# Patched crates

Tasklumen draws its window with [GPUI Fast](https://github.com/longbridge/gpui-fast) (Apache-2.0), which
Longbridge made from GPUI by Zed Industries. Two of its crates need changes that are not in a release
yet, so this folder holds complete copies of them. `[patch.crates-io]` in the root `Cargo.toml` selects
the copies.

| Patch | Crate | What it does | Until |
|---|---|---|---|
| `01-upstream-268` | `gpui-fast-windows` | Upstream fix [#268](https://github.com/longbridge/gpui-fast/pull/268): without it a window can stop drawing for good after it opens, is hidden or is minimized | the first release that contains it |
| `01-software-first` | `gpui-fast-d3d11` | Draws the first frame in software, loads the graphics driver only then, and falls back to software when the driver fails | upstream has something equivalent |
| `02-software-first` | `gpui-fast-windows` | The six lines that connect it | same |

Why software first: on our test PC the driver of the NVIDIA card took about 300 ms to load, more than
the rest of a start together (the Intel graphics in the processor: 57 ms). And a driver that hangs or
loses its device must not take a task manager with it. A crash inside a driver still ends the app,
because part of the driver runs in the same process. `gpui-fast-d3d11/src/software_first.rs` explains how
it works.

Every changed file says so in its first line.

## Working with the patches

- `crates.txt` pins the published versions by checksum, and `patches/` holds our changes.
- `bash check.sh` downloads the published crates, applies the patches and compares the result with the
  copies. CI runs it, so a copy can never drift from its patches.
- To change our code: edit the copy, then run `bash check.sh --save`. It rewrites the last patch of each
  crate.
- To move to a new version: edit `crates.txt`, then run `bash check.sh --write`. It rebuilds the copies
  and stops at a patch that no longer applies.
- `tests/` runs the new module against fake graphics devices, on any system.

The `fault-switches` feature adds environment variables that simulate a slow, missing or failing
driver. Release builds never enable it. The variables are listed in
`gpui-fast-d3d11/src/switches.rs`.

## Parts from other projects

The two crates contain some code that was adapted from projects under the MIT license:

- `gpui-fast-d3d11/src/shaders.hlsl`, coverage of curves: [Slug](https://github.com/EricLengyel/Slug),
  Copyright (c) 2017 Eric Lengyel
- `gpui-fast-d3d11/src/shaders.hlsl`, contrast and gamma of text:
  [Windows Terminal](https://github.com/microsoft/terminal), Copyright (c) Microsoft Corporation
- `gpui-fast-windows/src/destination_list.rs`, jump list:
  [Windows classic samples](https://github.com/microsoft/Windows-classic-samples), Copyright (c) Microsoft
  Corporation

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
> associated documentation files (the "Software"), to deal in the Software without restriction, including
> without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
> following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial
> portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
> LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
> EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
> IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR
> THE USE OR OTHER DEALINGS IN THE SOFTWARE.
