use super::super::{DecodedMediaFrame, MediaSession, OwnedMediaPlayback};
use crate::media_frame_protocol::{
    MediaFramePacket, MediaFrameReader as DecodedFrameReader, nv12_to_bgra,
};

use crate::media_protocol::{BrowserMediaMessage, MediaSessionId, WorkerMediaMessage};

type FrameExchange = (
    Result<WorkerMediaMessage, String>,
    Result<MediaFramePacket, String>,
);

impl MediaSession {
    /// Verifies repeated empty-buffer replies use the production frame sequence.
    #[doc(hidden)]
    pub fn verify_owned_fixture_exhaustion(&mut self, source_id: u64) -> Result<(), String> {
        self.require_test_mode()?;
        for _ in 0..2 {
            let frame_id = self.allocate_fixture_frame()?;
            self.send(
                BrowserMediaMessage::RequestFrame {
                    source_id,
                    frame_id,
                },
                "poll exhausted fixture",
            )?;
            match self.receive("exhausted fixture", self.command_timeout)? {
                WorkerMediaMessage::EndOfStream { source_id: actual } if actual == source_id => {}
                _ => return Err("exhausted fixture did not return end-of-stream".into()),
            }
        }
        Ok(())
    }

    /// Pulls a bounded sequence through the production acknowledgement path. Remote bytes remain
    /// unavailable here: this adapter accepts only browser-owned fixtures in explicit test mode.
    #[doc(hidden)]
    pub fn decode_owned_fixture_frames(
        &mut self,
        bytes: &[u8],
        maximum_frames: usize,
    ) -> Result<OwnedMediaPlayback, String> {
        self.require_test_mode()?;
        if maximum_frames == 0 {
            return Err("owned media playback requires at least one frame".into());
        }
        let first = self.decode_owned_fixture_frame(bytes)?;
        let report = first.report;
        let source_id = first.frame.metadata.source_id;
        let target = maximum_frames.min(report.video_samples as usize);
        let mut frames = Vec::with_capacity(target);
        frames.push(first.frame);

        while frames.len() < target {
            frames.push(self.next_fixture_frame(source_id)?);
        }
        Ok(OwnedMediaPlayback { report, frames })
    }

    fn next_fixture_frame(&mut self, source_id: u64) -> Result<DecodedMediaFrame, String> {
        let frame_id = self.allocate_fixture_frame()?;
        self.send(
            BrowserMediaMessage::RequestFrame {
                source_id,
                frame_id,
            },
            "request decoded media frame",
        )?;
        let (response, received_frame) = self.exchange_fixture_frame(source_id, frame_id)?;
        let packet = self.accept_packet(received_frame)?;
        let metadata = match response? {
            WorkerMediaMessage::FrameReady { frame }
                if frame.source_id == source_id && frame.frame_id == frame_id =>
            {
                frame
            }
            _ => {
                return self.protocol_failure("media worker returned the wrong frame response");
            }
        };
        if packet.metadata != metadata {
            return self.protocol_failure("media frame metadata disagreed with control response");
        }
        let converted = nv12_to_bgra(metadata, &packet.nv12)
            .map_err(|error| format!("convert decoded NV12 frame: {error}"))?;
        self.acknowledge_fixture_frame(source_id, frame_id)?;
        Ok(DecodedMediaFrame {
            metadata,
            nv12: packet.nv12,
            bgra: converted.bgra,
        })
    }

    /// Reads the frame while waiting for the answer.
    fn exchange_fixture_frame(
        &mut self,
        source_id: u64,
        frame_id: u64,
    ) -> Result<FrameExchange, String> {
        let frame_input = self.clone_frame_input()?;
        let session = MediaSessionId::new(self.session_id).map_err(|error| error.to_string())?;
        Ok(std::thread::scope(|scope| {
            let nonce = self.nonce;
            let receiver = scope.spawn(move || {
                DecodedFrameReader::new(frame_input, session, nonce).read_frame(source_id, frame_id)
            });
            let response = self.receive("decode next frame", self.command_timeout);
            let frame = receiver
                .join()
                .map_err(|_| "media frame reader panicked".to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            (response, frame)
        }))
    }
}
