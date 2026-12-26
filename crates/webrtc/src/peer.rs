//! One `RTCPeerConnection`, without the objects a page holds.

mod candidates;
mod drive;
mod state;

pub use state::describe_codec;

use crate::certificate::Certificate;
use crate::channels::{ChannelOptions, Channels};
use crate::error::{Error, ErrorKind, Result};
use crate::gather::{Datagram, Gatherer, IceServer};
use crate::jsep::{Kind, Negotiator, Side, TransceiverOptions};
use crate::sdp::{self, Direction};
use crate::{engine, jsep};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use str0m::Rtc;
use str0m::config::CryptoProvider;

#[derive(Clone, Debug, Default)]
pub struct Configuration {
    pub servers: Vec<IceServer>,
    /// `iceTransportPolicy: "relay"`: the other side only learns a relay's address.
    pub relay_only: bool,
}

/// What the owner has to do for the peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Open UDP sockets and call [`Peer::sockets_opened`].
    OpenSockets,
    /// Look up a host name and call [`Peer::resolved`].
    Resolve { id: u32, host: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaFrame {
    pub transceiver: u32,
    pub codec: String,
    /// In ticks of the codec's clock.
    pub ticks: u64,
    pub clock: u32,
    /// Nothing was lost before this frame.
    pub contiguous: bool,
    pub data: Arc<[u8]>,
}

/// What a page hears about.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The signaling, gathering or connection state, or a transceiver changed.
    State,
    NegotiationNeeded,
    /// `candidate` is empty at the end of a generation.
    Candidate {
        candidate: String,
        mid: String,
        index: usize,
        user: String,
    },
    CandidateError {
        url: String,
        code: u16,
        text: String,
    },
    /// The remote side opened a data channel.
    Channel {
        channel: u32,
        options: ChannelOptions,
    },
    ChannelOpen {
        channel: u32,
        stream: u16,
    },
    ChannelMessage {
        channel: u32,
        binary: bool,
        data: Vec<u8>,
    },
    ChannelBuffered {
        channel: u32,
        bytes: usize,
    },
    ChannelClosed {
        channel: u32,
    },
    Frame(MediaFrame),
    /// The receiver of this transceiver's video cannot go on without a key frame.
    KeyFrameWanted {
        transceiver: u32,
    },
}

/// What came out since the last call of [`Peer::take_output`].
#[derive(Debug, Default)]
pub struct Output {
    /// Socket, destination and contents.
    pub datagrams: Vec<(SocketAddr, SocketAddr, Vec<u8>)>,
    pub requests: Vec<Request>,
    pub events: Vec<Event>,
    /// When [`Peer::step`] is due.
    pub next: Option<Instant>,
}

#[derive(Clone, Debug)]
struct Socket {
    address: SocketAddr,
    /// The name that stands for the address, so that pages cannot read it.
    name: Option<String>,
}

#[derive(Debug)]
enum Lookup {
    Server(usize),
    Candidate { user: Option<String>, text: String },
}

pub struct Peer {
    configuration: Configuration,
    negotiator: Negotiator,
    rtc: Rtc,
    channels: Channels,
    gatherer: Gatherer,
    sockets: Vec<Socket>,
    opening: bool,
    gathering: state::Gathering,
    ice: state::Ice,
    dtls: state::Dtls,
    /// Since when no path has worked, while the connection should have one.
    searching: Option<Instant>,
    lookups: HashMap<u32, Lookup>,
    next_lookup: u32,
    remote_candidates: Vec<candidates::RemoteCandidate>,
    /// The remote generation that the connection uses.
    remote_user: Option<String>,
    needed: bool,
    traffic: state::Traffic,
    /// Where the media goes at the moment: the own socket and the other side.
    path: Option<(SocketAddr, SocketAddr)>,
    /// Estimated bits per second of the path to the other side.
    available: u32,
    datagrams: Vec<Datagram>,
    requests: Vec<Request>,
    events: Vec<Event>,
    next: Option<Instant>,
    closed: bool,
}

impl Peer {
    pub fn new(now: Instant, configuration: Configuration, certificate: &Certificate) -> Self {
        let crypto: Arc<CryptoProvider> = Arc::new(str0m::crypto::from_feature_flags());
        let mut rtc = engine::create(now, Arc::clone(&crypto), certificate.inner.clone());
        let fingerprint = rtc.direct_api().local_dtls_fingerprint().to_string();
        let negotiator = Negotiator::new(fingerprint);
        let (ufrag, pass) = negotiator.credentials().clone();
        rtc.direct_api()
            .set_local_ice_credentials(str0m::IceCreds { ufrag, pass });
        Self {
            configuration,
            negotiator,
            rtc,
            channels: Channels::default(),
            gatherer: Gatherer::new(crypto),
            sockets: Vec::new(),
            opening: false,
            gathering: state::Gathering::New,
            ice: state::Ice::New,
            dtls: state::Dtls::New,
            searching: None,
            lookups: HashMap::new(),
            next_lookup: 0,
            remote_candidates: Vec::new(),
            remote_user: None,
            needed: false,
            traffic: state::Traffic::default(),
            path: None,
            available: engine::INITIAL_BITS_PER_SECOND,
            datagrams: Vec::new(),
            requests: Vec::new(),
            events: Vec::new(),
            next: None,
            closed: false,
        }
    }

