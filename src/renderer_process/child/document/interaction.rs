//! Renderer-owned hit testing, DOM event dispatch, default actions, and input sequencing.

mod default_actions;
mod effects;
mod history;
mod hit_testing;
mod inputs;
mod native_text;
mod pointer;
mod publication_diagnostics;
mod rendering;
mod scrolling;
mod selection;
mod state_render;
mod viewport;
use state_render::request_state_render;

use super::*;
use crate::engine::dom::{NodeId, NodeRef};
use crate::engine::{ControlKind, ControlSpec, DisplayItem, UserInputEvent, UserInputModifiers};
use crate::renderer_protocol::{
    DocumentInput, DocumentLifecycle, DocumentNodeId, InputModifiers, KeyPhase, NativeTextInput,
    NativeTextRejection, NavigationDisposition, PointerButton, PointerCursor, PointerCursorResult,
    PointerInput, PointerPhase, PresentationAcknowledgement,
};

#[derive(Default)]
pub(in crate::renderer_process::child) struct InteractionResult {
    pub(in crate::renderer_process::child) presentation: Option<AdvanceResult>,
    pub(in crate::renderer_process::child) navigation: Option<(String, NavigationDisposition)>,
    pub(in crate::renderer_process::child) cursor: Option<PointerCursorResult>,
}
struct PointerInteraction {
    outcome: ScriptOutcome,
    navigation: Option<(String, NavigationDisposition)>,
    cursor: Option<PointerCursorResult>,
}

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn interact(
        &mut self,
        input: DocumentInput,
        connection: &mut ChildConnection,
    ) -> Result<InteractionResult, String> {
        input.validate().map_err(|error| error.to_string())?;
        if input.document() != self.id || input.sequence() <= self.last_input_sequence {
            return Ok(InteractionResult::default());
        }
        self.last_input_sequence = input.sequence();
        let input_kind = publication_diagnostics::input_kind(&input);
        let previous_scroll_timer =
            matches!(&input, DocumentInput::Scroll(_)).then(|| self.next_timer_micros());
        self.media_activation.observe(&input);
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_audio_activation(self.media_activation.allows(1_000));
        }
        let force_accessibility_update = self.input_changes_accessibility(&input);
        let Some(mut effect) = self.apply_input(input)? else {
            return Ok(InteractionResult::default());
        };
        self.admit_user_input_outcome(&mut effect.outcome, connection)?;
        if let Some(wheel) = effect.wheel.as_mut() {
            // Admission can run callbacks with a later absolute scroll. Retain
            // only the default-action contribution that survives that barrier.
            wheel.viewport_delta_y = effect.outcome.viewport_wheel_delta_y;
        }
        let mut presentation = self.presentation_after_user_input(
            effect.outcome,
            input_kind,
            force_accessibility_update,
            effect.wheel,
            previous_scroll_timer,
            connection,
        )?;
        if let Some(sequence) = effect.history_traversal {
            history::attach_acknowledgement(&mut presentation, sequence)?;
        }
        if let Some(rejection) = effect.native_text_rejection {
            native_text::attach_rejection(&mut presentation, rejection)?;
        }
        Ok(InteractionResult {
            presentation,
            navigation: effect.navigation,
            cursor: effect.cursor,
        })
    }

    pub(in crate::renderer_process::child) fn acknowledge_presentation(
        &mut self,
        acknowledgement: PresentationAcknowledgement,
    ) -> Result<(), String> {
        acknowledgement
            .validate()
            .map_err(|error| error.to_string())?;
        if acknowledgement.document != self.id
            || acknowledgement.revision <= self.last_acknowledged_revision
        {
            return Ok(());
        }
        if acknowledgement.revision > self.revision {
            return Err("browser acknowledged an unsent presentation revision".into());
        }
        self.last_acknowledged_revision = acknowledgement.revision;
        Ok(())
    }
}

struct HitTarget {
    node: NodeRef,
    link: Option<String>,
    control: Option<ControlSpec>,
}

fn cursor_for_target(target: Option<&HitTarget>) -> PointerCursor {
    cursor_for_link(target.is_some_and(|target| target.link.is_some()))
}

fn cursor_for_link(actionable_link: bool) -> PointerCursor {
    if actionable_link {
        PointerCursor::Pointer
    } else {
        PointerCursor::Default
    }
}

impl From<InputModifiers> for UserInputModifiers {
    fn from(modifiers: InputModifiers) -> Self {
        Self {
            alt: modifiers.alt,
            control: modifiers.control,
            shift: modifiers.shift,
            meta: modifiers.meta,
        }
    }
}

fn contains(rect: crate::engine::RectF, x: f32, y: f32) -> bool {
    x >= rect.x && x <= rect.right() && y >= rect.y && y <= rect.bottom()
}

#[cfg(test)]
mod tests;
