### Tasklumen, texts of the interface that stand in the pictures and in no other document.
### The sentences are in rules.md 6.2, everything below a sentence is in proof.md. Where this file and proof.md differ, proof.md wins.
### Style: short, plain, sentence case, no exclamation mark, no blame. A button says what happens when it is pressed.
### Values arrive formatted, with their unit. $count is a number, for the plural.

## Navigation and title bar

nav-now = Now
nav-processes = Processes
nav-performance = Performance
nav-history = App history
nav-startup = Startup apps
nav-users = Users
nav-details = Details
nav-services = Services
nav-settings = Settings
nav-fold = Show only icons
nav-unfold = Show names
search = Search processes
search-history = Search apps
search-startup = Search startup apps
search-users = Search users
search-services = Search services
search-settings = Search settings
search-short = Search
search-clear = Clear search
window-minimize = Minimize
window-maximize = Maximize
window-restore = Restore
window-close = Close

## Resources. The same five words everywhere.

resource-processor = Processor
resource-memory = Memory
resource-disk = Disk
resource-network = Network
resource-graphics = Graphics

## Now

also = Also:
now-others = all others
now-free = free
now-recommended = recommended
now-now = now
now-ago = { $seconds } s ago
now-hour = The last hour, minute by minute
now-hour-event = { $time } { $title }, { $length }
now-asked = Asked. { $app } may be waiting for your answer.
now-closed = { $app } has closed.
evidence-open = Show what was measured
evidence-title = What was measured
evidence-reading = Reading
evidence-value = Value
evidence-limit = Limit
evidence-held = Held for


## The pictures on Now: their headings, and the words at a line. line-busy, line-low, line-slow and line-full are in proof.md 11.

chart-speed = Speed in the last minute
chart-network = The network in the last minute
chart-network-loss = Data sent again in the last minute
chart-interrupts = Signals from hardware in the last minute
chart-latency = Time for each request in the last minute
chart-graphics = The graphics card in the last minute
chart-graphics-memory = Graphics memory
chart-memory-since = Memory of { $app } since { $time }
chart-space = Free space on drive { $drive }
line-normal-speed = Normal speed
line-interrupts = Too many from here: { $limit }
line-loss = Unreliable from here: { $limit }
device-disk = Disk { $drive }

## One minute is recorded

now-recording = { $count } of { $total } seconds recorded
now-recording-stop = Stop
now-recording-show = Show the recording
now-recording-save = Save as a file

## Cooling tips, the page behind the button of throttle-heat

cooling-title = Cooling tips
cooling-surface = Put the PC on a hard, flat surface, so that air can get in.
cooling-vents = Clean the dust from the vents.
cooling-fan = Check that the fan is turning.
cooling-apps = Close the busiest apps until the PC has cooled down.

## Processes

processes-count = { $count ->
    [one] { $count } process
   *[other] { $count } processes
}
processes-none = { $count ->
    [one] { $count } process is using { $size } of memory.
   *[other] { $count } processes are using { $size } of memory.
}
processes-selected = { $count ->
    [one] { $app } is using { $size } of memory.
   *[other] { $app } is using { $size } of memory in { $count } processes.
}
processes-selected-one = { $name } (PID { $pid }) is using { $size } of memory.
processes-selected-many = { $count } apps are using { $size } of memory together.
processes-found = { $count ->
    [0] Nothing matches “{ $text }”.
    [one] { $count } process matches “{ $text }”.
   *[other] { $count } processes match “{ $text }”.
}
processes-hits = { $hits } of { $total }
processes-show-all = Show all { $count } processes
processes-ask-close = Ask to close
processes-ask-close-many = Ask { $count } apps to close
processes-ask-none = It has no window that could close.
processes-ask-not = Tasklumen cannot ask this app to close.
processes-end = End task
processes-end-many = End { $count } tasks
processes-run = Run new task
processes-columns = Choose columns
processes-part-of-windows = Part of Windows
processes-name = Name
processes-group-apps = Apps
processes-group-background = Background
processes-group-windows = Windows
processes-more = { $count } more, each under { $size }
processes-shared = Drivers and shared memory
role-page = Page
role-extension = Extension
role-graphics = Graphics
role-network = Network
role-storage = Storage
role-audio = Sound
role-video = Video
role-printing = Printing
role-crash-reports = Crash reports
role-helper = Helper
processes-state-efficiency = Efficiency mode
processes-state-paused = Paused
processes-state-not-responding = Not responding
processes-state-update = Installing an update

