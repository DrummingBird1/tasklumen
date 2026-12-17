//! The English texts of the messages, for the test that compares their values with the identifiers.

pub(super) const ENGLISH: &[(&str, &str)] = &[
    (
        "why-easing",
        "This is a little better than before. The message goes away once it stays clearly better.",
    ),
    (
        "why-mem-paging",
        "Windows has to read from the disk instead of memory { $count } times a second. On this PC, memory counts as low when { $limit } or less is free.",
    ),
    (
        "why-mem-limit",
        "On this PC, memory counts as low when { $limit } or less is free. Apps may then react slowly.",
    ),
    (
        "why-mem-low-growing",
        "{ $free } of { $total } is free. On this PC, memory counts as low when { $limit } or less is free.",
    ),
    (
        "why-mem-commit",
        "{ $size } of { $total } is taken, including the extra memory on disk. When nothing is left, apps may not open, or may close without warning.",
    ),
    (
        "why-mem-commit-event",
        "Windows reported it. An app may have closed by itself.",
    ),
    (
        "why-mem-growing-service",
        "The memory use grew steadily, and almost nothing was given back. A restart of the PC gives this memory back.",
    ),
    (
        "why-mem-growing",
        "The app's memory use grew steadily, and almost nothing was given back. For some work that is normal.",
    ),
    (
        "why-cpu-foreground",
        "You are using this app right now, so this can be normal. Other apps may have to wait.",
    ),
    (
        "why-cpu-most",
        "That is more than all other apps together. Other apps may have to wait.",
    ),
    (
        "why-cpu-busy",
        "When the processor is this busy, everything may react slowly.",
    ),
    (
        "why-app-unknown",
        "Right now we can't see which app is using the most.",
    ),
    (
        "why-cpu-driver-one",
        "One part of the processor spends { $pct } of its time on signals from devices. Normally it is only a few percent.",
    ),
    (
        "why-cpu-driver",
        "Signals from devices take { $pct } of the processor's time. Normally it is only a few percent.",
    ),
    (
        "why-disk-silent",
        "The disk has been busy for { $count } seconds without finishing a request. If this keeps happening, copy your important files to another disk.",
    ),
    (
        "why-disk-wait",
        "Each request to the disk takes { $latency }. On this disk, less than { $limit } is normal.",
    ),
    (
        "why-disk-likely",
        "Each request to the disk takes { $latency }, and less than { $limit } is normal. Tasklumen can only estimate which app it is.",
    ),
    (
        "why-disk-slow",
        "On disk { $drive }, less than { $limit } is normal. If this keeps happening, copy your important files to another disk.",
    ),
    (
        "why-disk-slow-plain",
        "On this disk, less than { $limit } is normal. If this keeps happening, copy your important files to another disk.",
    ),
    (
        "why-throttle-heat",
        "The processor works more slowly until it has cooled down. Every app runs slower meanwhile.",
    ),
    (
        "why-throttle-power-battery",
        "The PC runs on battery, and many laptops are slower then. Connecting the charger may help.",
    ),
    (
        "why-throttle-power",
        "Possible reasons are heat, a weak charger, the power settings or a limit set by the maker of the PC.",
    ),
    (
        "why-throttle-power-desktop",
        "Possible reasons are heat, the power settings or a limit set by the maker of the PC.",
    ),
    (
        "why-throttle-saver",
        "Windows is set to save power. The battery is at { $pct }.",
    ),
    (
        "why-throttle-saver-on",
        "Windows is set to save power. You can change this at any time.",
    ),
    (
        "why-update-long",
        "This is taking longer than usual. A restart of the PC can help.",
    ),
    (
        "why-update",
        "Updates need the PC for a while and then finish by themselves. You can keep working.",
    ),
    (
        "why-av-scan",
        "A scan needs the PC for a while and then finishes by itself. You can keep working.",
    ),
    (
        "why-av-busy",
        "Windows Security checks every file that apps open or change, so copying or unpacking many files keeps it busy.",
    ),
    ("why-gpu-shared", "No single app uses most of it."),
    (
        "why-gpu-busy-one",
        "Videos and windows on this card may stutter meanwhile. Your PC has another card too.",
    ),
    (
        "why-gpu-busy",
        "Meanwhile, videos and other apps may stutter.",
    ),
    (
        "why-gpu-memory",
        "When nothing is left, games and videos may stutter.",
    ),
    (
        "why-startup",
        "This usually gets better after a few minutes.",
    ),
    (
        "why-space",
        "Windows needs free space here for updates and for its own files.",
    ),
    (
        "why-space-memory",
        "Windows uses free space here as extra memory.",
    ),
    (
        "why-net-full-service",
        "The connection carries { $speed } of { $limit } right now. Which app uses it can be shown only with the Tasklumen service.",
    ),
    (
        "why-net-full",
        "The connection carries { $speed } of { $limit } right now.",
    ),
    (
        "why-net-loss",
        "Common reasons are a weak Wi-Fi signal, a loose cable or a busy router.",
    ),
    (
        "why-net-offline",
        "Check the cable or the Wi-Fi connection. Apps that do not need the internet still work.",
    ),
    (
        "why-hung-seconds",
        "The window has not responded for { $count } seconds. The app may still finish what it is doing.",
    ),
    (
        "why-hung-minutes",
        "The window has not responded for { $minutes } minutes. The app may still finish what it is doing.",
    ),
    (
        "why-hung-hours",
        "The window has not responded for { $hours } hours.",
    ),
    (
        "why-hung-many",
        "They may still finish what they are doing.",
    ),
    (
        "why-unsure-over",
        "Right now processor, memory and disk look normal again.",
    ),
    (
        "why-unsure-cpu-one",
        "In the last 20 seconds the processor was { $pct } busy, more than half of it with one app. Other apps may react a little more slowly.",
    ),
    (
        "why-unsure-cpu",
        "In the last 20 seconds the processor was { $pct } busy on average. Apps may react a little more slowly.",
    ),
    (
        "why-unsure-disk",
        "In the last 20 seconds the disk was busy { $pct } of the time, and each request took { $latency }. Opening and saving files may take longer.",
    ),
    (
        "why-unsure-mem",
        "In the last 20 seconds { $free } of { $total } of memory was free. Switching between apps may take longer.",
    ),
    ("why-unsure-missing", "Missing: { $names }."),
    (
        "why-unsure-back",
        "All readings are back. This takes a few more seconds.",
    ),
    (
        "why-unsure-speed",
        "But the PC is holding the processor to { $pct } of its normal speed. That may be what you feel.",
    ),
    (
        "why-unsure-low",
        "But the processor is { $pct } busy, partly with work that gives way to other apps. That may be what you feel.",
    ),
    (
        "why-unsure-also",
        "The line below may have to do with it. If not, record one minute while it feels slow.",
    ),
    (
        "why-unsure-normal",
        "If you can, record one minute while it feels slow. Then you can look at every detail.",
    ),
    (
        "note-close-memory",
        "Frees about { $size }. Save your work in it first, not every app asks.",
    ),
    (
        "note-close-processor",
        "Frees about { $share } of the processor. Save your work in it first, not every app asks.",
    ),
    (
        "note-close",
        "Save your work in it first, not every app asks.",
    ),
    (
        "note-reopen",
        "Save your work in it first, not every app asks. Opened again, the app usually needs less memory.",
    ),
    (
        "note-hung-explorer",
        "Better wait a little. Ending it also closes the taskbar and the desktop.",
    ),
    (
        "note-hung",
        "There you can end the app. Unsaved work is lost then.",
    ),
    (
        "note-hung-many",
        "There you can end them. Unsaved work is lost then.",
    ),
    ("note-processes", "Shows all apps, the busiest first."),
    ("note-processes-plain", "Shows all apps and what they use."),
    (
        "note-startup",
        "There you can choose which apps open when you sign in.",
    ),
    ("note-settings-update", "There you can pause updates."),
    (
        "note-settings-maintenance",
        "There you can see which updates were installed.",
    ),
    (
        "note-settings-scan",
        "There you can see the scans of Windows Security.",
    ),
    (
        "note-settings-security",
        "There you can see what Windows Security is doing.",
    ),
    (
        "note-settings-saver",
        "There you can turn off power saving.",
    ),
    (
        "note-settings-storage",
        "There Windows shows what takes up space.",
    ),
    (
        "note-settings-network",
        "There you can check the connection.",
    ),
    ("note-cooling", "Shows a few simple things that can help."),
    (
        "note-record",
        "Nothing is sent. The recording is kept only if you save it.",
    ),
    ("short-memory", "Memory low"),
    ("short-commit", "Memory almost used up"),
    ("short-growing", "Growing memory use"),
    ("short-processor", "Processor busy"),
    ("short-driver", "Processor busy with devices"),
    ("short-one-core", "One part of the processor fully busy"),
    ("short-disk", "Disk busy"),
    ("short-drive-busy", "Drive { $drive } busy"),
    ("short-disk-slow", "Slow disk"),
    ("short-heat", "Slowed by heat"),
    ("short-power", "Slowed by a power limit"),
    ("short-saver", "Power saving on"),
    ("short-update", "Windows updates"),
    ("short-restart", "Restart needed for updates"),
    ("short-scan", "Security scan"),
    ("short-security", "Windows Security busy"),
    ("short-graphics", "Graphics card busy"),
    ("short-graphics-memory", "Graphics memory almost full"),
    ("short-startup", "PC starting up"),
    ("short-space-low", "Drive { $drive } almost full"),
    ("short-space", "Drive { $drive } full"),
    ("short-network", "Network fully used"),
    ("short-loss", "Unreliable network"),
    ("short-offline", "No internet"),
    ("short-hung", "App not responding"),
    ("short-hung-many", "Apps not responding"),
    ("short-calm", "Running normally"),
    ("short-unsure", "Busy, reason unclear"),
    ("short-no-reading", "Readings missing"),
    ("short-marked-slow", "Marked as slow"),
    ("short-checking", "Checking"),
    (
        "head-processor-slowed",
        "The <res>processor</res> is { $pct } busy and is held to { $limit } of its normal speed.",
    ),
    (
        "head-processor-low",
        "The <res>processor</res> is { $pct } busy, partly with work that gives way to other apps.",
    ),
    (
        "head-processor-normal",
        "The <res>processor</res> is { $pct } busy. That is normal.",
    ),
    (
        "head-processor",
        "The <res>processor</res> is { $pct } busy.",
    ),
    (
        "head-memory-low",
        "Your PC is low on <res>memory</res>: { $free } of { $total } is free.",
    ),
    (
        "head-memory-commit",
        "Your PC has almost run out of <res>memory</res>: { $size } of { $total } is taken, including the extra memory on disk.",
    ),
    (
        "head-memory-normal",
        "<res>Memory</res>: { $free } of { $total } is free. That is enough.",
    ),
    (
        "head-memory",
        "<res>Memory</res>: { $free } of { $total } is free.",
    ),
    (
        "head-disk-silent",
        "<res>Disk { $drive }</res> has been busy for { $count } seconds without finishing a request.",
    ),
    (
        "head-disk-plain",
        "<res>Disk { $drive }</res> is busy { $pct } of the time.",
    ),
    (
        "head-disk-fast",
        "<res>Disk { $drive }</res> is busy { $pct } of the time and answers fast: { $latency } for each request.",
    ),
    (
        "head-disk-normal",
        "<res>Disk { $drive }</res> is busy { $pct } of the time. That is normal.",
    ),
    (
        "head-disk",
        "<res>Disk { $drive }</res> is busy { $pct } of the time. Each request takes { $latency }.",
    ),
    (
        "head-network-full",
        "<res>{ $name }</res> carries { $speed } of { $limit }.",
    ),
    (
        "head-network-loss",
        "<res>{ $name }</res> is unreliable: { $pct } of the data had to be sent again.",
    ),
    (
        "head-network",
        "<res>{ $name }</res>: receiving { $down }, sending { $up }.",
    ),
    (
        "head-graphics-memory",
        "<res>{ $name }</res> has almost no memory left: { $size } of { $total } is in use.",
    ),
    (
        "head-graphics-normal",
        "<res>{ $name }</res> is { $pct } busy. That is normal.",
    ),
    ("head-graphics", "<res>{ $name }</res> is { $pct } busy."),
];
