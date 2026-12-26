//! What each kind of input does to the document and its scripts.
use super::*;
use crate::renderer_protocol::{
    FocusInput, KeyboardInput, LifecycleInput, ScrollInput, TextInput, WheelInput,
};

#[derive(Default)]
pub(super) struct InputEffect {
    pub(super) outcome: ScriptOutcome,
    pub(super) navigation: Option<(String, NavigationDisposition)>,
    pub(super) cursor: Option<PointerCursorResult>,
    pub(super) wheel: Option<WheelAcknowledgement>,
    pub(super) history_traversal: Option<u64>,
    pub(super) native_text_rejection: Option<NativeTextRejection>,
}

impl From<ScriptOutcome> for InputEffect {
    fn from(outcome: ScriptOutcome) -> Self {
        Self {
            outcome,
            ..Self::default()
        }
    }
}

impl DocumentRuntime {
    pub(super) fn input_changes_accessibility(&self, input: &DocumentInput) -> bool {
        matches!(
            input,
            DocumentInput::Text(_)
                | DocumentInput::NativeText(_)
                | DocumentInput::Selection(_)
                | DocumentInput::Focus(_)
        ) || (matches!(input, DocumentInput::Scroll(_)) && !self.layout.sticky_offsets.is_empty())
    }

    /// Returns `None` when the input's target is gone.
    pub(super) fn apply_input(
        &mut self,
        input: DocumentInput,
    ) -> Result<Option<InputEffect>, String> {
        Ok(Some(match input {
            DocumentInput::Wheel(input) => self.apply_wheel(input)?,
            DocumentInput::Pointer(input) => {
                let interaction = self.pointer_input(input)?;
                InputEffect {
                    navigation: interaction.navigation,
                    cursor: interaction.cursor,
                    ..interaction.outcome.into()
                }
            }
            DocumentInput::Keyboard(input) => self.keyboard_input(input)?,
            DocumentInput::History(input) => InputEffect {
                history_traversal: Some(input.sequence),
                ..self.apply_history_input(input).into()
            },
            DocumentInput::Lifecycle(input) => self.lifecycle_input(input)?.into(),
            input => return self.apply_page_input(input),
        }))
    }

    fn apply_page_input(&mut self, input: DocumentInput) -> Result<Option<InputEffect>, String> {
        let outcome = match input {
            DocumentInput::Text(input) => self.text_input(input)?,
            DocumentInput::NativeText(input) => {
                let applied = self.native_text_input(input)?;
                return Ok(applied.map(|(outcome, native_text_rejection)| InputEffect {
                    native_text_rejection,
                    ..outcome.into()
                }));
            }
            DocumentInput::Selection(input) => Some(self.selection_input(input)?),
            DocumentInput::Focus(input) => Some(self.focus_input(input)?),
            DocumentInput::Scroll(input) => Some(self.scroll_input(input)?),
            _ => unreachable!("handled with the other inputs"),
        };
        Ok(outcome.map(InputEffect::from))
    }

    fn apply_wheel(&mut self, input: WheelInput) -> Result<InputEffect, String> {
        let sequence = input.sequence;
        let started = Instant::now();
        let (outcome, decision) = self.wheel_input(input)?;
        let wheel = Some(WheelAcknowledgement {
            sequence,
            decision,
            viewport_delta_y: outcome.viewport_wheel_delta_y,
            dispatch_micros: micros(started.elapsed()),
        });
        Ok(InputEffect {
            wheel,
            ..outcome.into()
        })
    }

    fn keyboard_input(&mut self, input: KeyboardInput) -> Result<InputEffect, String> {
        let scroll_key = (input.phase == KeyPhase::Down).then(|| input.key.clone());
        let key_code = key_code(&input.key);
        let activates_form = input.phase == KeyPhase::Down && input.key == "Enter";
        // Keyboard events target the focused area, which can be inside a
        // shadow tree even when UI accessibility exposes its host. The
        // input packet's target is only a fallback when no area is focused.
        let target = self
            .focused_node
            .and_then(|id| self.page.dom.find_node(id))
            .or_else(|| input.target.and_then(|target| self.resolve_target(target)));
        let target_id = target.as_ref().map(|node| node.id());
        let result = self.dispatch_user_input(UserInputEvent::Keyboard {
            target,
            phase: phase_name(input.phase),
            key: input.key,
            code: input.code,
            key_code,
            repeat: input.repeat,
            modifiers: input.modifiers.into(),
        })?;
        let mut outcome = result.outcome;
        if result.default_allowed
            && let Some(key) = scroll_key
            && let Some(scrolled) = self.scroll_key(&key)?
        {
            merge_outcome(&mut outcome, scrolled, self.page.dom.document.id());
        }
        let navigation = if activates_form && result.default_allowed {
            self.keyboard_default_action(target_id, &mut outcome)?
        } else {
            None
        };
        Ok(InputEffect {
            navigation,
            ..outcome.into()
        })
    }