    fn open(&self) -> Result<()> {
        if self.closed {
            return Err(Error::new(
                ErrorKind::InvalidState,
                "the connection is closed",
            ));
        }
        Ok(())
    }

    pub fn configure(&mut self, configuration: Configuration) -> Result<()> {
        self.open()?;
        self.configuration = configuration;
        Ok(())
    }

    pub fn create_offer(&mut self, restart: bool) -> Result<String> {
        self.open()?;
        self.negotiator.create_offer(restart)
    }

    pub fn create_answer(&mut self) -> Result<String> {
        self.open()?;
        self.negotiator.create_answer()
    }

    /// Without a text, the description that the state calls for is created first.
    pub fn set_local(&mut self, now: Instant, kind: Option<Kind>, text: &str) -> Result<Value> {
        self.open()?;
        let kind = kind.unwrap_or(match self.negotiator.signaling {
            jsep::Signaling::Stable
            | jsep::Signaling::HaveLocalOffer
            | jsep::Signaling::HaveRemoteProvisional => Kind::Offer,
            jsep::Signaling::HaveRemoteOffer | jsep::Signaling::HaveLocalProvisional => {
                Kind::Answer
            }
        });
        let text = match kind {
            Kind::Rollback => String::new(),
            _ if !text.is_empty() => text.to_owned(),
            Kind::Offer => self.negotiator.create_offer(false)?,
            Kind::Answer | Kind::ProvisionalAnswer => self.negotiator.create_answer()?,
        };
        self.set(now, Side::Local, kind, &text)
    }

    pub fn set_remote(&mut self, now: Instant, kind: Kind, text: &str) -> Result<Value> {
        self.open()?;
        self.set(now, Side::Remote, kind, text)
    }

    fn set(&mut self, now: Instant, side: Side, kind: Kind, text: &str) -> Result<Value> {
        let changes = self.negotiator.apply(side, kind, text)?;
        if let Some(agreement) = &changes.agreed {
            engine::follow(&mut self.rtc, agreement)?;
            self.follow_remote(now, agreement);
        }
        if side == Side::Remote && kind != Kind::Rollback {
            self.add_described_candidates();
        }
        if changes.gather {
            self.gather(now);
        }
        self.needed = false;
        self.pump(now);
        Ok(json!({ "added": changes.added, "removed": changes.removed }))
    }

    pub fn add_transceiver(&mut self, options: TransceiverOptions) -> Result<u32> {
        self.open()?;
        let id = self.negotiator.add_transceiver(options);
        self.check_needed();
        Ok(id)
    }

    /// `addTrack`: `used` lists the transceivers that have sent before, which the page knows.
    pub fn add_track(&mut self, options: TransceiverOptions, used: &[u32]) -> Result<u32> {
        self.open()?;
        let Some(id) = self.negotiator.reusable(&options.kind, used) else {
            return self.add_transceiver(options);
        };
        let transceiver = self.negotiator.transceiver(id)?;
        transceiver.track = options.track;
        transceiver.streams = options.streams;
        transceiver.by_add_track = true;
        transceiver.direction = Direction::new(true, transceiver.direction.receives());
        self.check_needed();
        Ok(id)
    }

    pub fn set_direction(&mut self, id: u32, direction: Direction) -> Result<()> {
        self.open()?;
        self.negotiator.transceiver(id)?.direction = direction;
        self.check_needed();
        Ok(())
    }

    pub fn set_streams(&mut self, id: u32, streams: Vec<String>) -> Result<()> {
        self.open()?;
        self.negotiator.transceiver(id)?.streams = streams;
        self.check_needed();
        Ok(())
    }

    /// An empty list means Breeze's own choice.
    pub fn set_codec_preferences(&mut self, id: u32, codecs: Vec<sdp::Codec>) -> Result<()> {
        self.open()?;
        let transceiver = self.negotiator.transceiver(id)?;
        let known = crate::codecs::supported(&transceiver.kind);
        let all_known = codecs.iter().all(|codec| {
            known
                .iter()
                .any(|own| crate::codecs::same_coding(own, codec))
        });
        if !all_known || (!codecs.is_empty() && codecs.iter().all(|codec| codec.is("rtx"))) {
            return Err(Error::new(
                ErrorKind::InvalidModification,
                "a codec is not one of RTCRtpReceiver.getCapabilities",
            ));
        }
        transceiver.preferences = (!codecs.is_empty()).then_some(codecs);
        Ok(())
    }

