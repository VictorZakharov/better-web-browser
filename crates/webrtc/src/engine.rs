//! str0m, driven so that inconsistent input ends the connection and nothing else.

use crate::error::{Error, ErrorKind, Result};
use crate::jsep::Agreement;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use str0m::bwe::Bitrate;
use str0m::change::SdpOffer;
use str0m::config::{CryptoProvider, DtlsCert};
use str0m::format::Codec;
use str0m::media::{Frequency, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap};
use str0m::{IceCreds, Input, Rtc, RtcConfig};

/// What a path is taken to carry before anything was measured.
pub(crate) const INITIAL_BITS_PER_SECOND: u32 = 2_000_000;

pub(crate) fn create(now: Instant, crypto: Arc<CryptoProvider>, certificate: DtlsCert) -> Rtc {
    let mut extensions = ExtensionMap::empty();
    extensions.set(1, Extension::AudioLevel);
    extensions.set(2, Extension::AbsoluteSendTime);
    extensions.set(3, Extension::TransportSequenceNumber);
    extensions.set(4, Extension::RtpMid);
    let mut config = RtcConfig::new()
        .set_crypto_provider(crypto)
        .clear_codecs()
        .enable_opus(true, false)
        .enable_bwe(Some(Bitrate::bps(INITIAL_BITS_PER_SECOND.into())))
        .enable_pcmu(true, false)
        .enable_pcma(true, false)
        .set_extension_map(extensions)
        .set_sctp_max_message_size(crate::jsep::MAX_MESSAGE_SIZE as u32)
        // A message that does not fit here is never taken.
        .set_sctp_max_buffered_amount(4 * crate::jsep::MAX_MESSAGE_SIZE as usize);
    for (payload, resend, profile) in [(108, 109, 0x42_e028), (102, 103, 0x42_0028)] {
        config
            .codec_config()
            .add_h264(u8::into(payload), Some(u8::into(resend)), true, profile);
    }
    config.set_dtls_cert(certificate).build(now)
}

/// Makes the connection follow what both sides agreed on.
pub(crate) fn follow(rtc: &mut Rtc, agreement: &Agreement) -> Result<()> {
    let failed = |error: &dyn std::fmt::Display| {
        Error::new(
            ErrorKind::Operation,
            format!("apply the agreement: {error}"),
        )
    };
    let offer =
        SdpOffer::from_sdp_string(&agreement.remote.to_string()).map_err(|error| failed(&error))?;
    rtc.sdp_api()
        .accept_offer(offer)
        .map_err(|error| failed(&error))?;
    let mut direct = rtc.direct_api();
    let (ufrag, pass) = agreement.credentials.clone();
    direct.set_local_ice_credentials(IceCreds { ufrag, pass });
    direct.set_ice_controlling(agreement.controlling);
    Ok(())
}

pub(crate) fn receive(
    rtc: &mut Rtc,
    now: Instant,
    from: SocketAddr,
    to: SocketAddr,
    data: &[u8],
) -> std::result::Result<(), str0m::RtcError> {
    let Ok(datagram) = Receive::new(Protocol::Udp, from, to, data) else {
        return Ok(());
    };
    let input = Input::Receive(now, datagram);
    if rtc.accepts(&input) {
        rtc.handle_input(input)
    } else {
        Ok(())
    }
}

/// Sends one encoded frame, unless the section has no such codec.
pub(crate) fn send(
    rtc: &mut Rtc,
    now: Instant,
    mid: &str,
    codec: &str,
    ticks: u64,
    data: &[u8],
) -> std::result::Result<(), str0m::RtcError> {
    let wanted = match codec {
        "opus" => Codec::Opus,
        "PCMU" => Codec::PCMU,
        "PCMA" => Codec::PCMA,
        _ => Codec::H264,
    };
    let Some(writer) = rtc.writer(Mid::from(mid)) else {
        return Ok(());
    };
    let Some(params) = writer
        .payload_params()
        .find(|params| params.spec().codec == wanted)
    else {
        return Ok(());
    };
    let payload = params.pt();
    let frequency = match wanted {
        Codec::Opus => Frequency::FORTY_EIGHT_KHZ,
        Codec::PCMU | Codec::PCMA => Frequency::EIGHT_KHZ,
        _ => Frequency::NINETY_KHZ,
    };
    writer.write(
        payload,
        now,
        str0m::media::MediaTime::new(ticks, frequency),
        data,
    )
}