    fn text_input(&mut self, input: TextInput) -> Result<Option<ScriptOutcome>, String> {
        let Some(target) = self.resolve_target(input.target) else {
            return Ok(None);
        };
        self.accessibility_selection =
            Some((target.id(), input.selection_start, input.selection_end));
        let mut result = self.dispatch_user_input(UserInputEvent::Text {
            target: target.clone(),
            value: input.value.clone(),
            selection_start: input.selection_start,
            selection_end: input.selection_end,
        })?;
        if self.script_runtime.is_none() && self.edit_scriptless_control(&target, &input.value) {
            request_state_render(&target, &mut result.outcome);
        }
        Ok(Some(result.outcome))
    }

    // Scriptless documents still edit authoritative control
    // state; layout, paint, and submission read it from there.
    fn edit_scriptless_control(&mut self, target: &NodeRef, value: &str) -> bool {
        self.accessibility_values
            .insert(target.id(), value.to_string());
        match target.tag_name() {
            Some("input") => target.user_edit_input(value),
            Some("textarea") => target.set_textarea_raw(value, true),
            Some("select") => target.user_pick_option(value),
            _ => false,
        }
    }

    fn focus_input(&mut self, input: FocusInput) -> Result<ScriptOutcome, String> {
        if !input.focused {
            self.pointer_down = [None; 3];
            self.scroll_drag = None;
        }
        let previous = self.focused_node.and_then(|id| self.page.dom.find_node(id));
        let target = input.target.and_then(|target| self.resolve_target(target));
        if self.script_runtime.is_none() {
            crate::engine::dom::Node::set_focus_target(
                previous.as_ref(),
                input.focused.then_some(target.as_ref()).flatten(),
            );
        }
        self.focused_node = input
            .focused
            .then(|| target.as_ref().map(|node| node.id()))
            .flatten();
        let result = self.dispatch_user_input(UserInputEvent::Focus {
            target,
            focused: input.focused,
        })?;
        Ok(result.outcome)
    }

    fn scroll_input(&mut self, input: ScrollInput) -> Result<ScriptOutcome, String> {
        let changed = self.page.dom.document.scroll_offset.get() != (input.x, input.y);
        self.page.dom.document.scroll_offset.set((input.x, input.y));
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_native_viewport_scroll_offset(input.x, input.y)?;
        }
        if !self.layout.sticky_offsets.is_empty() {
            self.layout.update_sticky_positions(
                &self.page,
                self.viewport.width,
                self.viewport.height,
                self.viewport.style_width,
            );
            if let Some(runtime) = self.script_runtime.as_mut() {
                runtime.set_sticky_offsets(&self.layout.sticky_offsets);
            }
        }
        // CSSOM View queues one document scroll event for the next rendering
        // opportunity. Native frames may replace the offset before that event runs.
        // https://drafts.csswg.org/cssom-view/#scrolling-events
        self.pending_viewport_scroll_event |= changed;
        Ok(ScriptOutcome::default())
    }

    fn lifecycle_input(&mut self, input: LifecycleInput) -> Result<ScriptOutcome, String> {
        if input.state != DocumentLifecycle::Active {
            self.pointer_down = [None; 3];
            self.scroll_drag = None;
        }
        let previous = lifecycle_name(self.lifecycle);
        self.lifecycle = input.state;
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_rendering_environment(
                self.viewport.refresh_rate,
                input.state == DocumentLifecycle::Active,
            );
        }
        let result = self.dispatch_user_input(UserInputEvent::Lifecycle {
            state: lifecycle_name(input.state),
            previous,
        })?;
        Ok(result.outcome)
    }
}

fn lifecycle_name(state: DocumentLifecycle) -> &'static str {
    match state {
        DocumentLifecycle::Active => "active",
        DocumentLifecycle::Hidden => "hidden",
        DocumentLifecycle::Frozen => "frozen",
    }
}

pub(super) fn key_code(key: &str) -> u32 {
    match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Escape" => 27,
        " " => 32,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        _ => key
            .chars()
            .next()
            .filter(|_| key.chars().count() == 1)
            .map_or(0, |c| c.to_ascii_uppercase() as u32),
    }
}

fn phase_name(phase: KeyPhase) -> &'static str {
    match phase {
        KeyPhase::Down => "down",
        KeyPhase::Up => "up",
    }
}