## The menu of a row, and the question before "End task"

menu-ask-close = Ask to close
menu-end = End task
menu-end-tree = End task and everything it started
menu-efficiency-on = Turn on efficiency mode
menu-efficiency-off = Turn off efficiency mode
menu-details = Show details
menu-file = Open file location
menu-copy = Copy name and PID
end-title = End { $app }?
end-title-many = End { $count } tasks?
end-text = It cannot ask you to save. Unsaved work is lost.
end-text-many = They cannot ask you to save. Unsaved work is lost.
end-text-windows = This is part of Windows. Windows may stop working or restart.
end-cancel = Cancel
end-failed = { $app } could not be ended. Windows does not allow this.
efficiency-failed = Efficiency mode of { $app } could not be changed. Windows does not allow this.
file-failed = The program file of { $app } could not be shown.

## A value that cannot be read: a dash, and these words on hover, on focus and for the screen reader

missing-title = { $reading } cannot be read
missing-not-sampled = Measuring
missing-not-supported = Not available on this PC
missing-needs-service = Needs the Tasklumen service
missing-access-denied = Windows does not allow this
missing-source-failed = Could not be read
missing-paused = Paused to save power
missing-partial-title = At least { $value }
missing-partial = { $count ->
    [one] { $count } process cannot be read: { $reason }
   *[other] { $count } processes cannot be read: { $reason }
}

## Performance

range-minute = 1 minute
range-ten-minutes = 10 minutes
range-hour = 1 hour
range-day = 24 hours
range-later = Longer times come with the history of the last 30 days.
performance-stat = Lowest { $low }, average { $mean }, highest { $high }
performance-busiest = Busiest right now
performance-show-processes = Show in Processes
performance-cores = { $cores } cores, two threads each
performance-cores-plain = { $cores } cores
performance-cores-fast = { $cores } fast cores
performance-cores-efficient = { $cores } efficient cores
performance-cores-note = The line above a column is the highest load of the last minute.
performance-nothing = No reading in this time
performance-network-service = Which app uses the network can be shown only with the Tasklumen service.
performance-wifi = Show Wi-Fi name and signal
performance-map = What is in memory
performance-map-rest = { $count } more
performance-map-free = Free
performance-map-shared = Drivers, shared
fact-speed = Speed
fact-base-speed = Base speed
fact-processes = Processes
fact-threads = Threads
fact-handles = Handles
fact-uptime = Running for
fact-cache = Cache L1, L2, L3
fact-temperature = Temperature
fact-available = Available
fact-cached = Cached
fact-committed = Committed
fact-read-back = Read back from disk
fact-paged-pool = Paged pool
fact-non-paged-pool = Non-paged pool
fact-slots = Slots used
fact-answer-time = Answer time
fact-free-space = Free space
fact-type = Type
fact-read = Read
fact-written = Written
fact-in-use = In use
fact-received = Received
fact-sent = Sent
fact-link-speed = Speed of the link
fact-adapter = Adapter
fact-ipv4 = IPv4 address
fact-ipv6 = IPv6 address
fact-graphics-memory = Graphics memory
fact-fan = Fan
fact-power = Power

