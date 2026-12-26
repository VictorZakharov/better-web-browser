//! What script asks of its connections.

use super::*;
use breeze_webrtc::sdp::{Codec, Direction, Kind};
use breeze_webrtc::{
    ChannelOptions, Configuration, DescriptionKind, Error, ErrorKind, TransceiverOptions,
    parse_server_url,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// One message, as large as Chrome accepts.
const MAX_MESSAGE_BYTES: usize = 256 * 1024;

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::Type, message)
}

fn failure(error: &Error) -> Value {
    json!({ "name": error.kind.name(), "message": error.message })
}

pub(super) fn capabilities(kind: &str) -> Value {
    let kind = Kind::parse(kind);
    if !kind.is_media() {
        return Value::Null;
    }
    let (codecs, extensions) = breeze_webrtc::capabilities(&kind);
    json!({
        "codecs": codecs.iter().map(breeze_webrtc::describe_codec).collect::<Vec<_>>(),
        "headerExtensions": extensions
            .into_iter()
            .map(|(_, uri)| json!({ "uri": uri }))
            .collect::<Vec<_>>(),
    })
}

fn configuration(value: &Value) -> Result<Configuration, Error> {
    let mut servers = Vec::new();
    for entry in value["servers"].as_array().into_iter().flatten() {
        let mut server = parse_server_url(entry["url"].as_str().unwrap_or_default())?;
        if server.relay {
            let text = |name: &str| entry[name].as_str().map(str::to_owned);
            let (Some(user), Some(password)) = (text("username"), text("credential")) else {
                return Err(Error::new(
                    ErrorKind::InvalidAccess,
                    "a TURN server needs a username and a credential",
                ));
            };
            (server.user, server.password) = (user, password);
        }
        servers.push(server);
    }
    Ok(Configuration {
        servers,
        relay_only: value["relay"] == true,
    })
}

fn channel_options(value: &Value) -> ChannelOptions {
    let text = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let number = |name: &str| value[name].as_u64().and_then(|value| value.try_into().ok());
    ChannelOptions {
        label: text("label"),
        protocol: text("protocol"),
        unordered: value["ordered"] == false,
        max_packet_life_time: number("maxPacketLifeTime"),
        max_retransmits: number("maxRetransmits"),
        negotiated: number("negotiated"),
    }
}

fn strings(value: &Value) -> Vec<String> {
    let texts = value.as_array().into_iter().flatten();
    texts.filter_map(Value::as_str).map(str::to_owned).collect()
}

fn direction(value: &Value) -> Result<Direction, Error> {
    value
        .as_str()
        .and_then(Direction::parse)
        .ok_or_else(|| invalid("unknown direction"))
}

fn transceiver_options(value: &Value) -> Result<TransceiverOptions, Error> {
    Ok(TransceiverOptions {
        kind: Kind::parse(value["kind"].as_str().unwrap_or_default()),
        direction: direction(&value["direction"])?,
        track: value["track"].as_str().unwrap_or_default().to_owned(),
        streams: strings(&value["streams"]),
        by_add_track: value["byAddTrack"] == true,
    })
}

fn number(value: &Value) -> u32 {
    value
        .as_u64()
        .and_then(|value| value.try_into().ok())
        .unwrap_or(0)
}

fn call(peer: &mut Peer, method: &str, value: &Value) -> Result<Value, Error> {
    let now = Instant::now();
    connection_call(peer, method, value, now)
        .or_else(|| description_call(peer, method, value, now))
        .or_else(|| transceiver_call(peer, method, value))
        .unwrap_or_else(|| Err(invalid("unknown connection operation")))
}

/// The answer of a call that has none.
fn done(result: Result<(), Error>) -> Result<Value, Error> {
    result.map(|()| Value::Null)
}

fn description_kind(value: &Value) -> Result<Option<DescriptionKind>, Error> {
    match value["type"].as_str() {
        None => Ok(None),
        Some(name) => DescriptionKind::parse(name)
            .map(Some)
            .ok_or_else(|| invalid("unknown description type")),
    }
}

