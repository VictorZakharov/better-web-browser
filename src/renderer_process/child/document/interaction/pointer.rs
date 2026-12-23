//! Pointer hit testing, button ownership and activation within one document.
use super::*;

impl DocumentRuntime {
    pub(super) fn pointer_input(
        &mut self,
        input: PointerInput,
    ) -> Result<PointerInteraction, String> {
        if input.phase != PointerPhase::LockedMove
            && let Some(outcome) = self.scrollbar_pointer(input)?
        {
            return Ok(PointerInteraction {
                outcome,
                navigation: None,
                cursor: None,
            });
        }
        if input.target.is_none()
            && input.phase != PointerPhase::Leave
            && let Some(interaction) = self.frame_pointer_input(input)
        {
            return Ok(interaction);
        }
        let target = (input.phase != PointerPhase::Leave)
            .then(|| {
                if input.phase == PointerPhase::LockedMove {
                    return input
                        .target
                        .and_then(|target| self.resolve_target(target))
                        .map(|node| HitTarget {
                            node,
                            link: None,
                            control: None,
                        });
                }
                input
                    .target
                    .and_then(|target| self.explicit_target(target))
                    .or_else(|| self.hit_target(input.x, input.y))
            })
            .flatten();
        let cursor = (input.phase == PointerPhase::Move).then_some(PointerCursorResult {
            document: self.id,
            sequence: input.sequence,
            cursor: cursor_for_target(target.as_ref()),
        });
        let target_id = target.as_ref().map(|target| target.node.id());
        let button_index = dom_button(input.button) as usize;
        if input.phase != PointerPhase::Activate {
            // State snapshots also observe a button released outside the content surface.
            // Keep only a matching current release long enough to determine activation.
            for (index, mask) in [1, 4, 2].into_iter().enumerate() {
                if input.buttons & mask == 0
                    && !(input.phase == PointerPhase::Up && button_index == index)
                {
                    self.pointer_down[index] = None;
                }
            }
        }
        let activate = match input.phase {
            PointerPhase::Down => {
                if input.button != PointerButton::None {
                    self.pointer_down[button_index] = target_id;
                }
                false
            }
            PointerPhase::Up => {
                self.pointer_down[button_index]
                    .take()
                    .is_some_and(|id| Some(id) == target_id)
                    && matches!(input.button, PointerButton::Primary | PointerButton::Middle)
            }
            PointerPhase::Activate => {
                matches!(input.button, PointerButton::Primary | PointerButton::Middle)
            }
            PointerPhase::Move | PointerPhase::LockedMove | PointerPhase::Leave => false,
        };
        let result = self.dispatch_user_input(UserInputEvent::Pointer {
            target: target.as_ref().map(|target| target.node.clone()),
            phase: match input.phase {
                PointerPhase::Move => "move",
                PointerPhase::LockedMove => "lockedmove",
                PointerPhase::Leave => "leave",
                PointerPhase::Down => "down",
                PointerPhase::Up => "up",
                PointerPhase::Activate => "activate",
            },
            button: dom_button(input.button),
            buttons: input.buttons,
            x: input.x,
            y: input.y,
            activate,
            modifiers: input.modifiers.into(),
        })?;
        let mut outcome = result.outcome;
        if self.script_runtime.is_none() {
            let boundary = crate::engine::dom::Node::update_hover_path(
                &mut self.scriptless_pointer_path,
                target.as_ref().map(|target| target.node.clone()),
            );
            if !boundary.entering.is_empty() || !boundary.leaving.is_empty() {
                // Like the scripted path, the cascade bounds each designation change by the
                // rules that use `:hover`.
                let mut attribute_changes = Vec::new();
                for node in boundary.leaving.iter().chain(&boundary.entering) {
                    crate::engine::invalidation::record_attribute_change(
                        &mut attribute_changes,
                        node,
                        crate::engine::invalidation::HOVER_STATE,
                    );
                }
                outcome.request_full_render();
                outcome.invalidation = crate::engine::invalidation::RenderInvalidation {
                    roots: Vec::new(),
                    impact: crate::engine::invalidation::MutationKind::PointerDesignation.impact(),
                    mutation_count: 0,
                    rebuild_style_rules: false,
                    removed_nodes: Vec::new(),
                    removals_are_local: false,
                    removals_are_text: false,
                    attribute_changes,
                    child_list_roots: Vec::new(),
                    element_roots: Vec::new(),
                };
            }
        }
        let navigation = if activate && result.default_allowed {
            self.pointer_default_action(target.as_ref(), input, &mut outcome)?
        } else {
            None
        };
        Ok(PointerInteraction {
            outcome,
            navigation,
            cursor,
        })
    }
}

impl DocumentRuntime {
    fn frame_pointer_input(&mut self, input: PointerInput) -> Option<PointerInteraction> {
        let (document, target, x, y) =
            crate::renderer_process::child::document::frames_paint::hit_frame(
                &self.frame_paint,
                input.x,
                input.y,
            )
            .map(|(frame, target, x, y)| (frame.document, target, x, y))?;
        let target_id = target.as_ref().map(|node| node.id());
        let button_index = dom_button(input.button) as usize;
        if input.phase != PointerPhase::Activate {
            for (index, mask) in [1, 4, 2].into_iter().enumerate() {
                if input.buttons & mask == 0
                    && !(input.phase == PointerPhase::Up && button_index == index)
                {
                    self.pointer_down[index] = None;
                }
            }
        }
        let activate = match input.phase {
            PointerPhase::Down => {
                if input.button != PointerButton::None {
                    self.pointer_down[button_index] = target_id;
                }
                false
            }
            PointerPhase::Up => {
                self.pointer_down[button_index]
                    .take()
                    .is_some_and(|id| Some(id) == target_id)
                    && matches!(input.button, PointerButton::Primary | PointerButton::Middle)
            }
            PointerPhase::Activate => {
                matches!(input.button, PointerButton::Primary | PointerButton::Middle)
            }
            PointerPhase::Move | PointerPhase::LockedMove | PointerPhase::Leave => false,
        };
        let result = self.script_runtime.as_mut()?.dispatch_frame_input(
            document,
            UserInputEvent::Pointer {
                target,
                phase: match input.phase {
                    PointerPhase::Move => "move",
                    PointerPhase::LockedMove => "lockedmove",
                    PointerPhase::Leave => "leave",
                    PointerPhase::Down => "down",
                    PointerPhase::Up => "up",
                    PointerPhase::Activate => "activate",
                },
                button: dom_button(input.button),
                buttons: input.buttons,
                x,
                y,
                activate,
                modifiers: input.modifiers.into(),
            },
        )?;
        Some(PointerInteraction {
            outcome: result.outcome,
            navigation: None,
            cursor: (input.phase == PointerPhase::Move).then_some(PointerCursorResult {
                document: self.id,
                sequence: input.sequence,
                cursor: PointerCursor::Pointer,
            }),
        })
    }
}

fn dom_button(button: PointerButton) -> u8 {
    match button {
        PointerButton::Primary | PointerButton::None => 0,
        PointerButton::Middle => 1,
        PointerButton::Secondary => 2,
    }
}