services-title = { $running } of { $count } services are running.
services-is-running = { $name } is running.
services-is-stopped = { $name } is stopped.
services-is-starting = { $name } is starting.
services-is-stopping = { $name } is stopping.
services-is-paused = { $name } is paused.
services-count = { $count ->
    [one] { $count } service
   *[other] { $count } services
}
services-name = Name
services-what = What it does
services-state = State
services-starts = Starts
services-pid = PID
services-start = Start
services-stop = Stop
services-restart = Restart
services-need = Starting and stopping a service needs the Tasklumen service, which this version does not connect yet.
services-reading = Reading the services…
services-failed = The services could not be read.
services-unchanged = Nothing on this PC was changed.
services-no-pid = There is no PID. This service is not running.
services-no-description = There is no description. The maker of this service did not write one.
service-running = Running
service-stopped = Stopped
service-starting = Starting…
service-stopping = Stopping…
service-paused = Paused
service-pausing = Pausing…
service-resuming = Resuming…
service-start-automatic = Automatic
service-start-delayed = Automatic, delayed
service-start-manual = When needed
service-start-disabled = Turned off
startup-title = { $count ->
    [0] No app starts with Windows.
    [one] One app starts with Windows.
   *[other] { $count } apps start with Windows.
}
startup-count = { $count ->
    [one] { $count } entry
   *[other] { $count } entries
}
startup-reading = Reading the apps that start with Windows…
startup-failed = The apps that start with Windows cannot be read.
startup-nothing = No app starts with Windows.
startup-on = Start with Windows
startup-off = Do not start
startup-name = Name
startup-impact = Slows the start
startup-publisher = Publisher
startup-starts = Starts
startup-high = High
startup-medium = Medium
startup-low = Low
startup-is-on = On
startup-is-off = Off
startup-task = Scheduled task
startup-package = App from the Store
startup-later = Switching an app on or off comes with a later version.
startup-admin = Only an administrator can switch this one.
startup-no-impact = How much it slows the start is not known.
startup-no-publisher = The publisher is not known.
users-title-you = { $name } is using { $size } of memory in { $count ->
    [one] one process
   *[other] { $count } processes
}.
users-title-away = { $name } is signed in but away, and uses { $size } of memory.
users-title-other = { $name } is signed in too, and uses { $size } of memory.
users-title-windows = Windows and services use { $size } of memory in { $count ->
    [one] one process
   *[other] { $count } processes
}.
users-title-alone = Only you are signed in to this PC.
users-session = Session { $id }
users-you = You
users-disconnected = Disconnected
users-windows = Windows and services
users-more = { $count ->
    [one] one more process
   *[other] { $count } more processes
}
users-name = Name
users-signed-in = Signed in
users-cpu = Processor
users-memory = Memory
users-disk = Disk
users-network = Network
users-disconnect = Disconnect
users-sign-out = Sign out
users-later = Disconnecting and signing out come with a later version.
users-no-signin = The sign-in time cannot be read.
users-no-cpu = The processor use cannot be read.
users-no-disk = The disk use cannot be read.
users-no-net = The network use cannot be read.
details-title = { $name }, PID { $pid }, is using { $size } of memory.
details-title-all = { $count } processes are using { $size } of memory.
details-none = No process matches “{ $filter }”.
details-name = Name
details-pid = PID
details-status = Status
details-user = User
details-cpu = Processor
details-memory = Memory, MB
details-cpu-time = Processor time
details-running = Running
details-suspended = Suspended
details-not-responding = Not responding
details-efficiency = Efficiency mode
details-no-user = The user cannot be read.
details-no-cpu = The processor use cannot be read.
value-of = { $value } of { $total }
value-per-second = { $count } per second
value-active = { $pct } busy
value-uptime = { $days } days { $hours } h

## Settings, the group History (system-surfaces.md 2.3). A change works at once; there is no "Save".

