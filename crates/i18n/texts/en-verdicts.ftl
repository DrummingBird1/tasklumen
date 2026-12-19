### The sentences of rules.md 6.2, word for word, with the marks that the layout needs. The words are not changed here.
###
### <lit>...</lit>  the subject. It carries the lit line. Every sentence that can be a headline has exactly one.
###                 It is the app if the sentence names one, else the word for the resource, else the beginning of the sentence.
###                 An app that is only likely (disk-busy-likely) is not the subject: an estimate is never lit.
### { $app }          needs no mark outside <lit>: the name of an app is weight 600 and can be clicked wherever it stands.
### <res>...</res>  the word for the resource. Weight 600, a thin quiet line, a click opens its page in Performance.
### <b>...</b>      a number that a title stresses (Look back): weight 600, nothing else.
### <br/>           the line breaks here, so that the phrase with the subject starts a line. In plain text it is a space
###                 (nothing in Japanese and Chinese).
###
### A sentence that begins with its subject needs no <br/>. A translation keeps the same marks, in its own order.
### In a language that puts a noun before the name, <br/> stands before the noun and <lit> around the name alone.

### $limit: a limit with its unit. $name, $title, $what, $names: names, do not inflect. $down, $up: speeds with their unit.

verdict-checking = Checking what your PC is doing…
verdict-calm = Your PC is running normally.<br/>Nothing we can measure is slowing it down.
verdict-calm-with-note = Your PC is running normally.<br/>Good to know:
verdict-unsure-normal = We can't tell what feels slow. Processor, memory and disk all look normal.
verdict-unsure-busy = Your PC is busy, but no single reason stands out.
verdict-unsure-missing = { $count ->
    [one] We can't be sure: { $count } reading is not available right now.
   *[other] We can't be sure: { $count } readings are not available right now.
}
verdict-unsure-back = We can't be sure yet: some readings were missing until a moment ago.

mem-low-named = Your PC is low on <res>memory</res>: { $free } of { $total } is free.<br/><lit>{ $app }</lit> is using the most, { $size }.
mem-low-growing = Your PC is low on <res>memory</res>.<br/><lit>{ $app }</lit> has grown from { $from } to { $to }.
mem-low = Your PC is low on <lit>memory</lit>: { $free } of { $total } is free.
mem-commit = Your PC has almost run out of <lit>memory</lit>, including the space on disk used as extra memory.
mem-commit-event = Your PC almost ran out of <lit>memory</lit> in the last few minutes.
mem-growing-minutes = { $minutes ->
    [one] <lit>{ $app }</lit> keeps using more <res>memory</res>: from { $from } to { $to } in { $minutes } minute.
   *[other] <lit>{ $app }</lit> keeps using more <res>memory</res>: from { $from } to { $to } in { $minutes } minutes.
}
mem-growing-hours = { $hours ->
    [one] <lit>{ $app }</lit> keeps using more <res>memory</res>: from { $from } to { $to } in { $hours } hour.
   *[other] <lit>{ $app }</lit> keeps using more <res>memory</res>: from { $from } to { $to } in { $hours } hours.
}

cpu-named = The <res>processor</res> is { $pct } busy.<br/><lit>{ $app }</lit> is using { $share }.
cpu-foreground = <lit>{ $app }</lit> is working hard: it is using { $share } of the <res>processor</res>.
cpu-many = { $count ->
    [one] <lit>The processor</lit> is { $pct } busy. { $count } app is doing most of the work.
   *[other] <lit>The processor</lit> is { $pct } busy. { $count } apps share most of the work.
}
cpu-busy = <lit>The processor</lit> is { $pct } busy.
cpu-driver = <lit>The processor</lit> is busy handling signals from hardware. A device or its driver may need attention.

disk-busy-named = The <res>disk</res> is fully busy.<br/><lit>{ $app }</lit> is reading and writing the most, { $speed }.
disk-busy-likely = <lit>The disk</lit> is fully busy.<br/>{ $app } appears to be reading and writing the most.
disk-busy = <lit>The disk</lit> is fully busy, so opening apps and files takes longer.
disk-slow = <lit>A disk</lit> is answering very slowly: each request takes { $latency }.
disk-silent = <lit>A disk</lit> is not answering. Apps that need it have to wait.

