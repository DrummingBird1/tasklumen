//! What a closer look at one process tells.

use crate::{
    model::{
        Arch, DpiAwareness, Identity, Mono, OsContext, Package, ProcClass, ProcSlow, Sig,
        UacVirtualization, Why,
    },
    sim::world::{Account, Card, Process, World},
};
use std::sync::Arc;

pub(in crate::sim) fn identity(process: &Process) -> Identity {
    let card = &*process.card;
    let package = card.package.as_ref().map(|(family, name)| Package {
        family: family.clone(),
        display_name: Some(name.clone()),
    });
    Identity {
        path: card.path.clone(),
        package: told(card, package),
        app_id: told(card, card.app_id.clone()),
        same_user: told(card, card.account == Account::Person),
        elevated: told(card, card.elevated),
        critical: told(card, card.critical),
        core: card.core,
        company: text(&card.publisher),
        description: text(&card.about),
    }
}

/// Some parts of Windows tell nobody about themselves.
fn told<T>(card: &Card, value: T) -> Sig<T> {
    if card.protected {
        Sig::Unavailable(Why::AccessDenied)
    } else {
        Sig::Value(value)
    }
}

fn text(text: &Arc<str>) -> Option<Arc<str>> {
    (!text.is_empty()).then(|| text.clone())
}

pub(in crate::sim) fn account(process: &Process) -> &'static str {
    match process.card.account {
        Account::System => "SYSTEM",
        Account::LocalService => "LOCAL SERVICE",
        Account::NetworkService => "NETWORK SERVICE",
        Account::Session if *process.card.file == *"dwm.exe" => "DWM-1",
        Account::Session => "UMFD-1",
        Account::Person => "robin",
        Account::OtherPerson => "sam",
    }
}

/// The columns of the process pages that need a handle to the process.
pub(in crate::sim) fn columns(world: &World, process: &Process, at: Mono) -> ProcSlow {
    let card = &*process.card;
    if process.class != ProcClass::Program {
        let mut slow = ProcSlow::missing(at, Why::AccessDenied);
        slow.user = Sig::Value("SYSTEM".into());
        return slow;
    }
    let own = card.account == Account::Person;
    let windows = process.handles / 12;
    let modern = card.package.is_some() || card.command_line.contains("--type=");
    ProcSlow {
        at,
        path: Sig::from_option(card.path.clone(), Why::AccessDenied),
        command_line: told(card, card.command_line.clone()),
        description: Sig::Value(card.about.clone()),
        publisher: Sig::Value(card.publisher.clone()),
        user: Sig::Value(account(process).into()),
        elevated: told(card, card.elevated),
        uac_virtualization: told(
            card,
            if own && card.package.is_none() {
                UacVirtualization::Off
            } else {
                UacVirtualization::NotAllowed
            },
        ),
        arch: Sig::Value(match world.pc.arch {
            // Nobody has made these apps for another kind of processor yet.
            Arch::Arm64 if world.units[process.unit].app.is_some() => Arch::X64,
            arch => arch,
        }),
        // Windows counts these only for the own session.
        gdi_objects: if own {
            Sig::Value(windows)
        } else {
            Sig::Unavailable(Why::AccessDenied)
        },
        user_objects: if own {
            Sig::Value(windows * 2 / 3)
        } else {
            Sig::Unavailable(Why::AccessDenied)
        },
        dep: told(card, true),
        cfg: told(card, modern || !own),
        shadow_stack: told(card, modern),
        dpi: told(
            card,
            if modern {
                DpiAwareness::PerMonitorV2
            } else {
                DpiAwareness::System
            },
        ),
        os_context: Sig::Value(OsContext::Ten),
        throttled: told(card, process.priority() < 8),
    }
}
