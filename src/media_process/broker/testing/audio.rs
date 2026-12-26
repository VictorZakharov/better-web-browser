//! Test-only complete-source audio path through the contained worker, with no video pipe.

use super::*;

impl MediaSession {
    #[doc(hidden)]
    pub fn queue_owned_graph_pcm_fixture(
        &mut self,
        document_id: u64,
        context_id: u64,
        format: crate::media_protocol::GraphPcmFormat,
        pcm: Vec<u8>,
    ) -> Result<bool, String> {
        self.require_test_mode()?;
        let request_id = self.allocate_request()?;
        self.send(
            BrowserMediaMessage::QueueGraphPcm {
                request_id,
                document_id,
                context_id,
                format,
                pcm,
            },
            "queue graph PCM fixture",
        )?;
        match self.receive("queue graph PCM fixture", self.command_timeout)? {
            WorkerMediaMessage::GraphPcmStatus {
                request_id: actual,
                status,
                ..
            } if actual == request_id => {
                Ok(status == crate::media_protocol::GraphPcmStatus::Accepted)
            }
            _ => self.protocol_failure("media worker returned wrong graph PCM status"),
        }
    }

    #[doc(hidden)]
    pub fn close_owned_graph_pcm_fixture(
        &mut self,
        document_id: u64,
        context_id: u64,
    ) -> Result<bool, String> {
        self.require_test_mode()?;
        let request_id = self.allocate_request()?;
        self.send(
            BrowserMediaMessage::CloseGraphPcm {
                request_id,
                document_id,
                context_id,
            },
            "close graph PCM fixture",
        )?;
        match self.receive("close graph PCM fixture", self.command_timeout)? {
            WorkerMediaMessage::GraphPcmStatus {
                request_id: actual,
                status,
                ..
            } if actual == request_id => {
                Ok(status == crate::media_protocol::GraphPcmStatus::Accepted)
            }
            _ => self.protocol_failure("media worker returned wrong graph PCM close status"),
        }
    }

    #[doc(hidden)]
    pub fn decode_owned_audio_fixture(
        &mut self,
        bytes: &[u8],
    ) -> Result<(u64, MediaDecodeReport), String> {
        self.require_test_mode()?;
        if bytes.is_empty() || bytes.len() as u64 > self.limits.max_encoded_queue_bytes {
            return Err("owned audio fixture exceeds worker limits".into());
        }
        let request_id = self.allocate_request()?;
        let (source_id, frame_id, source) = self.allocate_audio_fixture()?;
        self.send(
            BrowserMediaMessage::DecodeSource {
                request_id,
                source_id,
                frame_id,
                encoded_length: bytes.len() as u64,
            },
            "request audio-only decode",
        )?;
        let response = self.exchange_audio_fixture(source, bytes)?;
        match response? {
            WorkerMediaMessage::Decoded {
                request_id: actual,
                report,
                frame: None,
            } if actual == request_id => {
                report
                    .validate(self.limits)
                    .map_err(|error| format!("invalid audio-only report: {error}"))?;
                Ok((source_id, report))
            }
            WorkerMediaMessage::DecodeFailed {
                request_id: actual,
                error,
            } if actual == request_id => {
                Err(format!("media worker rejected audio-only decode: {error}"))
            }
            _ => {
                self.protocol_failure("media worker returned the wrong audio-only decode response")
            }
        }
    }

    fn allocate_audio_fixture(&mut self) -> Result<(u64, u64, MediaSourceId), String> {
        let source_id = self.next_source;
        self.next_source = source_id
            .checked_add(1)
            .ok_or("media source identity exhausted")?;
        let frame_id = self.allocate_fixture_frame()?;
        let source = MediaSourceId::new(source_id).map_err(|error| error.to_string())?;
        Ok((source_id, frame_id, source))
    }

    /// Writes the encoded bytes while waiting for the answer.
    fn exchange_audio_fixture(
        &mut self,
        source: MediaSourceId,
        bytes: &[u8],
    ) -> Result<Result<WorkerMediaMessage, String>, String> {
        let output = self.clone_data_output()?;
        let session = MediaSessionId::new(self.session_id).map_err(|error| error.to_string())?;
        let nonce = self.nonce;
        let (response, sent) = std::thread::scope(|scope| {
            let sender = scope.spawn(move || {
                MediaDataWriter::new(output, session, nonce).send_source(source, bytes)
            });
            let response = self.receive("decode audio-only source", self.command_timeout);
            let sent = sender
                .join()
                .map_err(|_| "media data writer panicked".to_string())?
                .map_err(|error| format!("deliver owned audio bytes: {error}"));
            Ok::<_, String>((response, sent))
        })?;
        sent?;
        Ok(response)
    }

    #[doc(hidden)]
    pub fn seek_owned_fixture_playback(
        &mut self,
        source_id: u64,
        position_100ns: u64,
    ) -> Result<MediaPlaybackState, String> {
        self.require_test_mode()?;
        self.send(
            BrowserMediaMessage::SeekPlayback {
                source_id,
                position_100ns,
            },
            "seek owned audio fixture",
        )?;
        self.receive_owned_fixture_state(source_id, "seek owned audio fixture")
    }
}
