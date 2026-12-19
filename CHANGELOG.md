# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-beta.2] - 2026-12-19

The second beta: a history of the last 30 days, kept only on this PC. App history and Look back
show it, and Settings turns it off, pauses it, leaves apps out, saves a copy or deletes it. The tray,
the command palette, other languages and updates that install themselves come in later versions; the
[roadmap](https://github.com/solvaris-studio/tasklumen/blob/main/ROADMAP.md) has the order.

Measured on one PC with Windows 11 x64 and the release build, while another program used about a
quarter of the processor: real data is on the screen 279 ms after the start (median of 10 warm
starts), a page changes in 5 ms (median of 108 changes, at most 40 ms), and the open window, keeping
its history, uses 0.11% of the processor (5 minutes). In four runs right after a long build, 5 of 72
changes of page took 52 to 127 ms. The release gate asks for 8 hours of memory without growth; that
run comes before 1.0.

### Added

- Tasklumen keeps a history of the last 30 days in `%LOCALAPPDATA%\Tasklumen\history.db`, or
  beside a portable copy. It writes once a minute while the window is open, and before the PC
  sleeps or Tasklumen ends.
- The page App history, after Performance: what each app used today, in 7 days or in 30 days,
  the largest first. Processor time with a ruler, what was read and written, and the network
  where the Tasklumen service measured it. The apps after the twentieth add up in one row, and
  the page says since when anything was recorded. "Clear history" asks first. Days begin at
  midnight UTC, as the history keeps them. `--page history` opens it.
- Look back, a page behind Now: how often something slowed the PC down in the last hour, 24 hours,
  7 days or 30 days, and how close each part of that time came to slow, as columns below and above a
  line. Times without data stay empty and say why: the PC was off or asleep, the history was paused,
  or Tasklumen was not running. The list names each finding with its app and length, newest first,
  and longer gaps as quiet rows. A finding shows what Tasklumen said then, when and how long, and a
  link to its app if it still runs. Left and Right go from one finding to the next. Esc, Alt+Left
  and the back button of the mouse return to Now. `--page look-back` opens it.
- On a calm PC, Now shows the last hour minute by minute, with its last finding as a link. A click
  on the picture opens Look back over the hour.
- Settings, at the bottom of the list of pages, with the group History: keep a history or not,
  keep it for 1, 7 or 30 days, and delete the last hour, the last day or all of it. Every deletion
  asks first, with "Cancel" as the main button, and turning the history off deletes its file. A
  change works at once and is kept in `settings.json` beside the history. Ctrl+Tab reaches
  Settings as the last page.
- Settings can pause the history for an hour or until tomorrow. Nothing is recorded meanwhile,
  Look back shows the gap as "The history was paused", and the row says until when, with "Go on".
  The pause lasts when Tasklumen starts again, and ends by itself.
- "Save a copy" in Settings writes the history to a file the user chooses, and nowhere else. It
  is a table (CSV) with a row for each minute of the last 7 days and each 5 minutes before, with
  what was found then. A name that ends in .json gets everything for a program: the readings, the
  findings with what Tasklumen said, the gaps and why, and what each app used on each day.
- "Apps that are not recorded" in Settings: an app chosen there, after a question, is kept only
  in the sum of all other apps, also for what it used before, and what Tasklumen found about it is
  deleted from the history. Its name stays only in the settings file. "Record again" takes it off
  the list; its past stays with the others.

### Changed

- There is one Tasklumen for each user. Starting it again brings the open window to the front,
  restores it if it was minimized, and opens the page that was asked for, instead of opening a
  second window.

### Fixed

- After an installation for all users, opening Tasklumen from the Start menu, or with
  Ctrl+Shift+Esc once it replaces Windows Task Manager, also opened Windows Task Manager 5 seconds
  later.
- On a PC whose graphics card counts its busy time from below zero, such as one NVIDIA GeForce RTX
  4070 SUPER, the load of the engine that draws was shown as missing.

## [0.1.0-beta.1] - 2026-12-19

The first public beta: the Now screen and six of the pages of Task Manager. App history, the tray,
the widget, the command palette, other languages and updates that install themselves come in later
versions; the [roadmap](https://github.com/solvaris-studio/tasklumen/blob/main/ROADMAP.md) has the
order.

Measured on one PC with Windows 11 x64 and the release build: real data is on the screen 228 ms
after the start (median of 10 warm starts), a page changes in 7 ms (median of 42 changes, at most
17 ms), the open window uses 0.07% of the processor, and memory stayed at about 100 MB for 4 hours
without growing. The release gate asks for 8 hours; that run comes before 1.0.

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
  with the way that loses nothing as the main button. For a part of Windows the button row shows
  why it stays; the menu and Delete still ask, with a warning of what Windows may do.
- The window has its own title bar: the finding in a few words, which leads to Now, the search
  field and the buttons of Windows. Ctrl+F or typing filters Processes by name, publisher or PID;
  Esc clears it.
- The window is laid out in the direction of its texts, not of the language of Windows.
- Keys on Processes: arrows, Home, End and Page up/down move the selection; the arrow to the right
  opens an app, the arrow to the left closes it; letters start the filter; Delete asks before
  "End task"; Ctrl+C copies the name and the PID. In the question, Enter presses the button that
  loses nothing and Esc closes it. Ctrl+Tab and Ctrl+Shift+Tab turn the pages.
- A menu on each row of Processes, from a right click or Shift+F10: "Ask to close", "End task", "End
  task and everything it started", efficiency mode on or off, "Open file location" and "Copy name
  and PID". What cannot be done for the row is greyed out, not hidden.
- `--demo-keys "down shift-f10"` presses keys in a demo by itself, for pictures of what they open.
- The page Performance: every processor, memory, disk, adapter and graphics card with its reading
  and the sentence about it, the last minute as a chart with the line from which a rule counts,
  its facts with the reason for each one that cannot be read, the busiest apps, the cores, and the
  memory map. Only the last minute for now: the longer times come with the history.
- The page Services: every service of Windows by name, with what it does, its state, how it starts
  and its PID, and a title about the selected one. Start, Stop and Restart are shown but off until
  the Tasklumen service is connected.
- The page Details: one row for each process with its PID, status, user, processor, memory and
  processor time, sorted by a click on a head, with the totals above. The search field filters it
  by name, description or PID, and End task asks first, as on Processes.
- The page Users: one row for each person who is signed in, and one for Windows and services, with
  processor, memory on a ruler, disk and network; together they add up to the PC. An opened person
  shows their apps, largest first. Disconnect and Sign out are shown but off for now.
- The page Startup apps: the apps that start with Windows, then those that do not, each with how
  much it slows the start, its publisher and whether it starts. The list is read again each time
  the page opens. The switches are shown but off for now.
- Setup and the portable ZIP for x64 and ARM64, each with the licenses of Tasklumen and of the
  libraries inside it. Setup installs for everybody on the PC; an install for one user only comes
  when the app can remove that copy again. It does not ask about updates yet, because the app does
  not look for them yet.
- `--page-bench` turns every page twice with Ctrl+Tab once real data is on the screen, and prints
  how long each change took until its frame was drawn.