settings-history = History
settings-keep = Keep a history on this PC
settings-keep-text = Names of apps and what they used. No window titles and no names of files. Nothing is sent.
settings-keep-for = Keep for
# $size: the size of the file, with its unit.
settings-keep-for-text = The file is { $size } now. It is not encrypted: programs that run under your account can read it.
settings-keep-for-no-size = It is not encrypted: programs that run under your account can read it.
settings-days = { $days ->
    [one] { $days } day
   *[other] { $days } days
}
settings-pause = Pause the history
settings-pause-text = Nothing is recorded until then. Look back shows a gap.
settings-pause-hour = 1 hour
settings-pause-tomorrow = Until tomorrow
# { $time } is a time of day, such as 15:32.
settings-paused = The history is paused until { $time }
settings-paused-tomorrow = The history is paused until tomorrow
settings-go-on = Go on
settings-not-recorded = Apps that are not recorded
settings-not-recorded-none = None. What such an app uses goes only into the sum of all other apps, also what it used before.
settings-not-recorded-text = What they use goes only into the sum of all other apps. Their names are kept only in the settings file.
settings-not-recorded-add = Add an app
settings-not-recorded-again = Record again
settings-not-recorded-choose = The apps of the last 30 days
settings-not-recorded-reading = Reading the apps…
settings-not-recorded-nothing = No app has been recorded in the last 30 days.
# { $app } is the name of the app.
ask-not-record = Stop recording { $app }?
ask-not-record-text = What it used so far goes into the sum of all other apps and cannot be shown by itself again, and what Tasklumen found about it is deleted. Its name stays only in the settings.
ask-not-record-button = Stop recording
settings-copy = Save a copy
settings-copy-text = A file for a table or a program. It goes only where you save it.
settings-copy-button = Save
settings-copy-saving = Saving the copy…
# { $file } is the name of the file, without its folder.
settings-copy-saved = Saved as { $file }.
settings-copy-saved-table = Saved as { $file }. A name that ends in .json saves everything, for a program.
settings-copy-empty = Nothing has been recorded yet.
# { $why } is what Windows said.
settings-copy-failed = The copy was not saved: { $why }
settings-delete = Delete history
settings-delete-text = Deleted history cannot be brought back.
settings-delete-off = There is no history while it is off.
settings-deleting = The deletion is still being finished.
settings-deleted = History deleted.
settings-last-hour = Last hour
settings-last-day = Last day
settings-delete-all = Delete all
settings-cancel = Cancel

## The questions before history is deleted. "Cancel" comes first and has the focus, so Enter never deletes.

ask-delete-all = Delete all history?
ask-delete-all-text = { $days ->
    [one] The history of the last day is removed from this PC. It cannot be brought back. Your settings stay.
   *[other] The history of the last { $days } days is removed from this PC. It cannot be brought back. Your settings stay.
}
ask-delete-hour = Delete the history of the last hour?
ask-delete-day = Delete the history of the last 24 hours?
ask-delete-part-text = It cannot be brought back. Your settings stay.
ask-delete-button = Delete
ask-turn-off = Turn off the history?
ask-turn-off-text = { $days ->
    [one] The history of the last day is removed from this PC, and from now on nothing is kept. It cannot be brought back.
   *[other] The history of the last { $days } days is removed from this PC, and from now on nothing is kept. It cannot be brought back.
}
ask-turn-off-button = Turn off

## App history (system-pages.md 2.1): what each app used over whole days. "Approximate" is part of the label, because the time is added up from samples.

history-today = Today
history-clear = Clear history
history-name = Name
history-apps = { $count ->
    [one] { $count } app
   *[other] { $count } apps
}
history-cpu = Processor time, approximate
history-io = Read and written
history-net = Network
history-more = { $count ->
    [0] Other apps and parts of Windows
    [one] { $count } more app or part of Windows
   *[other] { $count } more apps and parts of Windows
}
history-no-net = Network use cannot be read. It needs the Tasklumen service, which was not running while this app was used.
history-net-part = Network use was measured only while the Tasklumen service ran.
history-nothing = { $days ->
    [1] Nothing recorded yet for today.
   *[other] Nothing recorded yet for the last { $days } days.
}
history-off = There is no history while it is off. It can be turned on in Settings.
history-since = Recorded on this PC since { $day } { $month ->
    [1] January
    [2] February
    [3] March
    [4] April
    [5] May
    [6] June
    [7] July
    [8] August
    [9] September
    [10] October
    [11] November
   *[12] December
}. Nothing from before that is known.