throttle-heat = <lit>Your PC</lit> is hot and has slowed itself down to { $pct } of its normal speed.
throttle-power = The PC is holding the <lit>processor</lit> to { $pct } of its normal speed.
throttle-saver = <lit>Your PC</lit> is saving power, so it runs slower.

update-installing = <lit>Windows</lit> is installing updates.<br/>It is using { $pct } of the <res>processor</res>.
update-installing-disk = <lit>Windows</lit> is installing updates.<br/>It is doing { $pct } of the <res>reading and writing</res>.
update-maintenance = <lit>Windows</lit> is doing update maintenance.<br/>It is using { $pct } of the <res>processor</res>.
update-maintenance-disk = <lit>Windows</lit> is doing update maintenance.<br/>It is doing { $pct } of the <res>reading and writing</res>.
update-running = <lit>Windows</lit> is installing updates.

av-scan = <lit>Windows Security</lit> is scanning your files.<br/>It is using { $pct } of the <res>processor</res>.
av-scan-disk = <lit>Windows Security</lit> is scanning your files.<br/>It is doing { $pct } of the <res>reading and writing</res>.
av-scan-plain = <lit>Windows Security</lit> is scanning your files.
av-busy = <lit>Windows Security</lit> is using { $pct } of the <res>processor</res>.

gpu-busy = The <res>graphics card</res> is { $pct } busy.<br/><lit>{ $app }</lit> is using the most.
gpu-busy-generic = <lit>The graphics card</lit> is { $pct } busy.
gpu-memory = <lit>Graphics memory</lit> is almost full: { $size } of { $total }.

startup-busy = { $count ->
    [one] <lit>Your PC</lit> is still starting up. { $count } app is opening.
   *[other] <lit>Your PC</lit> is still starting up. { $count } apps are opening.
}

space-critical = <lit>Drive { $drive }</lit> is full: only { $free } is free. Windows may not work well.

net-full = <lit>Your network connection</lit> is fully used, so web pages and downloads may be slow.
net-full-named = Your <res>network connection</res> is fully used.<br/><lit>{ $app }</lit> is using the most, { $speed }.
net-loss = <lit>Your network</lit> is unreliable: { $pct } of the data had to be sent again.
net-offline = <lit>Your PC</lit> is not connected to the internet.

hung-named = <lit>{ $app }</lit> is not responding.
hung-many = { $count ->
    [one] <lit>{ $count } app</lit> is not responding.
   *[other] <lit>{ $count } apps</lit> are not responding.
}

## Only ever an "also" line. No subject, so no <lit>. The name of an app ({ $app }) can be clicked as everywhere.

cpu-one-core = { $app } is fully using one part of the <res>processor</res>. It may not be able to go faster.
disk-busy-other = <res>Drive { $drive }</res> is fully busy.
gpu-own = { $app } is using the full <res>graphics card</res>. This is normal for games and video work.
space-low = <res>Drive { $drive }</res> is almost full: { $free } of { $total } is free.
update-restart = Windows needs a restart to finish installing updates.

### What stands below the sentence, word for word from proof.md. label-early and the labels of buttons are those of rules.md 6.2.

## The reason (proof.md 3). Never with the name of the app, because the sentence has it.

