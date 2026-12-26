use super::*;
use crate::media_protocol::{LiveVideoPicture, LiveVideoWork, MAX_LIVE_VIDEO_PICTURE_BYTES};

pub(crate) enum LiveVideoAnswer {
    Nothing,
    /// Tightly packed NV12.
    Picture {
        width: u32,
        height: u32,
        nv12: Vec<u8>,
    },
    Encoded(Vec<u8>),
}

impl MediaClient {
    /// The outer error means that the worker is of no more use, the inner one concerns only this
    /// picture.
    pub(crate) fn live_video(
        &mut self,
        stream_id: u64,
        timestamp_100ns: u64,
        work: LiveVideoWork,
        bytes: &[u8],
    ) -> Result<Result<LiveVideoAnswer, String>, String> {
        let request_id = self.allocate_request()?;
        let picture = LiveVideoPicture {
            request_id,
            stream_id,
            timestamp_100ns,
            length: bytes.len() as u64,
            work,
        };
        let picture = match picture.validate() {
            Ok(picture) => picture,
            Err(error) => return Ok(Err(error.to_string())),
        };
        self.send_live_picture(picture, bytes)?;
        self.receive_live_answer(stream_id, request_id)
    }

    fn send_live_picture(&mut self, picture: LiveVideoPicture, bytes: &[u8]) -> Result<(), String> {
        self.send(BrowserMediaMessage::LiveVideo(picture))?;
        let source = MediaSourceId::new(picture.request_id).map_err(|error| error.to_string())?;
        let output = self
            .data_output
            .try_clone()
            .map_err(|error| format!("clone media data pipe: {error}"))?;
        MediaDataWriter::new(output, self.session, self.nonce)
            .send_source(source, bytes)
            .map_err(|error| format!("deliver live picture: {error}"))
    }

    fn receive_live_answer(
        &mut self,
        stream_id: u64,
        request_id: u64,
    ) -> Result<Result<LiveVideoAnswer, String>, String> {
        let mut encoded = Vec::new();
        loop {
            match self.receive("live video")? {
                WorkerMediaMessage::FrameReady { frame }
                    if frame.source_id == stream_id && frame.frame_id == request_id =>
                {
                    return self.receive_live_picture(frame).map(Ok);
                }
                WorkerMediaMessage::LiveVideoChunk(chunk) if chunk.request_id == request_id => {
                    encoded.extend(chunk.bytes);
                    if encoded.len() as u64 > MAX_LIVE_VIDEO_PICTURE_BYTES {
                        return Err("the encoded live picture is too large".into());
                    }
                    if chunk.last {
                        return Ok(Ok(if encoded.is_empty() {
                            LiveVideoAnswer::Nothing
                        } else {
                            LiveVideoAnswer::Encoded(encoded)
                        }));
                    }
                }
                WorkerMediaMessage::DecodeFailed {
                    request_id: actual,
                    error,
                } if actual == request_id => return Ok(Err(error)),
                _ => return Err("media worker returned the wrong live video answer".into()),
            }
        }
    }

    fn receive_live_picture(
        &self,
        frame: MediaVideoFrameMetadata,
    ) -> Result<LiveVideoAnswer, String> {
        let packet = self
            .frame_incoming
            .recv_timeout(self.timeout)
            .map_err(|error| format!("live picture timed out or disconnected: {error}"))??;
        if packet.metadata != frame || frame.stride != frame.width {
            return Err("live picture disagrees with its description".into());
        }
        Ok(LiveVideoAnswer::Picture {
            width: frame.width,
            height: frame.height,
            nv12: packet.nv12,
        })
    }

    pub(crate) fn close_live_video(&mut self, stream_id: u64) -> Result<(), String> {
        self.send(BrowserMediaMessage::CloseLiveVideo { stream_id })
    }
}
