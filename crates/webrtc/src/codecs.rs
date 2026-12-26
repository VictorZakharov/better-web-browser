//! The codecs and header extensions Breeze can really send and play, and how they are matched
//! with what the other side offers.

use crate::sdp::{Codec, Kind};

/// MID lets bundled media be told apart, the others feed the bandwidth estimate and the level
/// meter.
const EXTENSIONS: [(u8, &str, bool); 4] = [
    (1, "urn:ietf:params:rtp-hdrext:ssrc-audio-level", true),
    (
        2,
        "http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
        false,
    ),
    (
        3,
        "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
        false,
    ),
    (4, "urn:ietf:params:rtp-hdrext:sdes:mid", false),
];

/// What `RTCRtpSender.getCapabilities` lists.
pub fn capabilities(kind: &Kind) -> (Vec<Codec>, Vec<(u8, String)>) {
    (supported(kind), extensions(kind))
}

pub(crate) fn supported(kind: &Kind) -> Vec<Codec> {
    let codec = |payload, name: &str, parameters: &str, feedback: &[&str]| Codec {
        payload,
        name: name.into(),
        parameters: parameters.into(),
        feedback: feedback.iter().map(|text| (*text).into()).collect(),
    };
    const VIDEO: [&str; 5] = ["goog-remb", "transport-cc", "ccm fir", "nack", "nack pli"];
    match kind {
        Kind::Audio => vec![
            codec(
                111,
                "opus/48000/2",
                "minptime=10;useinbandfec=1",
                &["transport-cc"],
            ),
            codec(0, "PCMU/8000", "", &["transport-cc"]),
            codec(8, "PCMA/8000", "", &["transport-cc"]),
        ],
        Kind::Video => {
            // Windows encodes the baseline profile, which every browser accepts. Level 4 is
            // enough for 1080 rows.
            let h264 = |profile: &str| {
                format!("level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={profile}")
            };
            vec![
                codec(108, "H264/90000", &h264("42e028"), &VIDEO),
                codec(109, "rtx/90000", "apt=108", &[]),
                codec(102, "H264/90000", &h264("420028"), &VIDEO),
                codec(103, "rtx/90000", "apt=102", &[]),
            ]
        }
        Kind::Application | Kind::Other(_) => Vec::new(),
    }
}

pub(crate) fn extensions(kind: &Kind) -> Vec<(u8, String)> {
    EXTENSIONS
        .iter()
        .filter(|(_, _, audio_only)| !audio_only || *kind == Kind::Audio)
        .map(|(id, uri, _)| (*id, (*uri).into()))
        .collect()
}

/// Whether both describe the same coding, whatever number each side gives it.
pub(crate) fn same_coding(one: &Codec, other: &Codec) -> bool {
    let name = |codec: &Codec| codec.name.to_ascii_lowercase();
    if name(one) != name(other) {
        return false;
    }
    if !one.is("H264") {
        return true;
    }
    // https://www.rfc-editor.org/rfc/rfc6184#section-8.2.2
    let mode = |codec: &Codec| {
        codec
            .parameter("packetization-mode")
            .unwrap_or("0")
            .to_owned()
    };
    let profile = |codec: &Codec| {
        let id = codec.parameter("profile-level-id").unwrap_or("420010");
        let id = u32::from_str_radix(id, 16).unwrap_or(0);
        // The third bit of the constraints separates constrained from plain baseline.
        (id >> 16, (id >> 8) & 0x40)
    };
    mode(one) == mode(other) && profile(one) == profile(other)
}

fn is_retransmission(codec: &Codec) -> bool {
    codec.is("rtx")
}

fn protected(codec: &Codec) -> Option<u8> {
    codec.parameter("apt")?.parse().ok()
}

/// The offered codecs that `ours` has too, in the offerer's order and with its numbers, as an
/// answer lists them.
pub(crate) fn common(offered: &[Codec], ours: &[Codec]) -> Vec<Codec> {
    let mut result = Vec::new();
    for codec in offered.iter().filter(|codec| !is_retransmission(codec)) {
        let Some(own) = ours.iter().find(|own| same_coding(own, codec)) else {
            continue;
        };
        let mut agreed = own.clone();
        agreed.payload = codec.payload;
        agreed
            .feedback
            .retain(|feedback| codec.feedback.contains(feedback));
        result.push(agreed);
        let resent = |list: &[Codec], payload| {
            list.iter()
                .find(|codec| is_retransmission(codec) && protected(codec) == Some(payload))
                .cloned()
        };
        if let Some(rtx) = resent(offered, codec.payload)
            && resent(ours, own.payload).is_some()
        {
            result.push(rtx);
        }
    }
    result
}