why-easing = This is a little better than before. The message goes away once it stays clearly better.
why-mem-paging = { $count ->
    [one] Windows has to read from the disk instead of memory { $count } time a second. On this PC, memory counts as low when { $limit } or less is free.
   *[other] Windows has to read from the disk instead of memory { $count } times a second. On this PC, memory counts as low when { $limit } or less is free.
}
why-mem-limit = On this PC, memory counts as low when { $limit } or less is free. Apps may then react slowly.
why-mem-low-growing = { $free } of { $total } is free. On this PC, memory counts as low when { $limit } or less is free.
why-mem-commit = { $size } of { $total } is taken, including the extra memory on disk. When nothing is left, apps may not open, or may close without warning.
why-mem-commit-event = Windows reported it. An app may have closed by itself.
why-mem-growing-service = The memory use grew steadily, and almost nothing was given back. A restart of the PC gives this memory back.
why-mem-growing = The app's memory use grew steadily, and almost nothing was given back. For some work that is normal.
why-cpu-foreground = You are using this app right now, so this can be normal. Other apps may have to wait.
why-cpu-most = That is more than all other apps together. Other apps may have to wait.
why-cpu-busy = When the processor is this busy, everything may react slowly.
why-app-unknown = Right now we can't see which app is using the most.
why-cpu-driver-one = One part of the processor spends { $pct } of its time on signals from devices. Normally it is only a few percent.
why-cpu-driver = Signals from devices take { $pct } of the processor's time. Normally it is only a few percent.
why-disk-silent = { $count ->
    [one] The disk has been busy for { $count } second without finishing a request. If this keeps happening, copy your important files to another disk.
   *[other] The disk has been busy for { $count } seconds without finishing a request. If this keeps happening, copy your important files to another disk.
}
why-disk-wait = Each request to the disk takes { $latency }. On this disk, less than { $limit } is normal.
why-disk-likely = Each request to the disk takes { $latency }, and less than { $limit } is normal. Tasklumen can only estimate which app it is.
why-disk-slow = On disk { $drive }, less than { $limit } is normal. If this keeps happening, copy your important files to another disk.
why-disk-slow-plain = On this disk, less than { $limit } is normal. If this keeps happening, copy your important files to another disk.
why-throttle-heat = The processor works more slowly until it has cooled down. Every app runs slower meanwhile.
why-throttle-power-battery = The PC runs on battery, and many laptops are slower then. Connecting the charger may help.
why-throttle-power = Possible reasons are heat, a weak charger, the power settings or a limit set by the maker of the PC.
why-throttle-power-desktop = Possible reasons are heat, the power settings or a limit set by the maker of the PC.
why-throttle-saver = Windows is set to save power. The battery is at { $pct }.
why-throttle-saver-on = Windows is set to save power. You can change this at any time.
why-update-long = This is taking longer than usual. A restart of the PC can help.
why-update = Updates need the PC for a while and then finish by themselves. You can keep working.
why-av-scan = A scan needs the PC for a while and then finishes by itself. You can keep working.
why-av-busy = Windows Security checks every file that apps open or change, so copying or unpacking many files keeps it busy.
why-gpu-shared = No single app uses most of it.
why-gpu-busy-one = Videos and windows on this card may stutter meanwhile. Your PC has another card too.
why-gpu-busy = Meanwhile, videos and other apps may stutter.
why-gpu-memory = When nothing is left, games and videos may stutter.
why-startup = This usually gets better after a few minutes.
why-space = Windows needs free space here for updates and for its own files.
why-space-memory = Windows uses free space here as extra memory.
why-net-full-service = The connection carries { $speed } of { $limit } right now. Which app uses it can be shown only with the Tasklumen service.
why-net-full = The connection carries { $speed } of { $limit } right now.
why-net-loss = Common reasons are a weak Wi-Fi signal, a loose cable or a busy router.
why-net-offline = Check the cable or the Wi-Fi connection. Apps that do not need the internet still work.
why-hung-seconds = { $count ->
    [one] The window has not responded for { $count } second. The app may still finish what it is doing.
   *[other] The window has not responded for { $count } seconds. The app may still finish what it is doing.
}
why-hung-minutes = { $minutes ->
    [one] The window has not responded for { $minutes } minute. The app may still finish what it is doing.
   *[other] The window has not responded for { $minutes } minutes. The app may still finish what it is doing.
}
why-hung-hours = { $hours ->
    [one] The window has not responded for { $hours } hour.
   *[other] The window has not responded for { $hours } hours.
}
why-hung-many = They may still finish what they are doing.
why-unsure-over = Right now processor, memory and disk look normal again.
why-unsure-cpu-one = In the last 20 seconds the processor was { $pct } busy, more than half of it with one app. Other apps may react a little more slowly.
why-unsure-cpu = In the last 20 seconds the processor was { $pct } busy on average. Apps may react a little more slowly.
why-unsure-disk = In the last 20 seconds the disk was busy { $pct } of the time, and each request took { $latency }. Opening and saving files may take longer.
why-unsure-mem = In the last 20 seconds { $free } of { $total } of memory was free. Switching between apps may take longer.
why-unsure-missing = Missing: { $names }.
why-unsure-back = All readings are back. This takes a few more seconds.
why-unsure-speed = But the PC is holding the processor to { $pct } of its normal speed. That may be what you feel.
why-unsure-low = But the processor is { $pct } busy, partly with work that gives way to other apps. That may be what you feel.
why-unsure-also = The line below may have to do with it. If not, record one minute while it feels slow.
why-unsure-normal = If you can, record one minute while it feels slow. Then you can look at every detail.

