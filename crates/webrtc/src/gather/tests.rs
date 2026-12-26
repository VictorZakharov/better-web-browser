use super::*;
use std::net::SocketAddr;

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

fn gatherer() -> Gatherer {
    Gatherer::new(Arc::new(str0m::crypto::from_feature_flags()))
}

#[test]
fn server_urls() {
    let turn = parse_server_url("turn:relay.example:80?transport=udp").unwrap();
    assert_eq!((turn.relay, turn.port, turn.usable), (true, 80, true));
    assert_eq!(&*turn.host, "relay.example");
    assert_eq!(parse_server_url("stun:[2001:db8::1]").unwrap().port, 3478);
    assert_eq!(parse_server_url("turns:a").unwrap().port, 5349);
    assert!(!parse_server_url("turn:a?transport=tcp").unwrap().usable);
    for bad in [
        "",
        "stun:",
        "http://a",
        "stun:a:b",
        "stun:a?transport=udp",
        "turn:a?x=y",
        "stun://a",
        "turn:a?transport=sctp",
        "stun:[::1",
        "stun:user@host",
    ] {
        assert!(parse_server_url(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_stun_server_tells_the_outside_address() {
    let (socket, server) = (address("192.168.0.2:5000"), address("198.51.100.1:3478"));
    let seen = address("203.0.113.7:61000");
    let mut gatherer = gatherer();
    let now = Instant::now();
    gatherer.ask(now, socket, server, &parse_server_url("stun:a").unwrap());
    let mut out = Vec::new();
    gatherer.step(now, &mut out);
    let asked = Message::parse(&out[0].data).unwrap();
    assert_eq!((asked.method, asked.class), (stun::BINDING, Class::Request));
    let answer = stun::Writer::new(stun::BINDING, Class::Success, asked.transaction)
        .addresses(seen, None)
        .finish();
    // Somebody else cannot answer.
    assert_eq!(gatherer.receive(now, socket, seen, &answer), None);
    assert_eq!(
        gatherer.receive(now, socket, server, &answer),
        Some(Some(Found::Reflexive { socket, seen }))
    );
    assert!(!gatherer.is_busy());
}

#[test]
fn a_silent_server_is_given_up() {
    let mut gatherer = gatherer();
    let mut now = Instant::now();
    let server = address("198.51.100.1:3478");
    gatherer.ask(
        now,
        address("192.168.0.2:5000"),
        server,
        &parse_server_url("stun:a").unwrap(),
    );
    let mut out = Vec::new();
    while let Some(next) = gatherer.next_step() {
        now = next;
        gatherer.step(now, &mut out);
    }
    assert_eq!(out.len(), usize::from(TRIES));
}

#[test]
fn a_turn_server_relays_after_asking_who_it_is() {
    let (socket, server) = (address("192.168.0.2:5000"), address("198.51.100.1:3478"));
    let relay = address("198.51.100.1:49152");
    let peer = address("203.0.113.9:7000");
    let mut config = parse_server_url("turn:a").unwrap();
    config.user = "user".into();
    config.password = "secret".into();
    let mut gatherer = gatherer();
    let now = Instant::now();
    gatherer.ask(now, socket, server, &config);
    let mut out = Vec::new();
    gatherer.step(now, &mut out);
    let first = Message::parse(&out[0].data).unwrap().transaction;
    let challenge = stun::Writer::new(stun::ALLOCATE, Class::Failure, first)
        .challenge(401, "realm", "nonce")
        .finish();
    assert_eq!(
        gatherer.receive(now, socket, server, &challenge),
        Some(None)
    );
    out.clear();
    gatherer.step(now, &mut out);
    let second = out.pop().unwrap().data;
    let asked = Message::parse(&second).unwrap();
    assert_eq!((asked.realm, asked.nonce), (Some("realm"), Some("nonce")));
    // https://www.rfc-editor.org/rfc/rfc8489#section-9.2.2
    let key: Vec<u8> = <md5::Md5 as md5::Digest>::digest("user:realm:secret").to_vec();
    let signed = &second[..second.len() - 24];
    let signature = gatherer
        .crypto
        .sha1_hmac_provider
        .sha1_hmac(&key, &[signed]);
    assert_eq!(second[second.len() - 20..], signature);
    let granted = stun::Writer::new(stun::ALLOCATE, Class::Success, asked.transaction)
        .addresses(address("203.0.113.7:61000"), Some(relay))
        .lifetime(600)
        .finish();
    assert_eq!(
        gatherer.receive(now, socket, server, &granted),
        Some(Some(Found::Relayed { socket, relay }))
    );
    assert!(!gatherer.is_busy());

    assert!(gatherer.relay(now, relay, peer, b"hello", &mut out));
    let sent = Message::parse(&out[0].data).unwrap();
    assert_eq!((sent.method, sent.peer), (stun::SEND, Some(peer)));
    assert_eq!(sent.data, Some(&b"hello"[..]));
    out.clear();
    gatherer.step(now, &mut out);
    let permission = Message::parse(&out[0].data).unwrap();
    assert_eq!(permission.method, stun::CREATE_PERMISSION);
    let granted = stun::Writer::new(
        stun::CREATE_PERMISSION,
        Class::Success,
        permission.transaction,
    )
    .finish();
    assert_eq!(gatherer.receive(now, socket, server, &granted), Some(None));

    let reply = stun::Writer::new(stun::DATA_INDICATION, Class::Indication, [7; 12])
        .peer(peer)
        .data(b"hi")
        .finish();
    assert_eq!(
        gatherer.receive(now, socket, server, &reply),
        Some(Some(Found::Data {
            relay,
            peer,
            data: b"hi".to_vec()
        }))
    );
    // The permission runs out before the address does.
    assert_eq!(gatherer.next_step(), Some(now + PERMISSION_STEP));
    out.clear();
    gatherer.close(&mut out);
    let released = Message::parse(&out[0].data).unwrap();
    assert_eq!(
        (released.method, released.lifetime),
        (stun::REFRESH, Some(0))
    );
}

const PERMISSION_STEP: Duration = Duration::from_secs(240);
