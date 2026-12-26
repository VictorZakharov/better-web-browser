//! What a connection tells script.

use super::*;
use breeze_webrtc::Event;

pub(super) fn report(
    peer: &mut Peer,
    media: &mut super::media::Media,
    connection: u32,
    events: Vec<Event>,
) -> Report {
    let mut bytes = Vec::new();
    let mut list = Vec::new();
    let mut changed = false;
    for event in events {
        list.push(match event {
            Event::State => {
                changed = true;
                continue;
            }
            Event::NegotiationNeeded => json!({ "type": "negotiationneeded" }),
            Event::Candidate {
                candidate,
                mid,
                index,
                user,
            } => {
                // The descriptions name every candidate.
                changed = true;
                json!({
                    "type": "candidate",
                    "candidate": candidate,
                    "mid": mid,
                    "index": index,
                    "user": user,
                })
            }
            Event::CandidateError { url, code, text } => {
                json!({ "type": "candidateerror", "url": url, "code": code, "text": text })
            }
            Event::Channel { channel, options } => json!({
                "type": "channel",
                "channel": channel,
                "label": options.label,
                "protocol": options.protocol,
                "ordered": !options.unordered,
                "maxPacketLifeTime": options.max_packet_life_time,
                "maxRetransmits": options.max_retransmits,
            }),
            Event::ChannelOpen { channel, stream } => {
                json!({ "type": "open", "channel": channel, "stream": stream })
            }
            Event::ChannelMessage {
                channel,
                binary: false,
                data,
            } => json!({
                "type": "message",
                "channel": channel,
                "text": String::from_utf8_lossy(&data),
            }),
            Event::ChannelMessage {
                channel,
                binary: true,
                data,
            } => {
                bytes.push(data);
                json!({ "type": "message", "channel": channel, "bytes": bytes.len() })
            }
            Event::ChannelBuffered {
                channel,
                bytes: buffered,
            } => json!({ "type": "buffered", "channel": channel, "amount": buffered }),
            Event::ChannelClosed { channel } => json!({ "type": "close", "channel": channel }),
            Event::Frame(frame) => {
                let end = (connection, frame.transceiver);
                if !media.receive(Instant::now(), peer, end, &frame) {
                    continue;
                }
                json!({ "type": "arrived", "transceiver": frame.transceiver })
            }
            Event::KeyFrameWanted { transceiver } => {
                media.want_key_frame((connection, transceiver));
                continue;
            }
        });
    }
    Report {
        text: json!({ "events": list, "changed": changed }),
        bytes,
    }
}