## The names of missing readings, for $names and for the full list. $names is made of them with list-join.
## Japanese and Chinese use another comma in list-join.

list-join = { $first }, { $second }
reading-processor = processor
reading-memory = memory
reading-disk = disk
reading-network = network
reading-graphics = graphics card
reading-hung = apps that do not respond
reading-services = Windows services
reading-events = Windows events
reading-power = power and speed limits

## How sure (proof.md 4).
## How certain Tasklumen is of its answer. Nothing about security.

sure-high-seconds = { $count ->
    [one] Very sure, measured for { $count } second.
   *[other] Very sure, measured for { $count } seconds.
}
sure-medium-seconds = { $count ->
    [one] Fairly sure, measured for { $count } second.
   *[other] Fairly sure, measured for { $count } seconds.
}
sure-high-minutes = { $count ->
    [one] Very sure, measured for { $count } minute.
   *[other] Very sure, measured for { $count } minutes.
}
sure-medium-minutes = { $count ->
    [one] Fairly sure, measured for { $count } minute.
   *[other] Fairly sure, measured for { $count } minutes.
}
sure-high-hours = { $count ->
    [one] Very sure, measured for { $count } hour.
   *[other] Very sure, measured for { $count } hours.
}
sure-medium-hours = { $count ->
    [one] Fairly sure, measured for { $count } hour.
   *[other] Fairly sure, measured for { $count } hours.
}
sure-high-reported = Very sure, reported by Windows.
sure-medium-reported = Fairly sure, reported by Windows.
sure-early = { $needed ->
    [one] Early result, still measuring: { $count } of { $needed } second.
   *[other] Early result, still measuring: { $count } of { $needed } seconds.
}
sure-early-once = { $count ->
    [one] Early result, measured for only { $count } second.
   *[other] Early result, measured for only { $count } seconds.
}
label-early = Early result, still measuring
label-ended = This was a moment ago, measuring again
measured-seconds = { $count ->
    [one] Measured for { $count } second.
   *[other] Measured for { $count } seconds.
}
measured-minutes = { $count ->
    [one] Measured for { $count } minute.
   *[other] Measured for { $count } minutes.
}
measured-hours = { $count ->
    [one] Measured for { $count } hour.
   *[other] Measured for { $count } hours.
}
checking-progress = { $needed ->
    [one] { $count } of { $needed } second
   *[other] { $count } of { $needed } seconds
}

## The note under the button (proof.md 5), and labels of buttons and links.

note-close-memory = Frees about { $size }. Save your work in it first, not every app asks.
note-close-processor = Frees about { $share } of the processor. Save your work in it first, not every app asks.
note-close = Save your work in it first, not every app asks.
note-reopen = Save your work in it first, not every app asks. Opened again, the app usually needs less memory.
note-hung-explorer = Better wait a little. Ending it also closes the taskbar and the desktop.
note-hung = There you can end the app. Unsaved work is lost then.
note-hung-many = There you can end them. Unsaved work is lost then.
note-processes = Shows all apps, the busiest first.
note-processes-plain = Shows all apps and what they use.
note-startup = There you can choose which apps open when you sign in.
note-settings-update = There you can pause updates.
note-settings-maintenance = There you can see which updates were installed.
note-settings-scan = There you can see the scans of Windows Security.
note-settings-security = There you can see what Windows Security is doing.
note-settings-saver = There you can turn off power saving.
note-settings-storage = There Windows shows what takes up space.
note-settings-network = There you can check the connection.
note-cooling = Shows a few simple things that can help.
note-record = Nothing is sent. The recording is kept only if you save it.
action-ask-close = Ask { $app } to close
action-show-app = Show this app
action-about-service = About the service
action-show-memory = Show what is using memory
action-show-processes = Show apps by use
action-show-details = Show process details
action-show-performance = Show performance
action-show-startup = Show startup apps
action-open-settings = Open Windows settings
action-open-security = Open Windows Security
action-cooling-help = Show cooling tips
action-record = Record one minute on this PC
action-feels-slow = It still feels slow
nav-look-back = Look back

## The picture (proof.md 6).

title-windows-update = Windows Update
title-windows-security = Windows Security
chart-disk = The disk in the last minute
now-in-all = in all
now-no-app = used by no app
now-ago-minutes = { $minutes ->
    [one] { $minutes } min ago
   *[other] { $minutes } min ago
}
now-ago-hours = { $hours ->
    [one] { $hours } h ago
   *[other] { $hours } h ago
}

