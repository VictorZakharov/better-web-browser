//! Layout may lag behind changes that are confined to boxes showing nothing. Applications that
//! draw their own interface keep such a copy for assistive technology and rewrite it every frame,
//! which laid out the whole page for no visible result. Script still reads current geometry: a
//! CSSOM query flushes its own layout. Observers catch up once the wait is over.
use super::*;

const LONGEST_WAIT: Duration = Duration::from_millis(500);

impl DocumentRuntime {
    /// Whether this checkpoint keeps its layout although script changed the document.
    pub(in crate::renderer_process::child::document) fn unseen_layout_waits(
        &mut self,
        outcome: &ScriptOutcome,
        style: &StyleRefreshStats,
    ) -> bool {
        if self.unseen_layout_is_due()
            || !self
                .page
                .invalidation_is_confined_unseen(&outcome.invalidation, style)
            || !self.install_canvas_presentation()
        {
            return false;
        }
        self.rendering.unseen_since.get_or_insert_with(Instant::now);
        true
    }

    pub(in crate::renderer_process::child::document) fn unseen_layout_is_due(&self) -> bool {
        self.unseen_layout_remaining()
            .is_some_and(|remaining| remaining.is_zero())
    }

    pub(super) fn unseen_layout_remaining(&self) -> Option<Duration> {
        let since = self.rendering.unseen_since?;
        Some(LONGEST_WAIT.saturating_sub(since.elapsed()))
    }
}
