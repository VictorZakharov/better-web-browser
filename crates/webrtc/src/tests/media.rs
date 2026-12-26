use super::network::Network;
use crate::{Event, MediaFrame, TransceiverOptions, sdp};
use std::time::Duration;

fn options(kind: sdp::Kind) -> TransceiverOptions {
    TransceiverOptions {
        kind,
        direction: sdp::Direction::SendRecv,
        track: "track".into(),
        streams: vec!["stream".into()],
        by_add_track: true,
    }
}

fn frames(network: &Network, side: usize) -> Vec<&MediaFrame> {
    network.sides[side]
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Frame(frame) => Some(frame),
            _ => None,
        })
        .collect()
}

#[test]
fn audio_and_video_frames_arrive_whole() {
    let mut network = Network::new();
    let audio = network.sides[0]
        .peer
        .add_track(options(sdp::Kind::Audio), &[])
        .unwrap();
    let video = network.sides[0]
        .peer
        .add_track(options(sdp::Kind::Video), &[])
        .unwrap();
    network.negotiate(0);
    assert!(network.run(Duration::from_secs(5), Network::connected));
    // One access unit: parameter sets, then a key frame larger than a datagram.
    let mut unit = Vec::new();
    unit.extend([0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x1f, 0x8c, 0x68]);
    unit.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]);
    unit.extend([0, 0, 0, 1, 0x65]);
    unit.extend((0..6000_u32).map(|number| (number % 251) as u8 | 4));
    for number in 0..5_u64 {
        let now = network.now;
        let side = &mut network.sides[0].peer;
        side.send_frame(
            now,
            audio,
            "opus",
            number * 960,
            &[0xfc, 0xff, 0xfe, number as u8],
        );
        side.send_frame(now, video, "H264", number * 3000, &unit);
        network.run(Duration::from_millis(33), |_| false);
    }
    network.run(Duration::from_secs(1), |network| {
        frames(network, 1).len() == 10
    });
    let received = frames(&network, 1);
    let of = |codec: &str| {
        received
            .iter()
            .filter(|frame| frame.codec.eq_ignore_ascii_case(codec))
            .collect::<Vec<_>>()
    };
    assert_eq!(of("opus").len(), 5, "{received:?}");
    assert_eq!(&*of("opus")[3].data, [0xfc, 0xff, 0xfe, 3]);
    assert_eq!(of("opus")[1].ticks - of("opus")[0].ticks, 960);
    assert_eq!(of("H264").len(), 5);
    assert_eq!(&*of("H264")[0].data, unit);
}

#[test]
fn a_receiver_can_ask_for_a_key_frame() {
    let mut network = Network::new();
    let video = network.sides[0]
        .peer
        .add_track(options(sdp::Kind::Video), &[])
        .unwrap();
    network.negotiate(0);
    assert!(network.run(Duration::from_secs(5), Network::connected));
    let unit = [0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
    let now = network.now;
    network.sides[0]
        .peer
        .send_frame(now, video, "H264", 0, &unit);
    assert!(network.run(Duration::from_secs(1), |network| {
        !frames(network, 1).is_empty()
    }));
    let transceiver = frames(&network, 1)[0].transceiver;
    let now = network.now;
    network.sides[1].peer.request_key_frame(now, transceiver);
    assert!(network.run(Duration::from_secs(1), |network| {
        network.sides[0]
            .events
            .contains(&Event::KeyFrameWanted { transceiver: video })
    }));
}