## The last hour on the calm page (proof.md 7).

now-hour-line = Above this line a PC may feel slow
now-hour-gap-before = Nothing was recorded
now-hour-gap = Tasklumen was not running
now-hour-gap-inside = Nothing was measured here
span-seconds = { $count ->
    [one] { $count } second
   *[other] { $count } seconds
}
span-minutes = { $count ->
    [one] { $count } minute
   *[other] { $count } minutes
}
span-hours = { $count ->
    [one] { $count } hour
   *[other] { $count } hours
}

## Short titles (proof.md 8). They have no tense: they are right for now and for last week.

short-with-app = { $what }: { $app }
short-with-app-likely = { $what }, probably { $app }
short-memory = Memory low
short-commit = Memory almost used up
short-growing = Growing memory use
short-processor = Processor busy
short-driver = Processor busy with devices
short-one-core = One part of the processor fully busy
short-disk = Disk busy
short-drive-busy = Drive { $drive } busy
short-disk-slow = Slow disk
short-heat = Slowed by heat
short-power = Slowed by a power limit
short-saver = Power saving on
short-update = Windows updates
short-restart = Restart needed for updates
short-scan = Security scan
short-security = Windows Security busy
short-graphics = Graphics card busy
short-graphics-memory = Graphics memory almost full
short-startup = PC starting up
short-space-low = Drive { $drive } almost full
short-space = Drive { $drive } full
short-network = Network fully used
short-loss = Unreliable network
short-offline = No internet
short-hung = App not responding
short-hung-many = Apps not responding
short-calm = Running normally
short-unsure = Busy, reason unclear
short-no-reading = Readings missing
short-marked-slow = Marked as slow
short-checking = Checking

## The first line of a Performance page (proof.md 11). <res> is the bold word, here without a line, because the page is
## already open. $name and $drive come from the page.

head-processor-slowed = The <res>processor</res> is { $pct } busy and is held to { $limit } of its normal speed.
head-processor-low = The <res>processor</res> is { $pct } busy, partly with work that gives way to other apps.
head-processor-normal = The <res>processor</res> is { $pct } busy. That is normal.
head-processor = The <res>processor</res> is { $pct } busy.
head-memory-low = Your PC is low on <res>memory</res>: { $free } of { $total } is free.
head-memory-commit = Your PC has almost run out of <res>memory</res>: { $size } of { $total } is taken, including the extra memory on disk.
head-memory-normal = <res>Memory</res>: { $free } of { $total } is free. That is enough.
head-memory = <res>Memory</res>: { $free } of { $total } is free.
head-disk-silent = { $count ->
    [one] <res>Disk { $drive }</res> has been busy for { $count } second without finishing a request.
   *[other] <res>Disk { $drive }</res> has been busy for { $count } seconds without finishing a request.
}
head-disk-plain = <res>Disk { $drive }</res> is busy { $pct } of the time.
head-disk-fast = <res>Disk { $drive }</res> is busy { $pct } of the time and answers fast: { $latency } for each request.
head-disk-normal = <res>Disk { $drive }</res> is busy { $pct } of the time. That is normal.
head-disk = <res>Disk { $drive }</res> is busy { $pct } of the time. Each request takes { $latency }.
head-network-full = <res>{ $name }</res> carries { $speed } of { $limit }.
head-network-loss = <res>{ $name }</res> is unreliable: { $pct } of the data had to be sent again.
head-network = <res>{ $name }</res>: receiving { $down }, sending { $up }.
head-graphics-memory = <res>{ $name }</res> has almost no memory left: { $size } of { $total } is in use.
head-graphics-normal = <res>{ $name }</res> is { $pct } busy. That is normal.
head-graphics = <res>{ $name }</res> is { $pct } busy.
head-missing = <res>{ $name }</res>: no reading right now.

## The lines in the charts (proof.md 11).

line-busy = Very busy from here
line-low = Almost full from here
line-slow = Slow from here: { $limit }
line-full = Counts as full from here: { $limit }

## The processes inside an app (proof.md 12).

role-main = Main process
row-window-more = { $count ->
    [one] { $title } and { $count } more
   *[other] { $title } and { $count } more
}
row-more = { $count ->
    [one] { $count } more process
   *[other] { $count } more processes
}
