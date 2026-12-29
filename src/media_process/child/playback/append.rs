use super::*;

impl Playback {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::media_process::child) fn append_tracks<R: std::io::Read>(
        &mut self,
        source_id: u64,
        video_source_id: u64,
        audio_source_id: u64,
        video_length: u64,
        audio_length: u64,
        data_reader: &mut MediaDataReader<R>,
        limits: MediaLimits,
    ) -> Result<(u64, u64, crate::media_protocol::MediaBufferedExtent), String> {
        self.admit_append_target(source_id)?;
        self.admit_append_sources(video_source_id, audio_source_id)?;
        let total_bytes = self.append_total(video_length, audio_length, limits)?;
        let video_source =
            MediaSourceId::new(video_source_id).map_err(|error| error.to_string())?;
        let audio_source =
            MediaSourceId::new(audio_source_id).map_err(|error| error.to_string())?;
        let video_bytes = read_appended(data_reader, video_source, video_length, "video")?;
        let audio_bytes = read_appended(data_reader, audio_source, audio_length, "audio")?;
        // Successfully read transfer identities are consumed even if their media payload is
        // rejected. Match decode_source/decode_tracks and the client's monotonic allocation;
        // otherwise a recoverable append error makes every later replacement look stale.
        self.last_source_id = audio_source_id;
        let decoded = backend::decode_append(&video_bytes, &audio_bytes, limits)?;
        let Some((_, active_video)) = self.active.as_mut() else {
            return Err("active video retired during adaptive append".into());
        };
        let mut replaced = 0;
        if let Some(video) = decoded.video {
            replaced += active_video.append(video)?;
        }
        let Some((_, active_audio)) = self.audio.as_ref() else {
            return Err("active audio retired during adaptive append".into());
        };
        if let Some(audio) = decoded.audio {
            replaced += active_audio.append(audio_bytes, audio)?;
        }
        self.encoded_bytes = total_bytes.saturating_sub(replaced);
        Ok((
            self.encoded_bytes,
            decoded.buffered.end_100ns(),
            decoded.buffered,
        ))
    }

    /// Frees played segments that the page has removed from its buffers.
    pub(in crate::media_process::child) fn release_before(&mut self, position_100ns: u64) {
        let video = self
            .active
            .as_mut()
            .map_or(0, |(_, video)| video.release_before(position_100ns));
        let audio = self
            .audio
            .as_ref()
            .map_or(0, |(_, audio)| audio.release_before(position_100ns));
        self.encoded_bytes = self.encoded_bytes.saturating_sub(video + audio);
    }

    fn admit_append_target(&self, source_id: u64) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("media worker received an append before acknowledging its frame".into());
        }
        let Some((active_source_id, _)) = self.active.as_ref() else {
            return Err("media worker received an append with no active source".into());
        };
        if source_id != *active_source_id {
            return Err(format!(
                "stale media append for source {source_id}; expected {active_source_id}"
            ));
        }
        Ok(())
    }

    fn admit_append_sources(
        &self,
        video_source_id: u64,
        audio_source_id: u64,
    ) -> Result<(), String> {
        let expected_video_id = next_source_id(self.last_source_id)?;
        let expected_audio_id = next_source_id(expected_video_id)?;
        if video_source_id != expected_video_id || audio_source_id != expected_audio_id {
            return Err(format!(
                "stale adaptive append generation {video_source_id}/{audio_source_id}; expected {expected_video_id}/{expected_audio_id}"
            ));
        }
        Ok(())
    }

    fn append_total(
        &self,
        video_length: u64,
        audio_length: u64,
        limits: MediaLimits,
    ) -> Result<u64, String> {
        let batch_bytes = video_length
            .checked_add(audio_length)
            .ok_or_else(|| "adaptive append length overflowed".to_string())?;
        if batch_bytes > limits.max_encoded_queue_bytes {
            return Err("adaptive append exceeds resident worker limits".into());
        }
        self.encoded_bytes
            .checked_add(batch_bytes)
            .filter(|bytes| *bytes <= limits.max_encoded_bytes)
            .ok_or_else(|| "adaptive media exceeds total worker limits".to_string())
    }
}

fn read_appended<R: std::io::Read>(
    data_reader: &mut MediaDataReader<R>,
    source: MediaSourceId,
    length: u64,
    kind: &str,
) -> Result<Vec<u8>, String> {
    if length == 0 {
        return Ok(Vec::new());
    }
    read_encoded(data_reader, source, length, &format!("appended {kind}"))
}

#[cfg(test)]
mod tests;
