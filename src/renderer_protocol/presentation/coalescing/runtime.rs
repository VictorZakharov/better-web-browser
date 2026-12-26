//! Combining the runtime output of two renderer tasks in delivery order.

use crate::limits::MAX_RUNTIME_REPORT_ENTRIES;
use crate::renderer_protocol::ProtocolError;
use crate::renderer_protocol::presentation::{RuntimeReport, wheel};

impl RuntimeReport {
    pub(crate) fn coalesce(mut self, mut next: Self) -> Result<Self, ProtocolError> {
        next.prepend_wheel_acknowledgements(&mut self)?;
        self.check_entry_counts(&next)?;
        self.check_single_outcomes(&next)?;
        next.scripts_executed = self.scripts_executed.saturating_add(next.scripts_executed);
        next.dom_mutations = self.dom_mutations.saturating_add(next.dom_mutations);
        prepend(&mut next.errors, self.errors);
        prepend(&mut next.console, self.console);
        prepend(&mut next.diagnostics, self.diagnostics);
        if next.navigation_url.is_none() {
            next.navigation_url = self.navigation_url;
            next.navigation_options = self.navigation_options;
        }
        if next.viewport_scroll_y.is_none() {
            next.viewport_scroll_y = self.viewport_scroll_y;
            next.viewport_wheel_delta_y =
                (self.viewport_wheel_delta_y as f64 + next.viewport_wheel_delta_y as f64)
                    .clamp(-(f32::MAX as f64), f32::MAX as f64) as f32;
        }
        next.wheel_has_blocking_listeners = next
            .wheel_has_blocking_listeners
            .or(self.wheel_has_blocking_listeners);
        next.wheel_has_nested_scroll = next
            .wheel_has_nested_scroll
            .or(self.wheel_has_nested_scroll);
        prepend(&mut next.history_actions, self.history_actions);
        next.history_traversal_ack = next.history_traversal_ack.or(self.history_traversal_ack);
        next.native_text_rejection = next.native_text_rejection.or(self.native_text_rejection);
        prepend(&mut next.cookie_updates, self.cookie_updates);
        next.runtime_stopped |= self.runtime_stopped;
        next.render_requested |= self.render_requested;
        Ok(next)
    }

    fn prepend_wheel_acknowledgements(&mut self, prior: &mut Self) -> Result<(), ProtocolError> {
        wheel::validate(&prior.wheel_acknowledgements)?;
        if self.viewport_scroll_y.is_some() {
            // The same absolute-position barrier resets the aggregate below. Keep
            // verdicts observable, but do not reapply their superseded defaults.
            // Incoming contributions follow the new anchor and remain intact.
            for value in &mut prior.wheel_acknowledgements {
                value.viewport_delta_y = 0.0;
            }
        }
        prepend(
            &mut self.wheel_acknowledgements,
            std::mem::take(&mut prior.wheel_acknowledgements),
        );
        wheel::validate(&self.wheel_acknowledgements)
    }

    fn check_entry_counts(&self, next: &Self) -> Result<(), ProtocolError> {
        for (prior, incoming) in [
            (self.errors.len(), next.errors.len()),
            (self.console.len(), next.console.len()),
            (self.diagnostics.len(), next.diagnostics.len()),
            (self.history_actions.len(), next.history_actions.len()),
            (self.cookie_updates.len(), next.cookie_updates.len()),
        ] {
            if prior
                .checked_add(incoming)
                .is_none_or(|total| total > MAX_RUNTIME_REPORT_ENTRIES)
            {
                return Err(ProtocolError::InvalidPayload(
                    "coalesced runtime entry count",
                ));
            }
        }
        Ok(())
    }

    /// Outcomes that a report can carry only once.
    fn check_single_outcomes(&self, next: &Self) -> Result<(), ProtocolError> {
        if self.history_traversal_ack.is_some()
            && next.history_traversal_ack.is_some()
            && self.history_traversal_ack != next.history_traversal_ack
        {
            return Err(ProtocolError::InvalidPayload(
                "coalesced history acknowledgements",
            ));
        }
        if self.native_text_rejection.is_some() && next.native_text_rejection.is_some() {
            return Err(ProtocolError::InvalidPayload(
                "coalesced native text rejections",
            ));
        }
        Ok(())
    }
}

/// Puts the entries of the earlier report before the later one's.
fn prepend<T>(next: &mut Vec<T>, mut prior: Vec<T>) {
    prior.append(next);
    *next = prior;
}
