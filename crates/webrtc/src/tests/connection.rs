use super::network::{Network, certificate};
use crate::{ChannelOptions, Configuration, ErrorKind, Event, Peer, parse_server_url};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(5);

fn channel(label: &str) -> ChannelOptions {
    ChannelOptions {
        label: label.into(),
        ..ChannelOptions::default()
    }
}

/// A connection with one open data channel, and its number on both sides.
fn connected() -> (Network, u32, u32) {
    let mut network = Network::new();
    let now = network.now;
    let ours = network.sides[0]
        .peer
        .create_channel(now, channel("chat"))
        .unwrap();
    network.negotiate(0);
    assert!(network.run(SOON, |network| {
        network.connected() && opened(network, 0).is_some() && opened(network, 1).is_some()
    }));
    let theirs = opened(&network, 1).unwrap();
    (network, ours, theirs)
}

fn opened(network: &Network, side: usize) -> Option<u32> {
    network.sides[side]
        .events
        .iter()
        .find_map(|event| match event {
            Event::ChannelOpen { channel, .. } => Some(*channel),
            _ => None,
        })
}

fn messages(network: &Network, side: usize) -> Vec<(bool, Vec<u8>)> {
    network.sides[side]
        .events
        .iter()
        .filter_map(|event| match event {
            Event::ChannelMessage { binary, data, .. } => Some((*binary, data.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_data_channel_carries_text_and_bytes_both_ways() {
    let (mut network, ours, theirs) = connected();
    let now = network.now;
    assert!(network.sides[1].events.iter().any(|event| matches!(
        event, Event::Channel { options, .. } if options.label == "chat"
    )));
    network.sides[0]
        .peer
        .send(now, ours, false, b"hello".to_vec())
        .unwrap();
    network.sides[0]
        .peer
        .send(now, ours, true, Vec::new())
        .unwrap();
    network.sides[0]
        .peer
        .send(now, ours, false, b"again".to_vec())
        .unwrap();
    // Larger than one datagram by far.
    let large: Vec<u8> = (0..200_000_u32).map(|number| number as u8).collect();
    network.sides[1]
        .peer
        .send(now, theirs, true, large.clone())
        .unwrap();
    assert!(network.run(SOON, |network| {
        messages(network, 1).len() == 2 && messages(network, 0).len() == 1
    }));
    assert_eq!(
        messages(&network, 1),
        [(false, b"hello".to_vec()), (false, b"again".to_vec())]
    );
    assert_eq!(messages(&network, 0), [(true, large)]);
}

#[test]
fn closing_a_channel_delivers_what_was_sent_before() {
    let (mut network, ours, _) = connected();
    let now = network.now;
    for _ in 0..40 {
        network.sides[0]
            .peer
            .send(now, ours, true, vec![1; 50_000])
            .unwrap();
    }
    network.sides[0].peer.close_channel(now, ours);
    let refused = network.sides[0].peer.send(now, ours, true, vec![1]);
    assert_eq!(refused.unwrap_err().kind, ErrorKind::InvalidState);
    let closed = |network: &Network, side: usize| {
        network.sides[side]
            .events
            .iter()
            .any(|event| matches!(event, Event::ChannelClosed { .. }))
    };
    assert!(network.run(Duration::from_secs(30), |network| {
        closed(network, 0) && closed(network, 1)
    }));
    assert_eq!(messages(&network, 1).len(), 40);
}

#[test]
fn both_sides_can_agree_on_a_channel_themselves() {
    let mut network = Network::new();
    let now = network.now;
    let options = ChannelOptions {
        negotiated: Some(7),
        ..channel("agreed")
    };
    for side in &mut network.sides {
        side.peer.create_channel(now, options.clone()).unwrap();
        let again = side.peer.create_channel(now, options.clone());
        assert_eq!(again.unwrap_err().kind, ErrorKind::Operation);
    }
    network.negotiate(0);
    assert!(network.run(SOON, |network| {
        opened(network, 0).is_some() && opened(network, 1).is_some()
    }));
    let numbers = network.sides[1]
        .events
        .iter()
        .filter(|event| matches!(event, Event::ChannelOpen { stream: 7, .. }));
    assert_eq!(numbers.count(), 1);
}

#[test]
fn names_stand_for_addresses() {
    let mut network = Network::new();
    network.sides[0].name = Some("4f2b.local".into());
    network.names = vec![("4f2b.local".into(), network.sides[0].address.ip())];
    let now = network.now;
    network.sides[0]
        .peer
        .create_channel(now, channel("a"))
        .unwrap();
    network.negotiate(0);
    assert!(network.run(SOON, Network::connected));
    let address = network.sides[0].address.ip().to_string();
    let shown = network.sides[0].peer.snapshot().to_string();
    assert!(
        shown.contains("4f2b.local") && !shown.contains(&address),
        "{shown}"
    );
    let told = network.sides[1].peer.snapshot().to_string();
    assert!(!told.contains(&address), "{told}");
}

#[test]
fn a_lost_path_fails_and_a_restart_finds_one_again() {
    let (mut network, ours, _) = connected();
    network.cut = true;
    let failed = |network: &Network| network.state(0, "connection") == "failed";
    assert!(network.run(Duration::from_secs(90), failed));
    network.cut = false;
    network.sides[0].peer.restart_ice().unwrap();
    network.negotiate(0);
    assert!(
        network.run(SOON, Network::connected),
        "{}",
        network.state(0, "ice")
    );
    let now = network.now;
    network.sides[0]
        .peer
        .send(now, ours, false, b"back".to_vec())
        .unwrap();
    assert!(network.run(SOON, |network| !messages(network, 1).is_empty()));
}

#[test]
fn closing_ends_the_other_sides_channels() {
    let (mut network, _, _) = connected();
    let now = network.now;
    network.sides[0].peer.close(now);
    assert_eq!(network.state(0, "connection"), "closed");
    assert!(network.run(SOON, |network| {
        network.sides[1]
            .events
            .iter()
            .any(|event| matches!(event, Event::ChannelClosed { .. }))
    }));
    let refused = network.sides[0].peer.create_offer(false);
    assert_eq!(refused.unwrap_err().kind, ErrorKind::InvalidState);
}

#[test]
fn gathering_ends_after_silent_servers_and_can_hide_the_host() {
    let mut server = parse_server_url("stun:198.51.100.1").unwrap();
    server.usable = true;
    let mut network = Network::configured([
        Configuration {
            servers: vec![server],
            relay_only: false,
        },
        Configuration {
            servers: Vec::new(),
            relay_only: true,
        },
    ]);
    let now = network.now;
    network.sides[0]
        .peer
        .create_channel(now, channel("a"))
        .unwrap();
    network.negotiate(0);
    assert_eq!(network.state(0, "gathering"), "gathering");
    let complete =
        |network: &Network| (0..2).all(|side| network.state(side, "gathering") == "complete");
    assert!(network.run(Duration::from_secs(40), complete));
    let host = |side: usize| {
        network.sides[side].events.iter().any(|event| {
            matches!(event, Event::Candidate { candidate, .. } if candidate.contains("typ host"))
        })
    };
    assert!(host(0) && !host(1));
}

/// Nothing that a stranger sends may end the process.
#[test]
fn hostile_datagrams_are_harmless() {
    let (mut network, _, _) = connected();
    let now = network.now;
    let (own, other) = (network.sides[0].address, network.sides[1].address);
    let mut seed = 1_u32;
    for length in 0..1500 {
        let data: Vec<u8> = (0..length)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        network.sides[0].peer.receive(now, own, other, &data);
        for first in [0_u8, 22, 23, 128, 200] {
            let mut data = data.clone();
            if let Some(byte) = data.first_mut() {
                *byte = first;
            }
            network.sides[0].peer.receive(now, own, other, &data);
        }
    }
    let _ = network.sides[0].peer.take_output();
}

#[test]
fn candidates_need_a_description() {
    let mut peer = Peer::new(Instant::now(), Configuration::default(), &certificate());
    let result = peer.add_candidate(
        Instant::now(),
        "candidate:1 1 udp 1 192.0.2.1 9 typ host",
        Some("0"),
        None,
        None,
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidState);
}
