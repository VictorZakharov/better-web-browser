use super::*;

/// The shape of a Chrome offer, shortened.
pub(crate) const CHROME_OFFER: &str = "v=0\r\n\
o=- 4611731400430051336 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
a=group:BUNDLE 0 1\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS stream\r\n\
m=audio 9 UDP/TLS/RTP/SAVPF 111 63 0\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n\
a=candidate:1 1 udp 2122260223 4f2b.local 51234 typ host\r\n\
a=ice-ufrag:EsAw\r\na=ice-pwd:P2uYro0UCOQ4zxjKXaWCBui1\r\na=ice-options:trickle\r\n\
a=fingerprint:sha-256 D2:FA:0E:C3:22:59:5E:14:95:69:92:3D:13:B4:84:24:2C:C2:A2:C0:3E:FD:34:8E:5E:EA:6F:AF:52:CE:E6:0F\r\n\
a=setup:actpass\r\na=mid:0\r\na=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid\r\n\
a=sendrecv\r\na=msid:stream track\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\n\
a=rtcp-fb:111 transport-cc\r\na=fmtp:111 minptime=10;useinbandfec=1\r\na=rtpmap:63 red/48000/2\r\n\
m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\n\
a=ice-ufrag:EsAw\r\na=ice-pwd:P2uYro0UCOQ4zxjKXaWCBui1\r\n\
a=fingerprint:sha-256 D2:FA:0E:C3:22:59:5E:14:95:69:92:3D:13:B4:84:24:2C:C2:A2:C0:3E:FD:34:8E:5E:EA:6F:AF:52:CE:E6:0F\r\n\
a=setup:actpass\r\na=mid:1\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n";

#[test]
fn reads_a_chrome_offer_and_writes_the_same_meaning() {
    let offer = Description::parse(CHROME_OFFER).unwrap();
    assert_eq!(offer.version, 2);
    assert_eq!(offer.bundle, ["0", "1"]);
    let [audio, data] = &offer.sections[..] else {
        panic!("two sections");
    };
    assert_eq!(audio.kind, Kind::Audio);
    assert_eq!(audio.transport.setup, Some(Setup::Either));
    assert_eq!(audio.codecs[0].parameter("useinbandfec"), Some("1"));
    assert!(audio.codecs[0].is("OPUS"));
    assert_eq!(audio.codecs[2].name, "PCMU/8000");
    assert_eq!(audio.streams, [("stream".into(), "track".into())]);
    assert_eq!(audio.candidates.len(), 1);
    assert_eq!(data.max_message_size, Some(262_144));
    assert_eq!(Description::parse(&offer.to_string()).unwrap(), offer);
}

#[test]
fn refuses_malformed_descriptions() {
    for bad in [
        "",
        "hello",
        "s=-\r\nv=0\r\n",
        "v=1\r\n",
        "v=0\r\nm=audio\r\n",
        "v=0\r\nm=audio 9 X 0\r\na=mid:a\r\nm=audio 9 X 0\r\na=mid:a\r\n",
        "v=0\r\na=group:BUNDLE a\r\n",
        "v=0\r\nm=audio 9 X 0\r\na=ice-pwd:short\r\n",
        "v=0\r\nm=audio 9 X 0\r\na=setup:sideways\r\n",
    ] {
        assert!(Description::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_section_without_a_port_is_only_rejected_outside_the_bundle() {
    let text = "v=0\r\na=group:BUNDLE a\r\nm=audio 9 X 0\r\na=mid:a\r\n\
                m=video 0 X 96\r\na=mid:b\r\nm=video 0 X 96\r\na=mid:c\r\na=bundle-only\r\n";
    let parsed = Description::parse(text).unwrap();
    let rejected: Vec<_> = parsed
        .sections
        .iter()
        .map(|section| parsed.is_rejected(section))
        .collect();
    assert_eq!(rejected, [false, true, false]);
}