    pub fn stop_transceiver(&mut self, id: u32) -> Result<()> {
        self.open()?;
        self.negotiator.stop(id)?;
        self.check_needed();
        Ok(())
    }

    pub fn restart_ice(&mut self) -> Result<()> {
        self.open()?;
        self.negotiator.restart_ice();
        self.check_needed();
        Ok(())
    }

    pub fn create_channel(&mut self, now: Instant, options: ChannelOptions) -> Result<u32> {
        self.open()?;
        let id = self.channels.create(&mut self.rtc, options)?;
        self.negotiator.wants_data = true;
        self.check_needed();
        self.pump(now);
        Ok(id)
    }

    pub fn send(&mut self, now: Instant, channel: u32, binary: bool, data: Vec<u8>) -> Result<()> {
        self.open()?;
        if data.len() as u64 > self.max_message_size() {
            return Err(Error::new(
                ErrorKind::Type,
                "the message is larger than the other side accepts",
            ));
        }
        self.channels.send(channel, binary, data)?;
        self.pump(now);
        Ok(())
    }

    pub fn close_channel(&mut self, now: Instant, channel: u32) {
        self.channels.close(channel);
        self.pump(now);
    }

    fn max_message_size(&self) -> u64 {
        let remote = self.negotiator.remote().and_then(|applied| {
            applied
                .description
                .sections
                .iter()
                .find(|section| section.kind == sdp::Kind::Application)
        });
        // https://www.rfc-editor.org/rfc/rfc8841#section-6.1
        match remote.map(|section| section.max_message_size) {
            Some(Some(0)) => jsep::MAX_MESSAGE_SIZE,
            Some(Some(size)) => size.min(jsep::MAX_MESSAGE_SIZE),
            _ => 65_536,
        }
    }

    /// Sends an encoded frame on a transceiver that may send.
    pub fn send_frame(&mut self, now: Instant, id: u32, codec: &str, ticks: u64, data: &[u8]) {
        let mid = self.negotiator.transceivers.iter().find_map(|transceiver| {
            let sends = transceiver.current.is_some_and(Direction::sends);
            (transceiver.id == id && sends).then(|| transceiver.mid.clone())?
        });
        let Some(mid) = mid.filter(|_| !self.closed) else {
            return;
        };
        // Losing a frame is no reason to end the connection.
        if engine::send(&mut self.rtc, now, &mid, codec, ticks, data).is_ok() {
            self.traffic.frames_sent += 1;
        }
        self.pump(now);
    }

    /// What the path to the other side carries, as far as that is known.
    pub fn available_bits_per_second(&self) -> u32 {
        self.available
    }

    pub fn request_key_frame(&mut self, now: Instant, id: u32) {
        let mid = self
            .negotiator
            .transceivers
            .iter()
            .find(|transceiver| transceiver.id == id)
            .and_then(|transceiver| transceiver.mid.as_deref());
        if let Some(mut writer) = mid.and_then(|mid| self.rtc.writer(mid.into())) {
            // Without the feedback in the agreement the sender repeats key frames by itself.
            let _ = writer.request_keyframe(None, str0m::media::KeyframeRequestKind::Pli);
        }
        self.pump(now);
    }

    pub fn close(&mut self, now: Instant) {
        if self.closed {
            return;
        }
        let _ = self.rtc.close();
        self.pump(now);
        self.gatherer.close(&mut self.datagrams);
        self.closed = true;
        self.events.clear();
        self.requests.clear();
        self.lookups.clear();
        self.next = None;
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn check_needed(&mut self) {
        let stable = self.negotiator.signaling == jsep::Signaling::Stable;
        if !self.closed && stable && !self.needed && self.negotiator.needs_negotiation() {
            self.needed = true;
            self.events.push(Event::NegotiationNeeded);
        } else if stable && self.needed && !self.negotiator.needs_negotiation() {
            self.needed = false;
        }
    }

    /// Whether the event that was announced still applies when its turn comes.
    pub fn needs_negotiation(&self) -> bool {
        !self.closed
            && self.negotiator.signaling == jsep::Signaling::Stable
            && self.negotiator.needs_negotiation()
    }

    pub fn take_output(&mut self) -> Output {
        Output {
            datagrams: self
                .datagrams
                .drain(..)
                .map(|datagram| (datagram.socket, datagram.to, datagram.data))
                .collect(),
            requests: std::mem::take(&mut self.requests),
            events: std::mem::take(&mut self.events),
            next: self.next,
        }
    }
}

/// How long to look for a path before the connection counts as failed.
const PATIENCE: Duration = Duration::from_secs(30);
