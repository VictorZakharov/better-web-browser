//! Screen sharing for `getDisplayMedia`. Windows shows the picker, so a page gets only the window
//! or screen that the user chooses there, for one request and never again.
//!
//! Unlike a camera, a shared screen stays shared while the user works in other windows: that is
//! what it is for. Windows draws a border around whatever is being shared.
//!
//! https://w3c.github.io/mediacapture-screen-share/

mod pixels;
mod session;
#[cfg(test)]
mod tests;

use super::app_state::BrowserState;
use super::browser_app::TabMessageRouter;
use super::capture::{CaptureContext, CaptureKey, CaptureRoute};
use super::platform::Hwnd;
use super::tabs::TabId;
use better_web_browser::renderer_protocol::{
    MediaCaptureError, MediaCaptureEvent, MediaCaptureFrame, MediaCaptureFrameKind,
};
use session::{Frame, Shared, Status};
use std::collections::HashMap;
use std::sync::Arc;

const MAX_SHARED_DISPLAYS: usize = 4;
/// The number of the only track, which is video.
const TRACK: u8 = 1;

struct Entry {
    context: CaptureContext,
    shared: Arc<Shared>,
    started: bool,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

#[derive(Default)]
pub(super) struct DisplayCaptures(HashMap<CaptureKey, Entry>);

impl DisplayCaptures {
    /// Admits a request. Only one picker is open at a time.
    fn begin(
        &mut self,
        context: CaptureContext,
        foreground: bool,
        router: TabMessageRouter,
    ) -> Result<Arc<Shared>, MediaCaptureError> {
        if !foreground || !context.admissible() {
            return Err(MediaCaptureError::NotAllowed);
        }
        if self.0.len() >= MAX_SHARED_DISPLAYS
            || self.0.contains_key(&context.key)
            || self.0.values().any(|entry| !entry.started)
        {
            return Err(MediaCaptureError::NotReadable);
        }
        let shared = Shared::new(router, context.key.tab);
        self.0.insert(
            context.key,
            Entry {
                context,
                shared: Arc::clone(&shared),
                started: false,
            },
        );
        Ok(shared)
    }

    /// Whether the page's own request was one of these. A request of another origin is left alone.
    fn stop(&mut self, key: CaptureKey, origin: &better_web_browser::fetch::Origin) -> bool {
        let own = self
            .0
            .get(&key)
            .is_some_and(|entry| entry.context.origin == *origin);
        if own {
            self.0.remove(&key);
        }
        own
    }

    pub(super) fn retire_tab(&mut self, tab: TabId) {
        self.0.retain(|key, _| key.tab != tab);
    }

    fn take(&mut self) -> Vec<(CaptureContext, Vec<Status>, Option<Frame>)> {
        let mut updates = Vec::new();
        for entry in self.0.values_mut() {
            let (statuses, frame) = entry.shared.take();
            entry.started |= statuses.contains(&Status::Started);
            if !statuses.is_empty() || frame.is_some() {
                updates.push((entry.context.clone(), statuses, frame));
            }
        }
        for (context, statuses, _) in &updates {
            if statuses.iter().any(|status| *status != Status::Started) {
                self.0.remove(&context.key);
            }
        }
        updates
    }
}

fn event(status: Status) -> MediaCaptureEvent {
    match status {
        Status::Started => MediaCaptureEvent::Started {
            camera: true,
            microphone: false,
        },
        Status::Failed(error) => MediaCaptureEvent::Error(error),
        Status::Ended => MediaCaptureEvent::Ended,
    }
}

fn message(key: CaptureKey, frame: Frame) -> MediaCaptureFrame {
    MediaCaptureFrame {
        document: key.document,
        request_id: key.request_id,
        track_id: u64::from(TRACK),
        sequence: frame.sequence,
        timestamp_100ns: frame.timestamp_100ns,
        kind: MediaCaptureFrameKind::VideoNv12,
        width_or_rate: frame.width,
        height_or_frames: frame.height,
        stride_or_channels: frame.width,
        bytes: frame.nv12,
    }
}

impl BrowserState {
    pub(super) fn start_display_capture(&mut self, context: CaptureContext, route: &CaptureRoute) {
        let foreground = self.capture_foreground(context.key.tab);
        let key = context.key;
        let admitted = self.app.display_captures.borrow_mut().begin(
            context,
            foreground,
            self.app.tab_router.clone(),
        );
        let result = admitted.and_then(|shared| {
            session::pick(self.window as Hwnd, shared).map_err(|_| {
                self.app.display_captures.borrow_mut().0.remove(&key);
                MediaCaptureError::NotReadable
            })
        });
        if let Err(error) = result {
            let _ = route.send(MediaCaptureEvent::Error(error));
        }
    }

    /// Whether `key` was a shared screen, which is no longer shared.
    pub(super) fn stop_display_capture(
        &mut self,
        key: CaptureKey,
        origin: &better_web_browser::fetch::Origin,
    ) -> bool {
        self.app.display_captures.borrow_mut().stop(key, origin)
    }

    pub(super) fn tick_display_capture(&mut self) {
        let updates = self.app.display_captures.borrow_mut().take();
        for (context, statuses, frame) in updates {
            let key = context.key;
            let delivered = self.live_capture_route(&context).is_some_and(|route| {
                statuses
                    .into_iter()
                    .all(|status| route.send(event(status)).is_ok())
                    && frame.is_none_or(|frame| route.send_frame(message(key, frame)).is_ok())
            });
            if !delivered {
                self.app.display_captures.borrow_mut().0.remove(&key);
            }
        }
    }
}
