# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Nothing has been released yet.

### Added

- The window shows what the PC is doing: one sentence that says what slows it down, and the load of the
  processor, memory, disk, network and graphics.
- Under the sentence: why it is true, how sure Tasklumen is, one button with what it does, and a
  picture of the apps or of the last minute. The app the sentence names is lit.
- The colours and type of the design, in light and dark as Windows is set.
- `--demo <story>` shows a simulated PC instead of this one, for pictures that show nothing private.
- A list of pages at the start of the window, and the page Processes: the apps by section, sorted by any
  column with bars, the app of the finding lit, and an app's processes one click away.
- `--page processes` opens the window on Processes.
- On Processes, "Ask to close" and "End task" for the selected app or process. "End task" asks first,
  with the way that loses nothing as the main button. Parts of Windows are not ended from here.
- The window has its own title bar: the finding in a few words, which leads to Now, the search
  field and the buttons of Windows. Ctrl+F or typing filters Processes by name, publisher or PID;
  Esc clears it.
- The window is laid out in the direction of its texts, not of the language of Windows.
- Keys on Processes: arrows, Home, End and Page up/down move the selection; the arrow to the right
  opens an app, the arrow to the left closes it; letters start the filter; Delete asks before
  "End task"; Ctrl+C copies the name and the PID. In the question, Enter presses the button that
  loses nothing and Esc closes it. Ctrl+Tab and Ctrl+Shift+Tab turn the pages.
