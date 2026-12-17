//! What a user reads, in plain English. The real texts are translations with the same names. These
//! here are only for the stories that the tests print.

use tasklumen_core::{
    model::{SignalId, Title},
    rules::{
        ActionId, Arg, ArgName, Args, Basis, Confidence, Device, HeadId, ReasonId, SettingsLink,
        VariantId, Verdict,
    },
};

pub(super) fn sentence(verdict: &Verdict) -> String {
    say(verdict.variant(), &verdict.args())
}

/// The sentence of one finding, or of a state.
pub(super) fn say(variant: VariantId, args: &Args) -> String {
    use VariantId as V;
    let one = args.get(ArgName::Count) == Some(&Arg::Count(1));
    fill(
        match variant {
            V::Checking => "Checking what your PC is doing…",
            V::Calm => "Your PC is running normally. Nothing we can measure is slowing it down.",
            V::CalmWithNote => "Your PC is running normally. Good to know:",
            V::UnsureNormal => {
                "We can't tell what feels slow. Processor, memory and disk all look normal."
            }
            V::UnsureBusy => "Your PC is busy, but no single reason stands out.",
            V::UnsureMissing if one => {
                "We can't be sure: {count} reading is not available right now."
            }
            V::UnsureMissing => "We can't be sure: {count} readings are not available right now.",
            V::UnsureBack => "We can't be sure yet: some readings were missing until a moment ago.",
            V::MemLowNamed => {
                "Your PC is low on memory: {free} of {total} is free. {app} is using the most, \
                 {size}."
            }
            V::MemLowGrowing => "Your PC is low on memory. {app} has grown from {from} to {to}.",
            V::MemLow => "Your PC is low on memory: {free} of {total} is free.",
            V::MemCommit => {
                "Your PC has almost run out of memory, including the space on disk used as extra \
                 memory."
            }
            V::MemCommitEvent => "Your PC almost ran out of memory in the last few minutes.",
            V::CpuNamed => "The processor is {pct} busy. {app} is using {share}.",
            V::CpuForeground => "{app} is working hard: it is using {share} of the processor.",
            V::CpuMany => "The processor is {pct} busy. {count} apps share most of the work.",
            V::CpuBusy => "The processor is {pct} busy.",
            V::CpuDriver => {
                "The processor is busy handling signals from hardware. A device or its driver may \
                 need attention."
            }
            V::CpuOneCore => {
                "{app} is fully using one part of the processor. It may not be able to go faster."
            }
            V::DiskBusyNamed => {
                "The disk is fully busy. {app} is reading and writing the most, {speed}."
            }
            V::DiskBusyLikely => {
                "The disk is fully busy. {app} appears to be reading and writing the most."
            }
            V::DiskBusy => "The disk is fully busy, so opening apps and files takes longer.",
            V::DiskBusyOther => "Drive {drive} is fully busy.",
            V::DiskSlow => "A disk is answering very slowly: each request takes {latency}.",
            V::DiskSilent => "A disk is not answering. Apps that need it have to wait.",
            V::ThrottleHeat => {
                "Your PC is hot and has slowed itself down to {pct} of its normal speed."
            }
            V::ThrottlePower => "The PC is holding the processor to {pct} of its normal speed.",
            V::ThrottleSaver => "Your PC is saving power, so it runs slower.",
            V::UpdateInstalling => {
                "Windows is installing updates. It is using {pct} of the processor."
            }
            V::UpdateInstallingDisk => {
                "Windows is installing updates. It is doing {pct} of the reading and writing."
            }
            V::UpdateMaintenance => {
                "Windows is doing update maintenance. It is using {pct} of the processor."
            }
            V::UpdateMaintenanceDisk => {
                "Windows is doing update maintenance. It is doing {pct} of the reading and writing."
            }
            V::UpdateRunning => "Windows is installing updates.",
            V::UpdateRestart => "Windows needs a restart to finish installing updates.",
            V::AvScan => {
                "Windows Security is scanning your files. It is using {pct} of the processor."
            }
            V::AvScanDisk => {
                "Windows Security is scanning your files. It is doing {pct} of the reading and \
                 writing."
            }
            V::AvScanPlain => "Windows Security is scanning your files.",
            V::AvBusy => "Windows Security is using {pct} of the processor.",
            V::MemGrowingMinutes => {
                "{app} keeps using more memory: from {from} to {to} in {minutes} minutes."
            }
            V::MemGrowingHours => {
                "{app} keeps using more memory: from {from} to {to} in {hours} hours."
            }
            V::GpuBusy => "The graphics card is {pct} busy. {app} is using the most.",
            V::GpuBusyGeneric => "The graphics card is {pct} busy.",
            V::GpuOwn => {
                "{app} is using the full graphics card. This is normal for games and video work."
            }
            V::GpuMemory => "Graphics memory is almost full: {size} of {total}.",
            V::StartupBusy if one => "Your PC is still starting up. {count} app is opening.",
            V::StartupBusy => "Your PC is still starting up. {count} apps are opening.",
            V::SpaceLow => "Drive {drive} is almost full: {free} of {total} is free.",
            V::SpaceCritical => {
                "Drive {drive} is full: only {free} is free. Windows may not work well."
            }
            V::NetFull => {
                "Your network connection is fully used, so web pages and downloads may be slow."
            }
            V::NetFullNamed => {
                "Your network connection is fully used. {app} is using the most, {speed}."
            }
            V::NetLoss => "Your network is unreliable: {pct} of the data had to be sent again.",
            V::NetOffline => "Your PC is not connected to the internet.",
            V::HungNamed => "{app} is not responding.",
            V::HungMany if one => "{count} app is not responding.",
            V::HungMany => "{count} apps are not responding.",
        },
        args,
    )
}