## Look back (system-surfaces.md 2.2). <b>...</b> is the number that the title stresses.

look-title-hour = { $count ->
    [0] Nothing slowed your PC down in the last hour.
    [one] Something slowed your PC down <b>once</b> in the last hour.
   *[other] Something slowed your PC down <b>{ $count } times</b> in the last hour.
}
look-title-day = { $count ->
    [0] Nothing slowed your PC down in the last 24 hours.
    [one] Something slowed your PC down <b>once</b> in the last 24 hours.
   *[other] Something slowed your PC down <b>{ $count } times</b> in the last 24 hours.
}
look-title-week = { $count ->
    [0] Nothing slowed your PC down in the last 7 days.
    [one] Something slowed your PC down <b>once</b> in the last 7 days.
   *[other] Something slowed your PC down <b>{ $count } times</b> in the last 7 days.
}
look-title-month = { $count ->
    [0] Nothing slowed your PC down in the last 30 days.
    [one] Something slowed your PC down <b>once</b> in the last 30 days.
   *[other] Something slowed your PC down <b>{ $count } times</b> in the last 30 days.
}
look-off = Look back needs the history.
look-open-settings = Open Settings
look-back = Back
look-yesterday = Yesterday
look-at-yesterday = { $time } yesterday
look-date = { $day } { $month ->
    [1] January
    [2] February
    [3] March
    [4] April
    [5] May
    [6] June
    [7] July
    [8] August
    [9] September
    [10] October
    [11] November
   *[12] December
}
look-seconds = { $seconds } s
look-minutes = { $minutes } min
look-hours = { $minutes ->
    [0] { $hours } h
   *[other] { $hours } h { $minutes } min
}
look-gap-times = { $from } to { $to }
look-gap-off = The PC was off
look-gap-asleep = The PC was asleep
look-gap-paused = The history was paused
look-gap-not-running = Tasklumen was not running
look-gap-unknown = Nothing was measured here
look-said = What Tasklumen said at { $time }
look-when = From { $from } to { $to }, { $length }.
look-show-app = Show { $app } in Processes
look-app-gone = { $app } is not running now.
look-open = Look back

## Themes, in Settings. The names of the six further themes are names and are not translated.

theme-title = Theme
theme-windows = Same as Windows
theme-light = Light
theme-dark = Dark
theme-accent = Use the accent color of Windows
theme-contrast = A contrast theme of Windows is on. It is used instead of this choice.
theme-replaced = { $count ->
    [one] { $count } color was replaced, because it was hard to read: { $names }
   *[other] { $count } colors were replaced, because they were hard to read: { $names }
}
theme-refused = This file is not a Tasklumen theme.

## For the screen reader only

a11y-column = { $app }, { $value }
a11y-column-lit = { $app }, { $value }, named in the sentence
a11y-others = All others together, { $value }
a11y-free = Free, { $value }
a11y-reading = { $resource }, { $value }
a11y-reading-of = { $resource }, { $pct }, { $value } of { $total }
a11y-reading-over = { $resource }, { $value }, above its mark of { $limit }
a11y-series = { $title }. Now { $now }, lowest { $low }, highest { $high }.
a11y-series-limit = { $title }. Now { $now }, lowest { $low }, highest { $high }. The mark is at { $limit }.
a11y-hour = The last hour. { $count ->
    [0] No minute was above the line.
    [one] { $count } minute was above the line.
   *[other] { $count } minutes were above the line.
}
a11y-tile = { $app }, { $value } of { $total }
a11y-sorted = Sorted by { $column }, largest first
a11y-sorted-up = Sorted by { $column }, smallest first

## The names of groups that are parts of Windows
title-shared-host = Service host ({ $count } services)
title-virtual-machines = Virtual machines
