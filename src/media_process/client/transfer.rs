//! Encoded bytes to the worker, and the checks on its decode answer.

use super::*;

pub(super) fn encoded_length(
    video_bytes: &[u8],
    audio_bytes: &[u8],
    what: &str,
) -> Result<usize, String> {
    video_bytes
        .len()
        .checked_add(audio_bytes.len())
        .ok_or_else(|| format!("{what} length overflowed"))
}

pub(super) struct DecodeRequest {
    pub(super) request_id: u64,
    pub(super) source_id: u64,
    pub(super) frame_id: u64,
    pub(super) operation: &'static str,
    pub(super) report: &'static str,
}

impl DecodeRequest {
    /// Checks the answer. The frame is missing when the source has no video.
    pub(super) fn accept(
        &self,
        answer: WorkerMediaMessage,
        limits: MediaLimits,
    ) -> Result<(MediaDecodeReport, Option<MediaVideoFrameMetadata>), String> {
        let (report, frame) = self.match_answer(answer)?;
        self.check_report(report, limits)?;
        Ok((report, frame))
    }

    pub(super) fn accept_video(
        &self,
        answer: WorkerMediaMessage,
        limits: MediaLimits,
    ) -> Result<(MediaDecodeReport, MediaVideoFrameMetadata), String> {
        let (report, frame) = self.match_answer(answer)?;
        let frame = frame.ok_or_else(|| self.wrong_answer())?;
        self.check_report(report, limits)?;
        Ok((report, frame))
    }

    fn match_answer(
        &self,
        answer: WorkerMediaMessage,
    ) -> Result<(MediaDecodeReport, Option<MediaVideoFrameMetadata>), String> {
        match answer {
            WorkerMediaMessage::Decoded {
                request_id,
                report,
                frame,
            } if request_id == self.request_id
                && frame.as_ref().is_none_or(|frame| {
                    frame.source_id == self.source_id && frame.frame_id == self.frame_id
                }) =>
            {
                Ok((report, frame))
            }
            WorkerMediaMessage::DecodeFailed { request_id, error }
                if request_id == self.request_id =>
            {
                Err(format!("media worker rejected {}: {error}", self.operation))
            }
            _ => Err(self.wrong_answer()),
        }
    }

    fn check_report(&self, report: MediaDecodeReport, limits: MediaLimits) -> Result<(), String> {
        report
            .validate(limits)
            .map_err(|error| format!("invalid {}: {error}", self.report))
    }

    fn wrong_answer(&self) -> String {
        format!(
            "media worker returned the wrong {} response",
            self.operation
        )
    }
}

impl MediaClient {
    /// Writes sources from another thread while waiting for the answer, so a full data pipe
    /// cannot block the control pipe. Empty sources are not sent.
    pub(super) fn deliver(
        &self,
        sources: &[(u64, &[u8])],
        operation: &str,
        payload: &str,
        progress: &mut impl FnMut() -> Result<(), String>,
    ) -> Result<WorkerMediaMessage, String> {
        let sources = sources
            .iter()
            .map(|(id, bytes)| {
                MediaSourceId::new(*id)
                    .map(|source| (source, *bytes))
                    .map_err(|error| error.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let output = self
            .data_output
            .try_clone()
            .map_err(|error| format!("clone media data pipe: {error}"))?;
        let session = self.session;
        let nonce = self.nonce;
        let (answer, sent) = std::thread::scope(|scope| {
            let sender = scope.spawn(move || {
                let mut writer = MediaDataWriter::new(output, session, nonce);
                for (source, bytes) in sources {
                    if !bytes.is_empty() {
                        writer.send_source(source, bytes)?;
                    }
                }
                Ok::<_, crate::media_data_protocol::MediaDataError>(())
            });
            let answer = self.receive_with_progress(operation, progress)?;
            let sent = sender
                .join()
                .map_err(|_| "media data writer panicked".to_string())?
                .map_err(|error| format!("deliver {payload}: {error}"));
            Ok::<_, String>((answer, sent))
        })?;
        sent?;
        Ok(answer)
    }
}