/// The line below the sentence.
pub(super) fn reason(verdict: &Verdict) -> Option<String> {
    use ReasonId as R;
    let proof = verdict.proof.as_ref()?;
    let text = match proof.reason {
        R::Easing => {
            "This is a little better than before. The message goes away once it stays clearly \
             better."
        }
        R::MemPaging => {
            "Windows has to read from the disk instead of memory {count} times a second. On this \
             PC, memory counts as low when {limit} or less is free."
        }
        R::MemLimit => {
            "On this PC, memory counts as low when {limit} or less is free. Apps may then react \
             slowly."
        }
        R::MemLowGrowing => {
            "{free} of {total} is free. On this PC, memory counts as low when {limit} or less is \
             free."
        }
        R::MemCommit => {
            "{size} of {total} is taken, including the extra memory on disk. When nothing is \
             left, apps may not open, or may close without warning."
        }
        R::MemCommitEvent => "Windows reported it. An app may have closed by itself.",
        R::MemGrowingService => {
            "The memory use grew steadily, and almost nothing was given back. A restart of the PC \
             gives this memory back."
        }
        R::MemGrowing => {
            "The app's memory use grew steadily, and almost nothing was given back. For some work \
             that is normal."
        }
        R::CpuMost => "That is more than all other apps together. Other apps may have to wait.",
        R::CpuBusy => "When the processor is this busy, everything may react slowly.",
        R::CpuForeground => {
            "You are using this app right now, so this can be normal. Other apps may have to wait."
        }
        R::CpuDriver => {
            "Signals from devices take {pct} of the processor's time. Normally it is only a few \
             percent."
        }
        R::CpuDriverOne => {
            "One part of the processor spends {pct} of its time on signals from devices. Normally \
             it is only a few percent."
        }
        R::AppUnknown => "Right now we can't see which app is using the most.",
        R::DiskSilent => {
            "The disk has been busy for {count} seconds without finishing a request. If this \
             keeps happening, copy your important files to another disk."
        }
        R::DiskWait => {
            "Each request to the disk takes {latency}. On this disk, less than {limit} is normal."
        }
        R::DiskLikely => {
            "Each request to the disk takes {latency}, and less than {limit} is normal. Tasklumen \
             can only estimate which app it is."
        }
        R::DiskSlow => {
            "On disk {drive}, less than {limit} is normal. If this keeps happening, copy your \
             important files to another disk."
        }
        R::DiskSlowPlain => {
            "On this disk, less than {limit} is normal. If this keeps happening, copy your \
             important files to another disk."
        }
        R::ThrottleHeat => {
            "The processor works more slowly until it has cooled down. Every app runs slower \
             meanwhile."
        }
        R::ThrottlePowerBattery => {
            "The PC runs on battery, and many laptops are slower then. Connecting the charger may \
             help."
        }
        R::ThrottlePowerDesktop => {
            "Possible reasons are heat, the power settings or a limit set by the maker of the PC."
        }
        R::ThrottlePower => {
            "Possible reasons are heat, a weak charger, the power settings or a limit set by the \
             maker of the PC."
        }
        R::ThrottleSaver => "Windows is set to save power. The battery is at {pct}.",
        R::ThrottleSaverOn => "Windows is set to save power. You can change this at any time.",
        R::UpdateLong => "This is taking longer than usual. A restart of the PC can help.",
        R::Update => {
            "Updates need the PC for a while and then finish by themselves. You can keep working."
        }
        R::AvScan => {
            "A scan needs the PC for a while and then finishes by itself. You can keep working."
        }
        R::AvBusy => {
            "Windows Security checks every file that apps open or change, so copying or unpacking \
             many files keeps it busy."
        }
        R::GpuShared => "No single app uses most of it.",
        R::GpuBusyOne => {
            "Videos and windows on this card may stutter meanwhile. Your PC has another card too."
        }
        R::GpuBusy => "Meanwhile, videos and other apps may stutter.",
        R::GpuMemory => "When nothing is left, games and videos may stutter.",
        R::Startup => "This usually gets better after a few minutes.",
        R::Space => "Windows needs free space here for updates and for its own files.",
        R::SpaceMemory => "Windows uses free space here as extra memory.",
        R::NetFull => "The connection carries {speed} of {limit} right now.",
        R::NetFullService => {
            "The connection carries {speed} of {limit} right now. Which app uses it can be shown \
             only with the Tasklumen service."
        }
        R::NetLoss => "Common reasons are a weak Wi-Fi signal, a loose cable or a busy router.",
        R::NetOffline => {
            "Check the cable or the Wi-Fi connection. Apps that do not need the internet still \
             work."
        }
        R::HungSeconds => {
            "The window has not responded for {count} seconds. The app may still finish what it \
             is doing."
        }
        R::HungMinutes => {
            "The window has not responded for {minutes} minutes. The app may still finish what it \
             is doing."
        }
        R::HungHours => "The window has not responded for {hours} hours.",
        R::HungMany => "They may still finish what they are doing.",
        R::UnsureCpuOne => {
            "In the last 20 seconds the processor was {pct} busy, more than half of it with one \
             app. Other apps may react a little more slowly."
        }
        R::UnsureCpu => {
            "In the last 20 seconds the processor was {pct} busy on average. Apps may react a \
             little more slowly."
        }
        R::UnsureDisk => {
            "In the last 20 seconds the disk was busy {pct} of the time, and each request took \
             {latency}. Opening and saving files may take longer."
        }
        R::UnsureMem => {
            "In the last 20 seconds {free} of {total} of memory was free. Switching between apps \
             may take longer."
        }
        R::UnsureOver => "Right now processor, memory and disk look normal again.",
        R::UnsureBack => "All readings are back. This takes a few more seconds.",
        R::UnsureSpeed => {
            "But the PC is holding the processor to {pct} of its normal speed. That may be what \
             you feel."
        }
        R::UnsureLow => {
            "But the processor is {pct} busy, partly with work that gives way to other apps. That \
             may be what you feel."
        }
        R::UnsureAlso => {
            "The line below may have to do with it. If not, record one minute while it feels slow."
        }
        R::UnsureNormal => {
            "If you can, record one minute while it feels slow. Then you can look at every detail."
        }
        R::UnsureMissing => return Some(format!("Missing: {}.", missing(verdict))),
    };
    Some(fill(text, &proof.args))
}

