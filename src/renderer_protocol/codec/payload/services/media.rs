//! Sensing and media: speech, location, device lists, sensors and capture.

use super::super::{geolocation, media_capture, media_devices, sensor, speech};
use super::frame;
use crate::renderer_protocol::{BrowserMessage, ProtocolError, RendererMessage};

pub(in super::super) fn encode_browser(
    message: &BrowserMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        BrowserMessage::SpeechUpdate(update) => frame(0x0191, speech::encode_update(update)),
        BrowserMessage::GeolocationUpdate(update) => {
            frame(0x01b1, geolocation::encode_update(update))
        }
        BrowserMessage::MediaDeviceUpdate(update) => {
            frame(0x01c1, media_devices::encode_update(update))
        }
        BrowserMessage::SensorUpdate(update) => frame(0x01d1, sensor::encode_update(update)),
        BrowserMessage::MediaCaptureUpdate(update) => {
            frame(0x0231, media_capture::encode_update(update))
        }
        BrowserMessage::MediaCaptureFrame(sample) => {
            frame(0x0233, media_capture::encode_frame(sample))
        }
        _ => Err(ProtocolError::InvalidPayload("browser service message")),
    }
}

pub(in super::super) fn decode_browser(
    kind: u16,
    payload: &[u8],
) -> Result<BrowserMessage, ProtocolError> {
    match kind {
        0x0191 => speech::decode_update(payload).map(BrowserMessage::SpeechUpdate),
        0x01b1 => geolocation::decode_update(payload).map(BrowserMessage::GeolocationUpdate),
        0x01c1 => media_devices::decode_update(payload).map(BrowserMessage::MediaDeviceUpdate),
        0x01d1 => sensor::decode_update(payload).map(BrowserMessage::SensorUpdate),
        0x0231 => media_capture::decode_update(payload).map(BrowserMessage::MediaCaptureUpdate),
        0x0233 => media_capture::decode_frame(payload).map(BrowserMessage::MediaCaptureFrame),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}

pub(in super::super) fn encode_renderer(
    message: &RendererMessage,
) -> Result<(u16, Vec<u8>), ProtocolError> {
    match message {
        RendererMessage::SpeechRequest(request) => frame(0x0190, speech::encode_request(request)),
        RendererMessage::GeolocationRequest(request) => {
            frame(0x01b0, geolocation::encode_request(request))
        }
        RendererMessage::MediaDeviceRequest(request) => {
            frame(0x01c0, media_devices::encode_request(request))
        }
        RendererMessage::SensorRequest(request) => frame(0x01d0, sensor::encode_request(request)),
        RendererMessage::MediaCaptureRequest(request) => {
            frame(0x0230, media_capture::encode_request(request))
        }
        _ => Err(ProtocolError::InvalidPayload("renderer service message")),
    }
}

pub(in super::super) fn decode_renderer(
    kind: u16,
    payload: &[u8],
) -> Result<RendererMessage, ProtocolError> {
    match kind {
        0x0190 => speech::decode_request(payload).map(RendererMessage::SpeechRequest),
        0x01b0 => geolocation::decode_request(payload).map(RendererMessage::GeolocationRequest),
        0x01c0 => media_devices::decode_request(payload).map(RendererMessage::MediaDeviceRequest),
        0x01d0 => sensor::decode_request(payload).map(RendererMessage::SensorRequest),
        0x0230 => media_capture::decode_request(payload).map(RendererMessage::MediaCaptureRequest),
        _ => Err(ProtocolError::UnexpectedMessage(kind)),
    }
}
