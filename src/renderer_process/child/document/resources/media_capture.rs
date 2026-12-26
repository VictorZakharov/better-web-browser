//! Capture updates settle script promises; sample delivery is intentionally separate.

use super::super::reporting::merge_outcome;
use super::super::{AdvanceResult, DocumentRuntime};
use crate::engine::dom::NodeId;
use crate::engine::{DecodedImage, ScriptOutcome};
use crate::media_frame_protocol::{MediaPixelFormat, MediaVideoFrameMetadata, nv12_to_bgra};
use crate::renderer_process::child::connection::ChildConnection;
use crate::renderer_protocol::{
    MediaCaptureFrame, MediaCaptureFrameKind, MediaCaptureUpdate, VideoFrameIdentity,
};
use std::time::Instant;

/// New pixels for elements whose boxes stay as they are.
pub(super) struct CapturePicture {
    frame: u64,
    width: u32,
    height: u32,
    nodes: Vec<(NodeId, std::sync::Arc<[u8]>)>,
}

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn deliver_media_capture_update(
        &mut self,
        update: MediaCaptureUpdate,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if update.document != self.id {
            return Ok(None);
        }
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_media_capture_update(update))
            .unwrap_or_default();
        self.complete_network_script_outcome(
            outcome,
            true,
            previous_timer_micros,
            started,
            connection,
        )
    }

    pub(in crate::renderer_process::child) fn deliver_media_capture_frame(
        &mut self,
        frame: MediaCaptureFrame,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if frame.document != self.id {
            return Ok(None);
        }
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let (outcome, picture) = self.present_capture_frame(frame, connection)?;
        let result = self.complete_network_script_outcome(
            outcome,
            false,
            previous_timer_micros,
            started,
            connection,
        )?;
        if let Some(picture) = picture {
            self.send_capture_picture(picture, connection)?;
        }
        Ok(result)
    }

    /// Hands a captured or received frame to everything that uses its track. A picture that is
    /// left has to be painted once the outcome was dealt with.
    pub(super) fn present_capture_frame(
        &mut self,
        frame: MediaCaptureFrame,
        connection: &mut ChildConnection,
    ) -> Result<(ScriptOutcome, Option<CapturePicture>), String> {
        let Some(runtime) = self.script_runtime.as_mut() else {
            return Ok(Default::default());
        };
        let mut outcome = runtime.offer_peer_frame(&frame);
        if frame.kind == MediaCaptureFrameKind::AudioPcm16 {
            connection.play_stream_audio(
                self.id,
                frame.request_id,
                runtime.stream_audio_gain(frame.request_id),
                (frame.width_or_rate, frame.stride_or_channels),
                &frame.bytes,
            );
            merge_outcome(
                &mut outcome,
                runtime.deliver_media_capture_audio_frame(frame),
                self.page.dom.document.id(),
            );
            return Ok((outcome, None));
        }
        if frame.kind != MediaCaptureFrameKind::VideoNv12 {
            return Ok((outcome, None));
        }

        // The capture protocol already validated allocation shape and 2 MiB budget. The media
        // converter's timestamp bound is for finite files; live timing stays on the capture frame.
        let metadata = MediaVideoFrameMetadata {
            source_id: frame.request_id,
            frame_id: frame.sequence,
            timestamp_100ns: 0,
            duration_100ns: 333_333,
            width: frame.width_or_rate,
            height: frame.height_or_frames,
            stride: frame.stride_or_channels,
            format: MediaPixelFormat::Nv12,
            data_length: frame.bytes.len() as u64,
        };
        let decoded = nv12_to_bgra(metadata, &frame.bytes)
            .map_err(|error| format!("capture NV12 conversion failed: {error}"))?;
        // A loadeddata listener may upload the very first camera frame. Install
        // its granted, current track pixels before calling any author callback.
        runtime.set_capture_media_images(frame.request_id, &decoded);
        let informed = runtime.deliver_media_capture_frame_info(
            frame.request_id,
            frame.width_or_rate,
            frame.height_or_frames,
            frame.timestamp_100ns,
        );
        merge_outcome(&mut outcome, informed, self.page.dom.document.id());
        // Callbacks may detach srcObject, remove/disable tracks, or replace the
        // source. Re-read membership before painting or publishing new pixels.
        let nodes = self
            .script_runtime
            .as_ref()
            .map(|runtime| runtime.capture_video_nodes(frame.request_id))
            .unwrap_or_default();
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_capture_media_images(frame.request_id, &decoded);
        }
        let direct = self.paint_capture_frame(frame.sequence, &decoded, nodes, &mut outcome);
        let picture = CapturePicture {
            frame: frame.sequence,
            width: decoded.width,
            height: decoded.height,
            nodes: direct,
        };
        Ok((outcome, Some(picture)))
    }

    /// Installs the frame in its video elements. Returns those whose picture can be replaced
    /// without a new layout.
    fn paint_capture_frame(
        &mut self,
        sequence: u64,
        decoded: &DecodedImage,
        nodes: Vec<(NodeId, bool)>,
        outcome: &mut ScriptOutcome,
    ) -> Vec<(NodeId, std::sync::Arc<[u8]>)> {
        let black = nodes
            .iter()
            .any(|(_, enabled)| !enabled)
            .then(|| black_picture(decoded));
        let mut needs_layout = false;
        let mut direct = Vec::new();
        for (node, enabled) in nodes {
            let Some(target) = self.page.dom.find_node(node) else {
                continue;
            };
            if target.tag_name() != Some("video") {
                continue;
            }
            let identity = VideoFrameIdentity {
                document: self.id,
                revision: self.revision.max(1),
                frame: sequence,
                node: node.to_wire(),
                width: decoded.width,
                height: decoded.height,
            };
            let previous = self.page.images.get(&identity.image_key());
            let first_or_resized = previous
                .is_none_or(|image| image.width != decoded.width || image.height != decoded.height);
            let image = if enabled {
                decoded.clone()
            } else {
                black.as_ref().unwrap().clone()
            };
            match self.page.install_media_frame(node, image.clone()) {
                Ok(key) => {
                    let selected_changed = self.page.select_media_video_track(node, true);
                    if first_or_resized || selected_changed {
                        self.sent_images.remove(&key);
                        needs_layout = true;
                    }
                    if !first_or_resized {
                        direct.push((node, image.bgra));
                    }
                }
                Err(error) => outcome
                    .errors
                    .push(format!("capture frame presentation: {error}")),
            }
        }
        if needs_layout {
            outcome.request_full_render();
        }
        direct
    }

    pub(super) fn send_capture_picture(
        &self,
        picture: CapturePicture,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        // Pixel-only updates do not need a full display-list re-layout. Reuse the existing
        // revision-bound video frame path; any script-triggered presentation is ordered first.
        if self.revision != 0 {
            for (node, pixels) in picture.nodes {
                connection.send_capture_video_frame(
                    VideoFrameIdentity {
                        document: self.id,
                        revision: self.revision,
                        frame: picture.frame,
                        node: node.to_wire(),
                        width: picture.width,
                        height: picture.height,
                    },
                    &pixels,
                )?;
            }
        }
        Ok(())
    }
}

fn black_picture(decoded: &DecodedImage) -> DecodedImage {
    let mut pixels = vec![0_u8; decoded.bgra.len()];
    for alpha in pixels[3..].iter_mut().step_by(4) {
        *alpha = 255;
    }
    DecodedImage {
        width: decoded.width,
        height: decoded.height,
        bgra: pixels.into(),
    }
}
