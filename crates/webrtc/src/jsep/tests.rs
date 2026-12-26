use super::*;

pub(super) fn negotiator(name: &str) -> Negotiator {
    let byte = format!("{:02X}", name.len());
    Negotiator::new(format!("sha-256 {}", vec![byte; 32].join(":")))
}

fn options(kind: sdp::Kind, direction: Direction, by_add_track: bool) -> TransceiverOptions {
    TransceiverOptions {
        kind,
        direction,
        track: "track".into(),
        streams: vec!["stream".into()],
        by_add_track,
    }
}

fn audio(direction: Direction) -> TransceiverOptions {
    options(sdp::Kind::Audio, direction, false)
}

/// `from` offers and `to` answers. Returns what each of them learned.
fn negotiate(from: &mut Negotiator, to: &mut Negotiator) -> (Changes, Changes) {
    let offer = from.create_offer(false).unwrap();
    from.apply(Side::Local, Kind::Offer, &offer).unwrap();
    let heard = to.apply(Side::Remote, Kind::Offer, &offer).unwrap();
    let answer = to.create_answer().unwrap();
    to.apply(Side::Local, Kind::Answer, &answer).unwrap();
    let learned = from.apply(Side::Remote, Kind::Answer, &answer).unwrap();
    assert_eq!(from.signaling, Signaling::Stable);
    assert_eq!(to.signaling, Signaling::Stable);
    (learned, heard)
}

fn mids(negotiator: &Negotiator) -> Vec<Option<&str>> {
    negotiator
        .transceivers
        .iter()
        .map(|transceiver| transceiver.mid.as_deref())
        .collect()
}

#[test]
fn an_offered_track_arrives_and_the_answer_can_send_back() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    a.add_transceiver(audio(Direction::SendRecv));
    // `addTrack` before the offer arrives: the offered section uses it.
    b.add_transceiver(options(sdp::Kind::Audio, Direction::SendRecv, true));
    assert!(a.needs_negotiation());
    let (learned, heard) = negotiate(&mut a, &mut b);
    assert_eq!((learned.added.len(), heard.added.len()), (1, 1));
    assert_eq!(b.transceivers.len(), 1);
    assert_eq!(a.transceivers[0].current, Some(Direction::SendRecv));
    assert_eq!(b.transceivers[0].remote.streams, ["stream"]);
    let agreed = learned.agreed.unwrap();
    assert!(agreed.controlling);
    assert_eq!(agreed.remote.sections[0].direction, Direction::SendRecv);
    assert!(!a.needs_negotiation() && !b.needs_negotiation());
}

#[test]
fn a_received_track_ends_when_the_sender_turns_away() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    let id = a.add_transceiver(audio(Direction::SendRecv));
    negotiate(&mut a, &mut b);
    assert_eq!(a.transceivers[0].current, Some(Direction::SendOnly));
    a.transceiver(id).unwrap().direction = Direction::Inactive;
    assert!(a.needs_negotiation());
    let (_, heard) = negotiate(&mut a, &mut b);
    assert_eq!(heard.removed, [b.transceivers[0].id]);
    assert!(!b.transceivers[0].remote.receiving);
    a.transceiver(id).unwrap().direction = Direction::SendOnly;
    let (_, heard) = negotiate(&mut a, &mut b);
    assert_eq!(heard.added, [b.transceivers[0].id]);
}

#[test]
fn a_stopped_transceiver_leaves_its_place_to_the_next_one() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    let first = a.add_transceiver(audio(Direction::SendRecv));
    a.add_transceiver(audio(Direction::SendRecv));
    negotiate(&mut a, &mut b);
    assert_eq!(mids(&a), [Some("0"), Some("1")]);
    a.stop(first).unwrap();
    assert!(a.needs_negotiation());
    negotiate(&mut a, &mut b);
    assert_eq!((a.transceivers.len(), b.transceivers.len()), (1, 1));
    a.add_transceiver(options(sdp::Kind::Video, Direction::SendRecv, false));
    negotiate(&mut a, &mut b);
    let sections = &a.local().unwrap().description.sections;
    assert_eq!(sections.len(), 2);
    assert_eq!(
        (&sections[0].kind, &*sections[0].mid),
        (&sdp::Kind::Video, "2")
    );
}

#[test]
fn a_remote_offer_can_be_rolled_back() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    a.add_transceiver(audio(Direction::SendRecv));
    let offer = a.create_offer(false).unwrap();
    let heard = b.apply(Side::Remote, Kind::Offer, &offer).unwrap();
    let brought = b.transceivers[0].id;
    assert_eq!(heard.added, [brought]);
    let changes = b.apply(Side::Remote, Kind::Rollback, "").unwrap();
    assert_eq!(changes.removed, [brought]);
    assert!(b.transceivers.is_empty());
    assert_eq!(b.signaling, Signaling::Stable);
    // Repeating the offer does not pile up transceivers either.
    b.apply(Side::Remote, Kind::Offer, &offer).unwrap();
    b.apply(Side::Remote, Kind::Offer, &offer).unwrap();
    assert_eq!(b.transceivers.len(), 1);
}

