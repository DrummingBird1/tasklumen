//! Who uses which port. All addresses come from the ranges that are kept free for examples.

use crate::{
    model::{Proto, TcpState, raw::RawPort},
    sim::{
        noise::Noise,
        world::{Process, World},
    },
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const ANY: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
const THIS_PC: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 24));

/// Programs that wait for connections: who, over what, and at which port.
const WAITING: &[(&str, Proto, u16)] = &[
    ("RpcSs", Proto::Tcp, 135),
    ("System", Proto::Tcp, 445),
    ("lsass.exe", Proto::Tcp, 49664),
    ("EventLog", Proto::Tcp, 49665),
    ("Schedule", Proto::Tcp, 49666),
    ("Spooler", Proto::Tcp, 49668),
    ("TermService", Proto::Tcp, 3389),
    ("CDPSvc", Proto::Tcp, 5040),
    ("DoSvc", Proto::Tcp, 7680),
    ("BluethistleDb18", Proto::Tcp, 7432),
    ("HarborSync.exe", Proto::Tcp, 21870),
    ("StoneferryRemote", Proto::Tcp, 21990),
    ("Dhcp", Proto::Udp, 68),
    ("W32Time", Proto::Udp, 123),
    ("System", Proto::Udp, 137),
    ("Dnscache", Proto::Udp, 5353),
    ("Dnscache", Proto::Udp, 5355),
    ("CDPSvc", Proto::Udp, 5050),
    ("KestrelgateSvc", Proto::Udp, 51821),
];

pub(in crate::sim) fn ports(world: &World) -> Vec<RawPort> {
    let mut ports: Vec<RawPort> = WAITING
        .iter()
        .filter_map(|(who, proto, port)| {
            let runs = |process: &&Process| {
                *process.card.file == **who || process.card.services.contains(who)
            };
            let process = world.processes.iter().find(runs)?;
            Some(RawPort {
                proto: *proto,
                local: SocketAddr::new(ANY, *port),
                remote: None,
                state: (*proto == Proto::Tcp).then_some(TcpState::Listen),
                pid: process.id.pid,
                opened: (process.id.start > 0).then_some(process.id.start + 4_000_000),
                service: process.card.services.contains(who).then(|| (*who).into()),
            })
        })
        .collect();
    if world.now.offline {
        return ports;
    }
    for (place, unit) in world.units.iter().enumerate() {
        let Some(app) = unit.app.filter(|app| app.habit.net > 0) else {
            continue;
        };
        // Browsers leave the network to one of their parts.
        let of_unit = || {
            world
                .processes
                .iter()
                .filter(move |process| process.unit == place)
        };
        let network = |process: &&Process| process.card.command_line.contains("network.");
        let Some(process) = of_unit().find(network).or_else(|| of_unit().next()) else {
            continue;
        };
        let noise = world.noise().named("ports").of(process.id.pid.into());
        let many = 1 + u64::from(app.habit.net.min(240)) / 20;
        for line in 0..many {
            ports.push(connection(world, process, noise.of(line), line));
        }
    }
    ports
}

/// One connection. It is replaced by another one after some minutes.
fn connection(world: &World, process: &Process, noise: Noise, line: u64) -> RawPort {
    let age = world.second() + 1000 * line;
    let long = 120 + noise.number(0) % 600;
    let noise = noise.of(age / long);
    let host = noise.number(1) % 250 + 1;
    let newer = noise.at(2) < 0.3;
    let remote = if newer {
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 5, 0, 0, 0, 0, host as u16))
    } else if noise.at(3) < 0.5 {
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, host as u8))
    } else {
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, host as u8))
    };
    let local = if newer {
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 1, 0, 0, 0, 0, 0x24))
    } else {
        THIS_PC
    };
    // At the end of its time it is closed, and Windows keeps it for a while.
    let closing = age % long >= long - 30;
    let opened =
        world.filetime(world.second() * 1000) - (age % long).min(world.second()) * 10_000_000;
    RawPort {
        proto: Proto::Tcp,
        local: SocketAddr::new(local, 49_700 + (noise.number(4) % 15_000) as u16),
        remote: Some(SocketAddr::new(remote, 443)),
        state: Some(if closing {
            TcpState::TimeWait
        } else {
            TcpState::Established
        }),
        pid: if closing { 0 } else { process.id.pid },
        opened: (!closing).then_some(opened.max(process.id.start)),
        service: None,
    }
}
