//! Two connections of one page, with the test in the place of the browser.

use super::*;
use crate::engine::script::ScriptOutcome;
use crate::renderer_protocol::{PeerDatagram, PeerSocket, PeerSocketEvent, PeerSocketOperation};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Instant;

mod media;

struct Page {
    dom: dom::Dom,
    runtime: ScriptRuntime,
    addresses: HashMap<u32, SocketAddr>,
    /// What the page asked to capture.
    captures: Vec<u64>,
}

impl Page {
    fn load(script: &str) -> Self {
        let html = format!(
            "<body><script>
            globalThis.run = text => (0, eval)(text);
            const note = (name, value) => document.body.setAttribute('data-' + name, String(value));
            {script}</script></body>"
        );
        let dom = dom::parse_with_scripting(&html, true);
        let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
        let initial = runtime.execute_initial(&script_inputs(&dom));
        check(&initial);
        let captures = initial.media_device_actions.iter();
        let captures = captures.map(|action| action.request_id).collect();
        Self {
            dom,
            runtime,
            addresses: HashMap::new(),
            captures,
        }
    }

    fn attribute(&self, name: &str) -> Option<String> {
        self.dom.elements_named("body").next().unwrap().attr(name)
    }

    /// Carries datagrams and lets time pass until the page has set `name`.
    fn wait(&mut self, name: &str) -> String {
        let end = Instant::now() + Duration::from_secs(20);
        let mut last = Instant::now();
        while Instant::now() < end {
            if let Some(value) = self.attribute(name) {
                return value;
            }
            self.carry();
            let now = Instant::now();
            check(&self.runtime.advance_time(now - last, 100));
            last = now;
            if !self.runtime.has_peer_socket_actions() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        panic!("{name} was not set; log: {:?}", self.attribute("data-log"));
    }

    fn carry(&mut self) {
        for action in self.runtime.take_peer_socket_actions() {
            match action.operation {
                PeerSocketOperation::Open => {
                    let port = 5000 + self.addresses.len() as u16;
                    let address = SocketAddr::from(([192, 168, 7, 1], port));
                    self.addresses.insert(action.connection, address);
                    let event = PeerSocketEvent::Opened(vec![PeerSocket {
                        address,
                        name: Some(format!("host{port}.local")),
                    }]);
                    self.deliver(action.connection, event);
                }
                PeerSocketOperation::Resolve { request, host } => {
                    assert!(host.ends_with(".local"));
                    let addresses = vec![[192, 168, 7, 1].into()];
                    let event = PeerSocketEvent::Resolved { request, addresses };
                    self.deliver(action.connection, event);
                }
                PeerSocketOperation::Send(datagrams) => {
                    for datagram in datagrams {
                        let to = self
                            .addresses
                            .iter()
                            .find(|(_, address)| **address == datagram.remote)
                            .map(|(connection, _)| *connection);
                        let Some(to) = to else { continue };
                        let turned = PeerDatagram {
                            socket: datagram.remote,
                            remote: datagram.socket,
                            data: datagram.data,
                        };
                        self.deliver(to, PeerSocketEvent::Received(vec![turned]));
                    }
                }
                PeerSocketOperation::Close => {
                    self.addresses.remove(&action.connection);
                }
            }
        }
    }

    fn deliver(&mut self, connection: u32, event: PeerSocketEvent) {
        check(&self.runtime.deliver_peer_socket_event(connection, event));
    }
}

fn check(outcome: &ScriptOutcome) {
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
}

/// Two connections that pass their descriptions and candidates to each other.
const PAIR: &str = r#"
    const a = new RTCPeerConnection(), b = new RTCPeerConnection(), log = [];
    const record = entry => { log.push(entry); note('log', log.join(' ')); };
    a.onicecandidate = ({candidate}) => b.addIceCandidate(candidate ?? undefined).catch(e => record('b:' + e));
    b.onicecandidate = ({candidate}) => a.addIceCandidate(candidate ?? undefined).catch(e => record('a:' + e));
    const connect = async (from = a, to = b) => {
        await from.setLocalDescription();
        await to.setRemoteDescription(from.localDescription);
        await to.setLocalDescription();
        await from.setRemoteDescription(to.localDescription);
    };
"#;

#[test]
fn data_channels_connect_talk_and_close() {
    let mut page = Page::load(&format!(
        "{PAIR}{}",
        r#"
        a.onconnectionstatechange = () => record('state:' + a.connectionState);
        a.onsignalingstatechange = () => record('signaling:' + a.signalingState);
        const ours = a.createDataChannel('chat', {ordered: false, maxRetransmits: 3, protocol: 'p'});
        const got = [];
        b.ondatachannel = ({channel}) => {
            note('channel', [channel.label, channel.ordered, channel.maxRetransmits, channel.protocol,
                channel.readyState, channel.negotiated].join());
            channel.onmessage = ({data}) => {
                got.push(typeof data === 'string' ? data : [...new Uint8Array(data)].join('-'));
                if (got.length === 4) { note('got', got.join('|')); channel.close(); }
            };
        };
        ours.onopen = async () => {
            ours.send('hällo');
            ours.send(new Uint8Array([1, 2, 3]).subarray(1));
            ours.send(new Blob(['x']));
            ours.send('after the blob');
            note('buffered', ours.bufferedAmount > 0);
        };
        ours.onclose = () => {
            note('closed', ours.readyState);
            a.close();
            note('ended', [a.connectionState, a.signalingState, a.iceConnectionState].join());
        };
        connect().catch(error => note('ended', error.stack));
        "#
    ));
    assert_eq!(page.wait("data-ended"), "closed,closed,closed");
    let read = |name: &str| page.attribute(name).unwrap_or_default();
    assert_eq!(read("data-channel"), "chat,false,3,p,open,false");
    assert_eq!(read("data-got"), "hällo|2-3|120|after the blob");
    assert_eq!(read("data-buffered"), "true");
    assert_eq!(read("data-closed"), "closed");
    assert_eq!(
        read("data-log"),
        "signaling:have-local-offer signaling:stable state:connecting state:connected"
    );
}

#[test]
fn the_page_never_sees_the_address() {
    let mut page = Page::load(&format!(
        "{PAIR}{}",
        r#"
        a.createDataChannel('');
        a.onconnectionstatechange = async () => {
            if (a.connectionState !== 'connected') return;
            const stats = [...(await a.getStats()).values()];
            note('seen', [a, b].map(each => each.localDescription.sdp + each.remoteDescription.sdp).join('')
                + JSON.stringify(stats));
        };
        connect();
        "#
    ));
    let seen = page.wait("data-seen");
    assert!(seen.contains("host5000.local"), "{seen}");
    assert!(!seen.contains("192.168"), "{seen}");
}

#[test]
fn negotiation_is_asked_for_once_and_can_begin_on_either_side() {
    let mut page = Page::load(&format!(
        "{PAIR}{}",
        r#"
        let asked = 0;
        a.onnegotiationneeded = async () => {
            asked++;
            await connect();
            if (asked === 1) {
                const transceiver = b.addTransceiver('audio', {direction: 'recvonly'});
                await connect(b, a);
                const [other] = a.getTransceivers();
                note('result', [asked, transceiver.mid === other.mid, transceiver.currentDirection,
                    other.direction, other.receiver.track.kind, a.getSenders().length].join());
            }
        };
        a.createDataChannel('one'); a.createDataChannel('two');
        "#
    ));
    assert_eq!(page.wait("data-result"), "1,true,inactive,recvonly,audio,1");
}

#[test]
fn wrong_input_is_refused_with_the_right_errors() {
    let mut page = Page::load(
        r#"
        const pc = new RTCPeerConnection({iceServers: [{urls: 'stun:stun.example'}]});
        const attempts = [
            () => new RTCPeerConnection({iceServers: [{urls: 'http://example.com'}]}),
            () => new RTCPeerConnection({iceServers: [{urls: 'turn:example.com'}]}),
            () => new RTCPeerConnection({iceTransportPolicy: 'none'}),
            () => pc.setRemoteDescription({type: 'answer', sdp: ''}),
            () => pc.setRemoteDescription({type: 'offer', sdp: 'nonsense'}),
            () => pc.addIceCandidate({candidate: 'candidate:1 1 udp 1 192.0.2.1 9 typ host'}),
            () => pc.addIceCandidate({candidate: 'x', sdpMid: '0'}),
            () => pc.createDataChannel('x', {maxRetransmits: 1, maxPacketLifeTime: 1}),
            () => pc.createDataChannel('x').send('early'),
            () => pc.createAnswer(),
            () => new RTCDataChannel(),
            () => RTCPeerConnection.generateCertificate({name: 'ECDSA', namedCurve: 'P-521'}),
            () => { pc.close(); pc.createDataChannel('late'); },
            () => pc.createOffer()
        ];
        (async () => {
            const names = [];
            for (const attempt of attempts)
                try { await attempt(); names.push('none'); } catch (error) { names.push(error.name); }
            note('names', names.join());
        })();
        "#,
    );
    assert_eq!(
        page.wait("data-names"),
        "SyntaxError,InvalidAccessError,TypeError,InvalidStateError,OperationError,TypeError,\
         InvalidStateError,TypeError,InvalidStateError,InvalidStateError,TypeError,\
         NotSupportedError,InvalidStateError,InvalidStateError"
    );
}

#[test]
fn a_certificate_is_shown_in_the_description() {
    let mut page = Page::load(
        r#"(async () => {
            const certificate = await RTCPeerConnection.generateCertificate({name: 'ECDSA', namedCurve: 'P-256'});
            const pc = new RTCPeerConnection({certificates: [certificate]});
            const {sdp} = await pc.createOffer({offerToReceiveAudio: true});
            const [{algorithm, value}] = certificate.getFingerprints();
            note('same', [sdp.toLowerCase().includes(`${algorithm} ${value}`), certificate.expires > Date.now(),
                /m=audio/.test(sdp), typeof __rtc, typeof __mediaTracks].join());
        })();"#,
    );
    assert_eq!(page.wait("data-same"), "true,true,true,undefined,undefined");
}