/// Breeze's codecs in the page's preferred order, with numbers that agree with `known`: once a
/// number stands for a coding it keeps doing so for the whole connection.
pub(crate) fn offered(kind: &Kind, preferences: Option<&[Codec]>, known: &[Codec]) -> Vec<Codec> {
    let ours = supported(kind);
    let main: Vec<&Codec> = match preferences {
        Some(preferred) => preferred
            .iter()
            .filter_map(|wanted| ours.iter().find(|own| same_coding(own, wanted)))
            .filter(|codec| !is_retransmission(codec))
            .collect(),
        None => ours
            .iter()
            .filter(|codec| !is_retransmission(codec))
            .collect(),
    };
    let resending = preferences.is_none_or(|list| list.iter().any(is_retransmission));
    let mut used: Vec<u8> = known.iter().map(|codec| codec.payload).collect();
    let mut number = |wanted: u8| {
        let free = if used.contains(&wanted) {
            (96..128)
                .find(|payload| !used.contains(payload))
                .unwrap_or(wanted)
        } else {
            wanted
        };
        used.push(free);
        free
    };
    let mut result = Vec::new();
    for codec in main {
        let agreed = known.iter().find(|known| same_coding(known, codec));
        let mut own = codec.clone();
        own.payload = agreed.map_or_else(|| number(codec.payload), |agreed| agreed.payload);
        let payload = own.payload;
        result.push(own);
        let find = |list: &[Codec], payload| {
            list.iter()
                .find(|codec| is_retransmission(codec) && protected(codec) == Some(payload))
                .cloned()
        };
        if let Some(mut rtx) = find(&ours, codec.payload).filter(|_| resending) {
            rtx.payload = agreed
                .and_then(|agreed| find(known, agreed.payload))
                .map_or_else(|| number(rtx.payload), |known| known.payload);
            rtx.parameters = format!("apt={payload}");
            result.push(rtx);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264(payload: u8, parameters: &str) -> Codec {
        Codec {
            payload,
            name: "H264/90000".into(),
            parameters: parameters.into(),
            feedback: vec!["nack".into()],
        }
    }

    #[test]
    fn an_answer_uses_the_offered_numbers() {
        let mut rtx = h264(98, "apt=97");
        rtx.name = "rtx/90000".into();
        let offered = [
            h264(96, "packetization-mode=0;profile-level-id=42e01f"),
            h264(97, "packetization-mode=1;profile-level-id=42e034"),
            rtx,
        ];
        let agreed = common(&offered, &supported(&Kind::Video));
        let payloads: Vec<_> = agreed.iter().map(|codec| codec.payload).collect();
        assert_eq!(payloads, [97, 98]);
        assert_eq!(agreed[0].feedback, ["nack"]);
    }

    #[test]
    fn a_number_never_changes_its_meaning() {
        // The other side's Opus took the number that H.264 has here.
        let mut opus = supported(&Kind::Audio).remove(0);
        opus.payload = 108;
        let video = super::offered(&Kind::Video, None, &[opus.clone()]);
        assert!(video.iter().all(|codec| codec.payload != 108));
        assert_eq!(
            video[1].parameter("apt"),
            Some(&*video[0].payload.to_string())
        );
        assert_eq!(super::offered(&Kind::Audio, None, &[opus])[0].payload, 108);
    }

    #[test]
    fn preferences_reorder_and_leave_out() {
        let audio = supported(&Kind::Audio);
        let preferred = [audio[2].clone(), audio[0].clone()];
        let offered = super::offered(&Kind::Audio, Some(&preferred), &[]);
        let names: Vec<_> = offered.iter().map(|codec| &*codec.name).collect();
        assert_eq!(names, ["PCMA/8000", "opus/48000/2"]);
    }
}
