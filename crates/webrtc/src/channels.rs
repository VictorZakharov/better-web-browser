//! Data channels, with what pages expect beyond SCTP: numbers of their own, buffering and
//! orderly closing.
//!
//! https://www.w3.org/TR/webrtc/#peer-to-peer-data-api

use crate::error::{Error, ErrorKind, Result};
use crate::peer::Event;
use std::collections::VecDeque;
use str0m::Rtc;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelOptions {
    pub label: String,
    pub protocol: String,
    pub unordered: bool,
    pub max_packet_life_time: Option<u16>,
    pub max_retransmits: Option<u16>,
    /// Set when the page agreed on the stream with the other side by itself.
    pub negotiated: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelState {
    Connecting,
    Open,
    Closing,
    Closed,
}

#[derive(Debug)]
struct Channel {
    id: u32,
    inner: ChannelId,
    options: ChannelOptions,
    state: ChannelState,
    waiting: VecDeque<(bool, Vec<u8>)>,
    waiting_bytes: usize,
    /// What the page last heard about the bytes on their way.
    reported: usize,
    /// The stream is being reset.
    resetting: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Channels {
    list: Vec<Channel>,
    next: u32,
}

/// What a page may leave unsent in one channel, as in Chrome.
const MAX_BUFFERED: usize = 16 * 1024 * 1024;
const MAX_CHANNELS: usize = 1024;

impl Channels {
    pub(crate) fn create(&mut self, rtc: &mut Rtc, options: ChannelOptions) -> Result<u32> {
        if self.list.len() >= MAX_CHANNELS {
            return Err(Error::new(ErrorKind::Operation, "too many data channels"));
        }
        if let Some(stream) = options.negotiated {
            let used = self.list.iter().any(|channel| {
                channel.options.negotiated == Some(stream)
                    || rtc.direct_api().sctp_stream_id_by_channel_id(channel.inner) == Some(stream)
            });
            if used {
                return Err(Error::new(
                    ErrorKind::Operation,
                    format!("a data channel with the id {stream} exists"),
                ));
            }
        }
        let inner = rtc.direct_api().create_data_channel(ChannelConfig {
            label: options.label.clone(),
            ordered: !options.unordered,
            reliability: match (options.max_packet_life_time, options.max_retransmits) {
                (Some(lifetime), _) => Reliability::MaxPacketLifetime { lifetime },
                (None, Some(retransmits)) => Reliability::MaxRetransmits { retransmits },
                (None, None) => Reliability::Reliable,
            },
            negotiated: options.negotiated,
            protocol: options.protocol.clone(),
        });
        Ok(self.add(inner, options))
    }

    fn add(&mut self, inner: ChannelId, options: ChannelOptions) -> u32 {
        self.next += 1;
        self.list.push(Channel {
            id: self.next,
            inner,
            options,
            state: ChannelState::Connecting,
            waiting: VecDeque::new(),
            waiting_bytes: 0,
            reported: 0,
            resetting: false,
        });
        self.next
    }

    fn find(&mut self, id: u32) -> Result<&mut Channel> {
        self.list
            .iter_mut()
            .find(|channel| channel.id == id)
            .ok_or_else(|| Error::new(ErrorKind::InvalidState, "the data channel is closed"))
    }

    pub(crate) fn send(&mut self, id: u32, binary: bool, data: Vec<u8>) -> Result<()> {
        let channel = self.find(id)?;
        if channel.state != ChannelState::Open {
            return Err(Error::new(
                ErrorKind::InvalidState,
                "the data channel is not open",
            ));
        }
        if channel.reported.max(channel.waiting_bytes) + data.len() > MAX_BUFFERED {
            return Err(Error::new(
                ErrorKind::Operation,
                "the data channel's buffer is full",
            ));
        }
        // sctp-proto 0.10 puts nothing on the wire for an empty message, but counts it, and the
        // other side would then wait for it forever.
        if data.is_empty() {
            return Ok(());
        }
        channel.waiting_bytes += data.len();
        channel.waiting.push_back((binary, data));
        Ok(())
    }

    pub(crate) fn close(&mut self, id: u32) {
        if let Ok(channel) = self.find(id)
            && matches!(channel.state, ChannelState::Connecting | ChannelState::Open)
        {
            channel.state = ChannelState::Closing;
        }
    }

    pub(crate) fn opened(&mut self, rtc: &mut Rtc, inner: ChannelId, events: &mut Vec<Event>) {
        let stream = rtc.direct_api().sctp_stream_id_by_channel_id(inner);
        let known = self.list.iter_mut().find(|channel| channel.inner == inner);
        let id = match known {
            Some(channel) if channel.state == ChannelState::Connecting => {
                channel.state = ChannelState::Open;
                channel.id
            }
            // Closed before it opened: `flush` ends it.
            Some(_) => return,
            None => {
                let Some(config) = rtc
                    .channel(inner)
                    .and_then(|channel| channel.config().cloned())
                else {
                    return;
                };
                let (life_time, retransmits) = match config.reliability {
                    Reliability::Reliable => (None, None),
                    Reliability::MaxPacketLifetime { lifetime } => (Some(lifetime), None),
                    Reliability::MaxRetransmits { retransmits } => (None, Some(retransmits)),
                };
                let options = ChannelOptions {
                    label: config.label,
                    protocol: config.protocol,
                    unordered: !config.ordered,
                    max_packet_life_time: life_time,
                    max_retransmits: retransmits,
                    negotiated: None,
                };
                if self.list.len() >= MAX_CHANNELS {
                    rtc.direct_api().close_data_channel(inner);
                    return;
                }
                let id = self.add(inner, options.clone());
                self.list.last_mut().expect("just added").state = ChannelState::Open;
                events.push(Event::Channel {
                    channel: id,
                    options,
                });
                id
            }
        };
        events.push(Event::ChannelOpen {
            channel: id,
            stream: stream.unwrap_or(0),
        });
    }

    pub(crate) fn number(&self, inner: ChannelId) -> Option<u32> {
        self.list
            .iter()
            .find(|channel| channel.inner == inner)
            .map(|channel| channel.id)
    }

    pub(crate) fn closed(&mut self, inner: ChannelId, events: &mut Vec<Event>) {
        if let Some(id) = self.number(inner) {
            self.list.retain(|channel| channel.id != id);
            events.push(Event::ChannelClosed { channel: id });
        }
    }

    pub(crate) fn close_all(&mut self, events: &mut Vec<Event>) {
        for channel in self.list.drain(..) {
            events.push(Event::ChannelClosed {
                channel: channel.id,
            });
        }
    }

    /// Hands waiting messages to SCTP as far as it takes them. Returns whether it took any.
    pub(crate) fn flush(&mut self, rtc: &mut Rtc, events: &mut Vec<Event>) -> bool {
        let mut progress = false;
        for channel in &mut self.list {
            if !matches!(channel.state, ChannelState::Open | ChannelState::Closing)
                || channel.resetting
            {
                continue;
            }
            let Some(mut inner) = rtc.channel(channel.inner) else {
                continue;
            };
            while let Some((binary, data)) = channel.waiting.front() {
                if !matches!(inner.write(*binary, data), Ok(true)) {
                    break;
                }
                channel.waiting_bytes -= data.len();
                channel.waiting.pop_front();
                progress = true;
            }
            let buffered = channel.waiting_bytes + inner.buffered_amount();
            if buffered != channel.reported {
                channel.reported = buffered;
                events.push(Event::ChannelBuffered {
                    channel: channel.id,
                    bytes: buffered,
                });
            }
            // What was sent before `close` still arrives.
            if channel.state == ChannelState::Closing && buffered == 0 {
                channel.resetting = true;
                rtc.direct_api().close_data_channel(channel.inner);
                progress = true;
            }
        }
        progress
    }
}