#[test]
fn crossing_offers_resolve_when_one_side_yields() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    a.add_transceiver(audio(Direction::SendRecv));
    let own = b.add_transceiver(options(sdp::Kind::Video, Direction::SendRecv, false));
    let from_a = a.create_offer(false).unwrap();
    a.apply(Side::Local, Kind::Offer, &from_a).unwrap();
    let from_b = b.create_offer(false).unwrap();
    b.apply(Side::Local, Kind::Offer, &from_b).unwrap();
    b.apply(Side::Remote, Kind::Offer, &from_a).unwrap();
    assert_eq!(b.transceiver(own).unwrap().mid, None);
    let answer = b.create_answer().unwrap();
    b.apply(Side::Local, Kind::Answer, &answer).unwrap();
    a.apply(Side::Remote, Kind::Answer, &answer).unwrap();
    assert!(b.needs_negotiation(), "its own offer still waits");
    negotiate(&mut b, &mut a);
    assert_eq!(b.local().unwrap().description.sections.len(), 2);
    assert!(!b.needs_negotiation());
}

#[test]
fn a_restart_changes_the_credentials_of_both_sides() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    a.wants_data = true;
    negotiate(&mut a, &mut b);
    let before = (a.credentials().clone(), b.credentials().clone());
    a.restart_ice();
    assert!(a.needs_negotiation());
    let (learned, _) = negotiate(&mut a, &mut b);
    assert_ne!(*a.credentials(), before.0);
    assert_ne!(*b.credentials(), before.1);
    assert_eq!(
        learned.agreed.unwrap().remote.transport().unwrap().ice_user,
        b.credentials().0
    );
    assert!(!a.needs_negotiation());
}

#[test]
fn descriptions_are_refused_when_they_do_not_fit() {
    let (mut a, mut b) = (negotiator("a"), negotiator("bb"));
    a.wants_data = true;
    let offer = a.create_offer(false).unwrap();
    let kind = |result: Result<Changes>| result.unwrap_err().kind;
    assert_eq!(
        kind(b.apply(Side::Local, Kind::Answer, &offer)),
        ErrorKind::InvalidState
    );
    assert_eq!(
        kind(b.apply(Side::Local, Kind::Offer, &offer)),
        ErrorKind::InvalidModification
    );
    assert_eq!(
        kind(b.apply(Side::Remote, Kind::Offer, "v=0\r\nm=\r\n")),
        ErrorKind::Sdp
    );
    let without = offer
        .lines()
        .filter(|line| !line.starts_with("a=fingerprint"))
        .collect::<Vec<_>>()
        .join("\r\n");
    assert_eq!(
        kind(b.apply(Side::Remote, Kind::Offer, &without)),
        ErrorKind::InvalidAccess
    );
    assert_eq!(b.signaling, Signaling::Stable);
    assert_eq!(
        kind(b.create_answer().map(|_| Changes::default())),
        ErrorKind::InvalidState
    );
}

#[test]
fn what_an_offer_leaves_out_of_the_bundle_is_refused() {
    let mut a = negotiator("a");
    a.add_transceiver(audio(Direction::SendRecv));
    a.add_transceiver(options(sdp::Kind::Video, Direction::SendRecv, false));
    let offer = a.create_offer(false).unwrap();
    let unbundled = offer.replace("a=group:BUNDLE 0 1\r\n", "");
    let mut b = negotiator("bb");
    b.apply(Side::Remote, Kind::Offer, &unbundled).unwrap();
    let answer = Description::parse(&b.create_answer().unwrap()).unwrap();
    let ports: Vec<_> = answer.sections.iter().map(|section| section.port).collect();
    assert_eq!(ports, [9, 0]);
}

#[test]
fn a_chrome_offer_gets_a_matching_answer() {
    let mut b = negotiator("bb");
    b.apply(Side::Remote, Kind::Offer, sdp::CHROME_OFFER)
        .unwrap();
    let answer = Description::parse(&b.create_answer().unwrap()).unwrap();
    assert_eq!(answer.bundle, ["0", "1"]);
    let audio = &answer.sections[0];
    assert_eq!(audio.formats, ["111", "0"]);
    assert_eq!(audio.direction, Direction::RecvOnly);
    assert_eq!(audio.transport.setup, Some(Setup::Active));
    assert_eq!(answer.sections[1].sctp_port, Some(5000));
    b.apply(Side::Local, Kind::Answer, &answer.to_string())
        .unwrap();
}