fn description_call(
    peer: &mut Peer,
    method: &str,
    value: &Value,
    now: Instant,
) -> Option<Result<Value, Error>> {
    Some(match method {
        "createOffer" => peer
            .create_offer(value["iceRestart"] == true)
            .map(|offer| json!(offer)),
        "createAnswer" => peer.create_answer().map(|answer| json!(answer)),
        "setLocal" => description_kind(value)
            .and_then(|kind| peer.set_local(now, kind, value["sdp"].as_str().unwrap_or_default())),
        "setRemote" => set_remote(peer, value, now),
        "addCandidate" => done(add_candidate(peer, value, now)),
        _ => return None,
    })
}

fn set_remote(peer: &mut Peer, value: &Value, now: Instant) -> Result<Value, Error> {
    let kind = description_kind(value)?.ok_or_else(|| invalid("a description needs a type"))?;
    peer.set_remote(now, kind, value["sdp"].as_str().unwrap_or_default())
}

fn add_candidate(peer: &mut Peer, value: &Value, now: Instant) -> Result<(), Error> {
    let text = |name: &str| value[name].as_str();
    let index = value["index"].as_u64().map(|index| index as usize);
    peer.add_candidate(
        now,
        text("candidate").unwrap_or_default(),
        text("mid"),
        index,
        text("user"),
    )
}

fn transceiver_call(peer: &mut Peer, method: &str, value: &Value) -> Option<Result<Value, Error>> {
    let id = number(&value["id"]);
    Some(match method {
        "addTransceiver" => transceiver_options(value)
            .and_then(|options| peer.add_transceiver(options))
            .map(|added| json!(added)),
        "addTrack" => add_track(peer, value),
        "setDirection" => done(
            direction(&value["direction"]).and_then(|direction| peer.set_direction(id, direction)),
        ),
        "setStreams" => done(peer.set_streams(id, strings(&value["streams"]))),
        "setCodecs" => done(set_codecs(peer, id, value)),
        "stopTransceiver" => done(peer.stop_transceiver(id)),
        _ => return None,
    })
}

fn add_track(peer: &mut Peer, value: &Value) -> Result<Value, Error> {
    let used: Vec<u32> = value["used"]
        .as_array()
        .into_iter()
        .flatten()
        .map(number)
        .collect();
    let added = peer.add_track(transceiver_options(value)?, &used)?;
    Ok(json!(added))
}

fn set_codecs(peer: &mut Peer, id: u32, value: &Value) -> Result<(), Error> {
    let codecs = value["codecs"].as_array().into_iter().flatten();
    let codecs = codecs.map(codec).collect::<Option<Vec<_>>>();
    let codecs = codecs.ok_or_else(|| invalid("invalid codec"))?;
    peer.set_codec_preferences(id, codecs)
}

fn connection_call(
    peer: &mut Peer,
    method: &str,
    value: &Value,
    now: Instant,
) -> Option<Result<Value, Error>> {
    Some(match method {
        "step" => {
            peer.step(now);
            Ok(Value::Null)
        }
        "configure" => {
            done(configuration(value).and_then(|configuration| peer.configure(configuration)))
        }
        "restartIce" => done(peer.restart_ice()),
        "createChannel" => peer
            .create_channel(now, channel_options(value))
            .map(|channel| json!(channel)),
        "closeChannel" => {
            peer.close_channel(now, number(&value["id"]));
            Ok(Value::Null)
        }
        "needsNegotiation" => Ok(json!(peer.needs_negotiation())),
        "statistics" => Ok(peer.statistics()),
        _ => return None,
    })
}

/// A codec as script names it: `mimeType`, `clockRate`, `channels` and `sdpFmtpLine`.
fn codec(value: &Value) -> Option<Codec> {
    let (_, name) = value["mimeType"].as_str()?.split_once('/')?;
    let mut name = format!("{name}/{}", value["clockRate"].as_u64()?);
    if let Some(channels) = value["channels"].as_u64().filter(|channels| *channels > 1) {
        name.push_str(&format!("/{channels}"));
    }
    Some(Codec {
        payload: 0,
        name,
        parameters: value["sdpFmtpLine"].as_str().unwrap_or_default().to_owned(),
        feedback: Vec::new(),
    })
}

