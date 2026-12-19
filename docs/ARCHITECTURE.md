# Architecture

How the parts of Tasklumen fit together, and the rules they share. What is marked *planned* does not exist
yet.

## Parts

```
 apps/tasklumen ──► crates/ui ──► crates/core ◄── crates/probe
      window          views          types          reads Windows
        │                              ▲
        ├──► crates/history ───────────┤  30 days, one local file
        └──► crates/ipc ───────────────┘  one app per user, optional service
```

Today the window uses every crate in the picture. `crates/history` records, but no page shows the history
yet, and `apps/cli` is still nearly empty.

| Part | Task | May not contain |
|---|---|---|
| `crates/core` | types; the rules that find the cause; a simulated PC | I/O, clocks, Windows |
| `crates/ui` | views; themes (*planned*) | Windows calls |
| `crates/probe` | reads processes, processor, memory, disks, network, graphics | views, network access |
| `crates/history` | local history | network access |
| `crates/i18n` (*planned*) | translations, numbers, right-to-left text | I/O |
| `crates/ipc` | messages between the app, the service and the helpers; the one app of a user | views |
| `crates/update` (*planned*) | signed updates | views |
| `apps/tasklumen` | the app: the window; tray and widget (*planned*) | |
| `apps/cli` (*planned*) | the `tl` command | |
| `apps/service`, `apps/launcher`, `apps/elevate` | the parts with administrator rights, installed only on request | |
| `apps/setup` | installs, updates and removes | |
| `apps/web-demo` (*planned*) | the views with made-up data, in the browser | |

`core` has no I/O so that the rules can be tested with recorded data, and so that the app, the command
line and the browser demo cannot disagree.

## Shared rules

**Missing is never zero.** Every measured value is a `Sig<T>`: a value, or the reason why there is none.
It has no default. The screen shows a dash and the reason. A rule that needs a missing value does not
fire.

**A process is a `ProcId`:** the PID and the time of creation. Windows reuses PIDs, so a number from a
second ago may belong to another process now. Every action compares both right before it acts.

**One meaning of processor percent:** busy time divided by the time of all logical processors. The shares
of the processes then add up to the total.

**A driver that hangs stops only itself.** Every call that can take long has a name. If it does not come
back, another thread goes on with the rest and leaves out that one disk or card.

**The user decides.** Tasklumen never ends or changes anything on its own.
[PRIVACY.md](../PRIVACY.md) lists everything it sends.

**Whoever asks for a task manager gets one.** If the window is not there after 5 s, or cannot open at all,
Windows Task Manager opens instead. A start that still hangs after 30 s ends itself, so that the next one
begins from scratch.

**One app per user.** A second start hands its request to the running app over a pipe and ends: the
window comes to the front with the page that was asked for. If the running app does not answer in 2 s,
the user gets Windows Task Manager, and nothing ends the app that hangs.

**One writer of the history:** the one app of the user. It opens the file only after the first frame with
real data, on a thread of its own, and writes every minute while the window is open, every 5 minutes
without it, and before the PC sleeps or the app ends. Measurements, demos and tests write nothing.

## Start

The goal is real data on the screen within 0.5 s, also when the PC is busy.

1. The app starts without a graphics session, so that a failure to create one is an error it can handle.
2. The first frame is drawn by WARP, the software rasterizer of Windows. On the test PC it is ready in
   about 5 ms, while its two graphics drivers need 57 and 300 ms to load.
3. After the first frame a thread loads the driver. The window then moves to the graphics card, which
   takes about 10 ms and cannot be seen.
4. If the driver fails later, the window goes back to software after about 0.6 s (measured with a
   simulated failure) and tries the driver again after 2 s, 15 s and 2 min. Not covered is a driver that
   crashes: part of it runs inside the app and takes it along.

On one test PC (20 logical processors, NVIDIA card) the window, still without data, shows its first frame
after 0.15 s while the PC is 45% to 75% busy, and after 0.28 s (slowest 0.54 s) while every processor is in
use; each figure is the median of ten starts. In a direct comparison at about 65% load it took 0.12 to
0.13 s, against 0.48 to 0.68 s with the driver first: three rounds of six starts each, in turn. Loading the
driver at the same time as the first frame was tested in a prototype: it delayed that frame to a median of
256 ms, because Windows lets only one thread load libraries at a time.

Two patched crates make this possible: [vendor/README.md](../vendor/README.md).

## Administrator rights (*planned*)

The window will run without them, also when somebody starts the app as administrator. Some data and actions
need them, so they will live in separate programs that are installed only when the user asks:

- They sit in `Program Files`, where normal programs cannot replace them.
- The service accepts a fixed list of requests, each with a checked format. It writes no files.
- An action on a process of another user or of Windows needs one approval by Windows (UAC) for each run
  of the app.
- These programs are built to stop at the first unexpected state (`panic = "abort"`). The app itself is
  built with unwinding, also today, so that one failing reader does not close the window.
