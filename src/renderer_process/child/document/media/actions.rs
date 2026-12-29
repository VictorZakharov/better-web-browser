//! Media commands and their contained-worker acknowledgements.
use super::*;
use crate::media_type::media_source_track_kind;

impl DocumentRuntime {
    /// Returns the status to settle the command with, or `None` when it settles later or
    /// needs no answer.
    pub(super) fn apply_media_action(
        &mut self,
        action: &ScriptMediaAction,
        connection: &mut ChildConnection,
    ) -> Result<Option<&'static str>, String> {
        let node = action.node;
        match &action.command {
            ScriptMediaCommand::Caption { cues } => {
                self.set_media_captions(node, cues);
                Ok(None)
            }
            ScriptMediaCommand::Reset => Ok(Some(self.reset_media(node, connection))),
            ScriptMediaCommand::Reload => {
                self.page.reload_media_source(node);
                Ok(None)
            }
            ScriptMediaCommand::SelectVideo { selected } => {
                Ok(self.select_media_video(node, *selected))
            }
            ScriptMediaCommand::Commit { mime_type, bytes } => {
                Ok(Some(self.commit_media(node, mime_type, bytes, connection)))
            }
            ScriptMediaCommand::CommitAdaptive { .. } => {
                Ok(self.commit_adaptive_media(action, connection))
            }
            ScriptMediaCommand::AppendAdaptive { .. } => {
                Ok(self.append_adaptive_media(action, connection))
            }
            ScriptMediaCommand::SetPlayback {
                playing,
                volume_millis,
            } => self.set_media_playing(node, *playing, *volume_millis, connection),
            ScriptMediaCommand::Configure { volume_millis } => {
                self.configure_media(node, *volume_millis, connection)
            }
            ScriptMediaCommand::Seek { position_100ns } => {
                self.seek_media(node, *position_100ns, connection)
            }
        }
    }

    fn set_media_captions(
        &mut self,
        node: NodeId,
        cues: &[crate::engine::script::ScriptCaptionCue],
    ) {
        if self
            .media_captions
            .get(&node)
            .map_or(&[][..], Vec::as_slice)
            == cues
        {
            return;
        }
        if cues.is_empty() {
            self.media_captions.remove(&node);
        } else {
            self.media_captions.insert(node, cues.to_vec());
        }
        self.rendering.dirty = true;
    }

    fn reset_media(&mut self, node: NodeId, connection: &mut ChildConnection) -> &'static str {
        if self.page.select_media_video_track(node, true) {
            self.rendering.dirty = true;
        }
        if self.media_captions.remove(&node).is_some() {
            self.rendering.dirty = true;
        }
        if self.media.as_ref().is_some_and(|media| media.node == node) {
            // load() resets this element, not another element's active decoder.
            connection.retire_video();
            self.media.take();
        }
        if self.media.is_none() {
            self.media_failure = None;
        }
        "reset"
    }

    fn select_media_video(&mut self, node: NodeId, selected: bool) -> Option<&'static str> {
        if self.page.select_media_video_track(node, selected) {
            self.rendering.dirty = true;
        }
        // A MediaStream srcObject has no file-decoder session. Its track-set
        // changes still have to hide an already presented capture frame.
        self.media_source(node).map(|_| "configured")
    }

    fn media_source(&self, node: NodeId) -> Option<u64> {
        self.media
            .as_ref()
            .filter(|playback| playback.node == node)
            .map(|playback| playback.source_id)
    }

    fn reject_media(&mut self, failure: String, diagnostic: String) -> &'static str {
        self.record_media_failure(failure);
        self.pending_async_outcome.diagnostics.push(diagnostic);
        "media-error"
    }

    fn commit_media(
        &mut self,
        node: NodeId,
        mime_type: &str,
        bytes: &[u8],
        connection: &mut ChildConnection,
    ) -> &'static str {
        if media_source_track_kind(mime_type) != "muxed" {
            let failure = format!("unsupported MediaSource type: {mime_type}");
            return self.reject_media(failure.clone(), failure);
        }
        match connection.decode_media(bytes).and_then(|decode| {
            // MSE bytes are supplied by the owning script, not an opaque fetch.
            self.install_media_decode(node, decode, mime_type.to_owned(), true)
        }) {
            Ok(()) => "committed",
            Err(error) => {
                let diagnostic = format!("MediaSource decode rejected: {error}");
                self.reject_media(error, diagnostic)
            }
        }
    }

    fn commit_adaptive_media(
        &mut self,
        action: &ScriptMediaAction,
        connection: &mut ChildConnection,
    ) -> Option<&'static str> {
        let ScriptMediaCommand::CommitAdaptive {
            video_mime_type,
            video_bytes,
            audio_mime_type,
            audio_bytes,
        } = &action.command
        else {
            unreachable!("only adaptive commits start a track decode");
        };
        if media_source_track_kind(video_mime_type) != "video"
            || media_source_track_kind(audio_mime_type) != "audio"
        {
            let failure = format!(
                "unsupported adaptive MediaSource types: {video_mime_type} / {audio_mime_type}"
            );
            return Some(self.reject_media(failure.clone(), failure));
        }
        match connection.start_decode_media_tracks(video_bytes, audio_bytes) {
            Ok(()) => {
                self.pending_media_action = Some(PendingMediaAction::Decode {
                    node: action.node,
                    request_id: action.request_id,
                    mime_type: format!("{video_mime_type} + {audio_mime_type}"),
                    started: std::time::Instant::now(),
                });
                None
            }
            Err(error) => {
                let diagnostic = format!("adaptive MediaSource decode rejected: {error}");
                Some(self.reject_media(error, diagnostic))
            }
        }
    }

    fn append_adaptive_media(
        &mut self,
        action: &ScriptMediaAction,
        connection: &mut ChildConnection,
    ) -> Option<&'static str> {
        let ScriptMediaCommand::AppendAdaptive {
            video_bytes,
            audio_bytes,
            retain_from_100ns,
        } = &action.command
        else {
            unreachable!("only adaptive appends extend a track decode");
        };
        let Some(source_id) = self.media_source(action.node) else {
            return Some("denied");
        };
        match connection.start_append_media_tracks(
            source_id,
            video_bytes,
            audio_bytes,
            *retain_from_100ns,
        ) {
            Ok(()) => {
                self.pending_media_action = Some(PendingMediaAction::Append {
                    node: action.node,
                    request_id: action.request_id,
                    started: std::time::Instant::now(),
                });
                None
            }
            Err(error) => {
                let diagnostic = format!("adaptive MediaSource append rejected: {error}");
                Some(self.reject_media(error, diagnostic))
            }
        }
    }

    /// Returns the source to control, or the status that refuses the command.
    fn controllable_source(&self, node: NodeId) -> Result<u64, &'static str> {
        let source_id = self.media_source(node).ok_or("denied")?;
        if self.media_failure.is_some() {
            return Err("media-error");
        }
        Ok(source_id)
    }

    fn set_media_playing(
        &mut self,
        node: NodeId,
        playing: bool,
        volume_millis: u16,
        connection: &mut ChildConnection,
    ) -> Result<Option<&'static str>, String> {
        if playing && !self.media_activation.allows(volume_millis) {
            return Ok(Some("not-allowed"));
        }
        let source_id = match self.controllable_source(node) {
            Ok(source_id) => source_id,
            Err(status) => return Ok(Some(status)),
        };
        let state = connection.set_media_playback(source_id, playing, volume_millis)?;
        self.apply_playback_state(state);
        Ok(Some(if playing && state.playing {
            "playing"
        } else if !playing {
            "paused"
        } else {
            "denied"
        }))
    }

    fn configure_media(
        &mut self,
        node: NodeId,
        volume_millis: u16,
        connection: &mut ChildConnection,
    ) -> Result<Option<&'static str>, String> {
        let source_id = match self.controllable_source(node) {
            Ok(source_id) => source_id,
            Err(status) => return Ok(Some(status)),
        };
        let playing = self.media.as_ref().is_some_and(|media| media.playing);
        if playing && !self.media_activation.allows(volume_millis) {
            let state = connection.set_media_playback(source_id, false, 0)?;
            self.apply_playback_state(state);
            return Ok(Some("paused"));
        }
        let state = connection.set_media_playback(source_id, playing, volume_millis)?;
        self.apply_playback_state(state);
        Ok(Some("configured"))
    }

    fn seek_media(
        &mut self,
        node: NodeId,
        position_100ns: u64,
        connection: &mut ChildConnection,
    ) -> Result<Option<&'static str>, String> {
        let source_id = match self.controllable_source(node) {
            Ok(source_id) => source_id,
            Err(status) => return Ok(Some(status)),
        };
        let has_video = self.media.as_ref().is_some_and(|media| media.width != 0);
        let decoded = connection
            .seek_media_playback(source_id, position_100ns)
            .and_then(|state| {
                if has_video {
                    connection
                        .next_media_frame(source_id)
                        .map(|frame| (state, frame))
                } else {
                    Ok((state, None))
                }
            });
        let (state, frame) = match decoded {
            Ok(decoded) => decoded,
            Err(error) => {
                let mut outcome = crate::engine::ScriptOutcome::default();
                self.fail_media_playback(error, connection, &mut outcome)?;
                super::super::merge_outcome(
                    &mut self.pending_async_outcome,
                    outcome,
                    self.page.dom.document.id(),
                );
                return Ok(Some("media-error"));
            }
        };
        self.apply_playback_state(state);
        if let Some(frame) = frame {
            self.show_sought_frame(node, frame)?;
        } else if let Some(playback) = self.media.as_mut()
            && playback.width != 0
        {
            playback.video_ended = true;
        }
        Ok(Some("seeked"))
    }

    fn show_sought_frame(
        &mut self,
        node: NodeId,
        frame: crate::media_process::DecodedMediaFrame,
    ) -> Result<(), String> {
        let metadata = frame.metadata;
        let image = DecodedImage {
            width: metadata.width,
            height: metadata.height,
            bgra: frame.bgra,
        };
        let key = self.page.install_media_frame(node, image.clone())?;
        if let Some(runtime) = self.script_runtime.as_mut() {
            let origin_clean = self.media.as_ref().is_some_and(|media| media.origin_clean);
            runtime.set_media_image(node, image, origin_clean);
        }
        self.sent_images.remove(&key);
        if let Some(playback) = self.media.as_mut() {
            playback.frame_end_100ns = frame_end(metadata);
            playback.video_ended = false;
            playback.width = metadata.width;
            playback.height = metadata.height;
            playback.frames_submitted = playback.frames_submitted.saturating_add(1);
        }
        Ok(())
    }
}
