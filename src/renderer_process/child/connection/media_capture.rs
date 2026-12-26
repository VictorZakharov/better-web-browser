//! Document-scoped browser capture requests and updates.

use super::super::document::AdvanceResult;
use super::*;
use crate::renderer_protocol::{
    MediaCaptureFrame, MediaCaptureRequest, MediaCaptureUpdate, VideoFrameChunk, VideoFrameIdentity,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

impl ChildConnection {
    pub(in crate::renderer_process::child) fn send_capture_video_frame(
        &mut self,
        identity: VideoFrameIdentity,
        bgra: &[u8],
    ) -> Result<(), String> {
        if bgra.len() != identity.byte_length().map_err(|error| error.to_string())? {
            return Err("capture video frame size mismatch".into());
        }
        let mut writer = self.writer.lock().map_err(|error| error.to_string())?;
        for (index, bytes) in bgra.chunks(1024 * 1024).enumerate() {
            writer
                .send_renderer(&RendererMessage::VideoFrame(VideoFrameChunk {
                    identity: identity.clone(),
                    offset: (index * 1024 * 1024) as u32,
                    bytes: bytes.to_vec(),
                }))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(in crate::renderer_process::child) fn send_media_capture_request(
        &mut self,
        request: MediaCaptureRequest,
    ) -> Result<(), String> {
        request.validate().map_err(|error| error.to_string())?;
        self.writer
            .send_renderer(&RendererMessage::MediaCaptureRequest(request))
            .map_err(|error| error.to_string())
    }

    pub(super) fn deliver_media_capture_update(
        &mut self,
        update: MediaCaptureUpdate,
    ) -> Result<(), String> {
        update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.deliver_media_capture_update(update, connection)
        })
    }

    pub(super) fn deliver_media_capture_frame(
        &mut self,
        frame: MediaCaptureFrame,
    ) -> Result<(), String> {
        frame.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(frame.document, |runtime, connection| {
            runtime.deliver_media_capture_frame(frame, connection)
        })
    }

    /// Pictures of peers that the media process is done with.
    pub(super) fn deliver_peer_video(&mut self, document: DocumentId) -> Result<(), String> {
        let results = self.finished_peer_video();
        if results.is_empty() {
            return Ok(());
        }
        self.deliver_to_document(document, |runtime, connection| {
            runtime.deliver_peer_video(results, connection)
        })
    }

    fn deliver_to_document(
        &mut self,
        document: DocumentId,
        deliver: impl FnOnce(&mut DocumentRuntime, &mut Self) -> Result<Option<AdvanceResult>, String>,
    ) -> Result<(), String> {
        let Some(mut runtime) = self.document.take() else {
            return Ok(());
        };
        if runtime.id() != document {
            self.document = Some(runtime);
            return Ok(());
        }
        let result = catch_unwind(AssertUnwindSafe(|| deliver(&mut runtime, self)));
        match result {
            Ok(Ok(Some(update))) => self.send_document_update(update)?,
            Ok(Ok(None)) => {}
            Ok(Err(error)) => return self.send_document_failure(document, error),
            Err(payload) => {
                return self.send_document_failure(document, super::runtime::panic_detail(payload));
            }
        }
        if !self.stopping {
            self.document = Some(runtime);
        }
        Ok(())
    }
}