fn milliseconds(time: SystemTime) -> f64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    (since.as_secs_f64() * 1_000.0).floor()
}

impl PeerConnections {
    /// Answers with the number under which `peerCreate` finds the certificate.
    pub(super) fn add_certificate(&mut self) -> Option<Value> {
        if self.certificates.len() >= MAX_CERTIFICATES {
            return None;
        }
        const LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
        Some(match Certificate::generate(LIFETIME) {
            Err(error) => json!({ "error": failure(&error) }),
            Ok(certificate) => {
                let answer = json!({
                    "index": self.certificates.len(),
                    "fingerprint": certificate.fingerprint,
                    "expires": milliseconds(certificate.expires),
                });
                self.certificates.push(certificate);
                answer
            }
        })
    }

    pub(super) fn create(&mut self, connection: u32, text: &str) -> Value {
        let value: Value = serde_json::from_str(text).unwrap_or_default();
        let certificate = value["certificate"]
            .as_u64()
            .and_then(|index| self.certificates.get(index as usize))
            .cloned();
        let created = configuration(&value).and_then(|configuration| {
            let certificate = match certificate {
                Some(certificate) => certificate,
                None => Certificate::generate(Duration::from_secs(30 * 24 * 60 * 60))?,
            };
            Ok(Peer::new(Instant::now(), configuration, &certificate))
        });
        match created {
            Err(error) => json!({ "error": failure(&error) }),
            Ok(peer) => {
                let snapshot = peer.snapshot();
                self.peers.insert(connection, peer);
                json!({ "id": connection, "snapshot": snapshot })
            }
        }
    }

    pub(super) fn call(
        &mut self,
        connection: u32,
        client: RequestClient,
        method: &str,
        text: &str,
    ) -> Report {
        if method == "close" {
            return self.close(connection, client);
        }
        let result = match self.peers.get_mut(&connection) {
            Some(peer) => call(
                peer,
                method,
                &serde_json::from_str(text).unwrap_or_default(),
            ),
            None => Err(Error::new(
                ErrorKind::InvalidState,
                "the connection is closed",
            )),
        };
        self.answer(
            connection,
            client,
            result,
            !matches!(method, "step" | "statistics"),
        )
    }

    pub(super) fn send_message(
        &mut self,
        connection: u32,
        client: RequestClient,
        channel: u32,
        binary: bool,
        data: Vec<u8>,
    ) -> Report {
        let result = match self.peers.get_mut(&connection) {
            _ if data.len() > MAX_MESSAGE_BYTES => Err(invalid("the message is too large")),
            Some(peer) => peer
                .send(Instant::now(), channel, binary, data)
                .map(|()| Value::Null),
            None => Err(Error::new(
                ErrorKind::InvalidState,
                "the connection is closed",
            )),
        };
        self.answer(connection, client, result, false)
    }

    fn answer(
        &mut self,
        connection: u32,
        client: RequestClient,
        result: Result<Value, Error>,
        changes: bool,
    ) -> Report {
        let mut report = self.collect(connection, client);
        match result {
            Ok(value) => {
                report.text["value"] = value;
                if changes
                    && report.text["snapshot"].is_null()
                    && let Some(peer) = self.peers.get(&connection)
                {
                    report.text["snapshot"] = peer.snapshot();
                }
            }
            Err(error) => report.text["error"] = failure(&error),
        }
        report
    }

    fn close(&mut self, connection: u32, client: RequestClient) -> Report {
        let mut text = json!({ "events": [] });
        self.media.close(connection);
        if let Some(mut peer) = self.peers.remove(&connection) {
            peer.close(Instant::now());
            text["snapshot"] = peer.snapshot();
            let output = peer.take_output();
            self.send(connection, client, output.datagrams);
            self.outgoing.push(PeerSocketAction {
                connection,
                client,
                operation: PeerSocketOperation::Close,
            });
        }
        Report {
            text,
            bytes: Vec::new(),
        }
    }
}