fn missing(verdict: &Verdict) -> String {
    let names = [
        (SignalId::CpuTotal, "processor"),
        (SignalId::MemAvailable, "memory"),
        (SignalId::DiskActive, "disk"),
    ];
    let names = names.iter().filter(|(id, _)| verdict.missing.contains(id));
    names.map(|(_, name)| *name).collect::<Vec<_>>().join(", ")
}

/// The first line on the page of a device, without its name.
pub(super) fn head(device: &Device) -> String {
    use HeadId as H;
    let text = match device.head {
        H::ProcessorSlowed => "It is {pct} busy and is held to {limit} of its normal speed.",
        H::ProcessorLow => "It is {pct} busy, partly with work that gives way to other apps.",
        H::ProcessorNormal | H::GraphicsNormal => "It is {pct} busy. That is normal.",
        H::Processor | H::Graphics => "It is {pct} busy.",
        H::MemoryLow => "Your PC is low on memory: {free} of {total} is free.",
        H::MemoryCommit => {
            "Your PC has almost run out of memory: {size} of {total} is taken, including the \
             extra memory on disk."
        }
        H::MemoryNormal => "{free} of {total} is free. That is enough.",
        H::Memory => "{free} of {total} is free.",
        H::DiskSilent => "It has been busy for {count} seconds without finishing a request.",
        H::DiskPlain => "It is busy {pct} of the time.",
        H::DiskFast => "It is busy {pct} of the time and answers fast: {latency} for each request.",
        H::DiskNormal => "It is busy {pct} of the time. That is normal.",
        H::Disk => "It is busy {pct} of the time. Each request takes {latency}.",
        H::NetworkFull => "It carries {speed} of {limit}.",
        H::NetworkLoss => "It is unreliable: {pct} of the data had to be sent again.",
        H::Network => "Receiving {down}, sending {up}.",
        H::GraphicsMemory => "It has almost no memory left: {size} of {total} is in use.",
    };
    fill(text, &device.args)
}

