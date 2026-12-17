# Roadmap

What comes next, in order. Nothing here is a promise and there are no dates. This file is the only
roadmap: there is no separate project board.

## Now: foundation

- [x] Proof that the plan works: a window in about 0.1 s, Hebrew from right to left, a demo in the
  browser
- [x] Repository
- [x] A first window, without data. If it cannot open, Windows Task Manager opens instead
- [x] Automated checks on x64 and ARM64

## Next

1. **Data engine.** Processes, processor, memory, disks, network and graphics, compared with the
   counters of Windows. Local history. *Written, not connected to the window yet.*
2. **"Why is it slow?"** Twelve rules, each with evidence and a confidence. Tested with a simulated PC,
   also a healthy one, so that it does not cry wolf. *Written. Recordings of real PCs are still missing.*
3. **Design.** Light, dark and high contrast, themes, the logo.
4. **The app.** The Now screen, the seven pages of Task Manager, search for files and ports, the command
   palette, tray, widget and the `tl` command.
5. **Optional service** for data that needs administrator rights, the replacement of Ctrl+Shift+Esc, and
   the installer. The service and the replacement are off until you turn them on.
6. **Languages and accessibility.** Nine languages, keyboard, screen reader.
7. **Public beta**, also through Scoop. Updates are signed with our own key. The programs have no code
   signature yet, so Windows will warn at the first start.
8. **1.0**, then winget and a code signature.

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
