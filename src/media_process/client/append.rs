use super::*;

impl MediaClient {
    pub(crate) fn append_tracks(
        &mut self,
        source_id: u64,
        video_bytes: &[u8],
        audio_bytes: &[u8],
        retain_from_100ns: u64,
        mut progress: impl FnMut() -> Result<(), String>,
    ) -> Result<(u64, u64, crate::media_protocol::MediaBufferedExtent), String> {
        let encoded_length = encoded_length(video_bytes, audio_bytes, "adaptive append")?;
        if source_id == 0
            || encoded_length == 0
            || encoded_length as u64 > self.limits.max_encoded_queue_bytes
        {
            return Err("adaptive append exceeds the contained worker queue limit".into());
        }
        let request_id = self.allocate_request()?;
        let (video_source_id, audio_source_id) = self.allocate_track_sources()?;
        self.send(BrowserMediaMessage::AppendTracks {
            request_id,
            source_id,
            video_source_id,
            audio_source_id,
            video_length: video_bytes.len() as u64,
            audio_length: audio_bytes.len() as u64,
            retain_from_100ns,
        })?;
        let answer = self.deliver(
            &[
                (video_source_id, video_bytes),
                (audio_source_id, audio_bytes),
            ],
            "append adaptive tracks",
            "adaptive media append",
            &mut progress,
        )?;
        match answer {
            WorkerMediaMessage::Appended {
                buffered,
                request_id: actual,
                source_id: actual_source,
                encoded_bytes,
                duration_100ns,
            } if actual == request_id && actual_source == source_id => {
                Ok((encoded_bytes, duration_100ns, buffered))
            }
            WorkerMediaMessage::DecodeFailed {
                request_id: actual,
                error,
            } if actual == request_id => {
                Err(format!("media worker rejected adaptive append: {error}"))
            }
            _ => Err("media worker returned the wrong adaptive append response".into()),
        }
    }
}