/// How certain it is, and how that is known.
pub(super) fn how_sure(verdict: &Verdict) -> Option<String> {
    let basis = verdict.basis?;
    if verdict.ended {
        return Some("This was a moment ago, measuring again".into());
    }
    let sure = verdict.headline.as_ref().map(|it| it.confidence);
    let sure = sure.map(|sure| match sure {
        Confidence::High => "Very sure",
        Confidence::Medium => "Fairly sure",
    });
    Some(match (basis, sure) {
        (Basis::Reported, sure) => format!("{}, reported by Windows.", sure.unwrap_or("?")),
        (Basis::Measured { s, of: Some(of) }, None) => format!("{s} of {of} seconds"),
        (Basis::Measured { s, of: Some(of) }, Some(_)) => {
            format!("Early result, still measuring: {s} of {of} seconds.")
        }
        (Basis::Measured { s, of: None }, None) => format!("Measured for {}.", long(s)),
        (Basis::Measured { s, of: None }, Some(sure)) => {
            format!("{sure}, measured for {}.", long(s))
        }
    })
}

fn long(seconds: u32) -> String {
    match seconds {
        0..120 => format!("{seconds} seconds"),
        120..7200 => format!("{} minutes", seconds / 60),
        _ => format!("{} hours", seconds / 3600),
    }
}

pub(super) fn button(verdict: &Verdict) -> Option<String> {
    let app = verdict.args().get(ArgName::App).map(value);
    let app = app.unwrap_or("?".into());
    Some(match verdict.action()? {
        ActionId::AskToClose | ActionId::AskToReopen => format!("Ask {app} to close"),
        ActionId::OpenSettings(SettingsLink::WindowsSecurity) => "Open Windows Security".into(),
        ActionId::OpenSettings(_) => "Open Windows Settings".into(),
        ActionId::RecordMinute => "Record one minute on this PC".into(),
        ActionId::StillSlow => "It still feels slow".into(),
        ActionId::CoolingHelp => "Show cooling tips".into(),
        ActionId::AboutService => "About the service".into(),
        ActionId::OpenPage(link) => format!("Show {:?}", link.page),
    })
}

fn fill(text: &str, args: &Args) -> String {
    args.iter().fold(text.to_owned(), |text, (name, arg)| {
        text.replace(&format!("{{{}}}", name.name()), &value(arg))
    })
}

pub(super) fn value(arg: &Arg) -> String {
    let number = |value: f64| {
        if value < 10. && value.fract() != 0. {
            format!("{value:.1}")
        } else {
            format!("{value:.0}")
        }
    };
    let size = |bytes: f64| {
        const MB: f64 = 1_048_576.;
        if bytes < 1000. * MB {
            format!("{} MB", number(bytes / MB))
        } else {
            format!("{} GB", number(bytes / 1024. / MB))
        }
    };
    match arg {
        Arg::App { title, .. } => match title {
            Title::Name(name) => name.to_string(),
            Title::ServiceHost(name) => format!("Service Host: {name}"),
            Title::SharedHost(count) => format!("Windows services ({count})"),
            Title::VirtualMachines => "Virtual machines".into(),
        },
        Arg::Drive(letter) => format!("{letter}:"),
        Arg::Bytes(bytes) => size(*bytes as f64),
        Arg::Speed(speed) => format!("{}/s", size(f64::from(*speed))),
        Arg::Bits(speed) => format!("{} Mbit/s", number(f64::from(*speed) / 1e6)),
        Arg::Share(share) => format!("{:.0}%", share.percent()),
        Arg::Latency(ms) => format!("{} ms", number(f64::from(*ms))),
        Arg::Count(count) | Arg::Minutes(count) | Arg::Hours(count) => count.to_string(),
    }
}
