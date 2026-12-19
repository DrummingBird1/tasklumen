# Roadmap

What comes next, in order. Nothing here is a promise and there are no dates. This file is the only
roadmap: there is no separate project board.

## Done

- [x] Proof that the plan works: a window in about 0.1 s, Hebrew from right to left, a demo in the
  browser
- [x] Repository, and automated checks on x64 and ARM64
- [x] A first window. If it cannot open, Windows Task Manager opens instead
- [x] **Data engine.** Processes, processor, memory, disks, network and graphics, compared with the
  counters of Windows
- [x] **"Why is it slow?"** Twelve rules, each with evidence and a confidence, tested with a simulated
  PC, also a healthy one, so that it does not cry wolf
- [x] **Design** in light and dark, as Windows is set
- [x] **The Now screen and six pages of Task Manager:** processes, performance, startup apps, users,
  details and services
- [x] **Setup and a portable copy**, for x64 and ARM64
- [x] **First public beta**, 0.1.0-beta.1
- [x] **Second beta**, 0.1.0-beta.2: a history of 30 days, with App history, Look back and its
  settings

## Next

1. **History.** The last 30 days on your PC: app history, Look back and their settings, with a
   pause, apps that are not recorded and a copy to save, are there; next is the line on the first
   run that says that a history is kept.
2. **More of the app.** Search for files and ports, the command palette, the tray, the widget and the
   `tl` command. Actions that are shown but off today, such as starting a service or switching a
   startup app.
3. **An install for one user**, without an administrator.
4. **The optional service** for data that needs administrator rights, and the replacement of
   Ctrl+Shift+Esc. Both are off until you turn them on.
5. **Updates** that install themselves, signed with our own key.
6. **Languages and accessibility.** Nine languages, keyboard, screen reader. High contrast and themes.
7. **1.0**, then winget and a code signature.

Recordings of real PCs for the rules are still missing; the betas help with them.

## Release gates

A release has to meet these on a real PC:

| What | Limit |
|---|---|
| Start until real data is on the screen | 0.5 s (median of 10) |
| Processor use with the window open | 1% of the whole processor |
| Processor use in the tray | 0.1% |
| Change of page | 50 ms |
| Memory after 8 hours | no steady growth |

## Not planned

- A driver. Some values, such as the processor temperature on many PCs, therefore stay unavailable.
- Accounts, ads or usage statistics.
- Ending or changing anything without being asked.
