//! Wheel default actions target the nearest scrollable ancestor under the pointer.
use super::*;
use crate::engine::dom::Node;
use crate::engine::invalidation::{MutationKind, RenderInvalidation};
use crate::renderer_protocol::{WheelDecision, WheelInput};

struct ScrollbarHit {
    id: NodeId,
    scroll: crate::engine::layout::ScrollBox,
    vertical: bool,
    thumb: crate::engine::RectF,
    /// In the layout coordinates of the scroll box.
    point: (f32, f32),
}

impl DocumentRuntime {
    pub(super) fn scroll_key(&mut self, key: &str) -> Result<Option<ScriptOutcome>, String> {
        let Some(id) = self.focused_node else {
            return Ok(None);
        };
        let Some(scroll) = self.layout.scroll_boxes.get(&id).copied() else {
            return Ok(None);
        };
        if !scroll.user_y {
            return Ok(None);
        }
        let value = match key {
            "ArrowUp" => scroll.offset_y - 40.0,
            "ArrowDown" => scroll.offset_y + 40.0,
            "PageUp" => scroll.offset_y - scroll.port.height,
            "PageDown" | " " => scroll.offset_y + scroll.port.height,
            "Home" => 0.0,
            "End" => scroll.content_height,
            _ => return Ok(None),
        };
        self.set_element_scroll(id, true, value).map(Some)
    }
    pub(super) fn scrollbar_pointer(
        &mut self,
        input: PointerInput,
    ) -> Result<Option<ScriptOutcome>, String> {
        if let Some(drag) = self.scroll_drag {
            if input.phase == PointerPhase::Up || input.buttons & 1 == 0 {
                self.scroll_drag = None;
            }
            if matches!(input.phase, PointerPhase::Move | PointerPhase::Up) {
                return self.drag_scrollbar(input, drag);
            }
        }
        if !matches!(input.phase, PointerPhase::Down | PointerPhase::Activate)
            || input.button != PointerButton::Primary
        {
            return Ok(None);
        }
        match self.scrollbar_at(input.x, input.y) {
            Some(hit) => self.press_scrollbar(input, hit).map(Some),
            None => Ok(None),
        }
    }

    fn drag_scrollbar(
        &mut self,
        input: PointerInput,
        (id, vertical, origin, offset): (NodeId, bool, f32, f32),
    ) -> Result<Option<ScriptOutcome>, String> {
        let Some(scroll) = self.layout.scroll_boxes.get(&id).copied() else {
            return Ok(None);
        };
        let Some((track, thumb)) = scroll.scrollbar(vertical) else {
            return Ok(None);
        };
        let (position, travel, maximum) = if vertical {
            (
                input.y,
                track.height - thumb.height,
                scroll.content_height - scroll.port.height,
            )
        } else {
            (
                input.x,
                track.width - thumb.width,
                scroll.content_width - scroll.port.width,
            )
        };
        let next = offset + (position - origin) * maximum / travel.max(1.0);
        self.set_element_scroll(id, vertical, next).map(Some)
    }

    fn scrollbar_at(&self, x: f32, y: f32) -> Option<ScrollbarHit> {
        for id in self.layout.node_paint_order.iter().rev() {
            let Some((scroll, point)) = self.scroll_box_at(*id, x, y) else {
                continue;
            };
            for vertical in [true, false] {
                if let Some((track, thumb)) = scroll.scrollbar(vertical)
                    && contains(track, point.0, point.1)
                {
                    return Some(ScrollbarHit {
                        id: *id,
                        scroll,
                        vertical,
                        thumb,
                        point,
                    });
                }
            }
        }
        None
    }

    /// Returns the node's scroll box and the point in its layout coordinates, unless the box
    /// cannot be hit there.
    fn scroll_box_at(
        &self,
        id: NodeId,
        x: f32,
        y: f32,
    ) -> Option<(crate::engine::layout::ScrollBox, (f32, f32))> {
        let scroll = self.layout.scroll_boxes.get(&id)?;
        let node = self.page.dom.find_node(id)?;
        if self.layout.hit_excluded.contains(&node.id())
            || !self.layout.point_in_scroll_clips(&node, x, y)
        {
            return None;
        }
        let raw = self.layout.node_bounds.get(&id)?;
        let visual = self.layout.visual_rect(&node)?;
        Some((*scroll, (x - visual.x + raw.x, y - visual.y + raw.y)))
    }

    fn press_scrollbar(
        &mut self,
        input: PointerInput,
        hit: ScrollbarHit,
    ) -> Result<ScriptOutcome, String> {
        let ScrollbarHit {
            id,
            scroll,
            vertical,
            thumb,
            point,
        } = hit;
        let (offset, page, position, pressed, thumb_start) = if vertical {
            (
                scroll.offset_y,
                scroll.port.height,
                input.y,
                point.1,
                thumb.y,
            )
        } else {
            (
                scroll.offset_x,
                scroll.port.width,
                input.x,
                point.0,
                thumb.x,
            )
        };
        self.focused_node = Some(id);
        self.pointer_down = [None; 3];
        if contains(thumb, point.0, point.1) {
            if input.phase == PointerPhase::Down {
                self.scroll_drag = Some((id, vertical, position, offset));
            }
            return Ok(ScriptOutcome::default());
        }
        let step = if pressed < thumb_start { -page } else { page };
        self.set_element_scroll(id, vertical, offset + step)
    }

    fn set_element_scroll(
        &mut self,
        id: NodeId,
        vertical: bool,
        value: f32,
    ) -> Result<ScriptOutcome, String> {
        let Some(node) = self.page.dom.find_node(id) else {
            return Ok(ScriptOutcome::default());
        };
        let Some(scroll) = self.layout.scroll_boxes.get(&id) else {
            return Ok(ScriptOutcome::default());
        };
        let offset = scroll.clamp(
            if vertical { scroll.offset_x } else { value },
            if vertical { value } else { scroll.offset_y },
        );
        if node.scroll_offset.replace(offset) == offset {
            return Ok(ScriptOutcome::default());
        }
        let mut result = self
            .dispatch_user_input(UserInputEvent::ElementScroll { target: node })?
            .outcome;
        result.request_full_render();
        self.merge_element_scroll(&mut result, id);
        self.geometry_observers_pending = true;
        Ok(result)
    }

    /// Says why the redraw is needed; one without a reason rebuilds every style rule.
    fn merge_element_scroll(&self, outcome: &mut ScriptOutcome, scroller: NodeId) {
        outcome.invalidation.merge_conservatively(
            RenderInvalidation {
                roots: vec![scroller],
                impact: MutationKind::ElementScroll.impact(),
                ..RenderInvalidation::default()
            },
            self.page.dom.document.id(),
        );
    }

    pub(super) fn wheel_input(
        &mut self,
        input: WheelInput,
    ) -> Result<(ScriptOutcome, WheelDecision), String> {
        self.adopt_viewport_position(input.viewport_y)?;
        let target = input
            .target
            .and_then(|target| self.resolve_target(target))
            .or_else(|| self.hit_target(input.x, input.y).map(|target| target.node));
        let result = self.dispatch_user_input(UserInputEvent::Wheel {
            target: target.clone(),
            x: input.x,
            y: input.y,
            delta_x: input.delta_x,
            delta_y: input.delta_y,
            modifiers: input.modifiers.into(),
        })?;
        let mut outcome = result.outcome;
        if !result.default_allowed {
            return Ok((outcome, WheelDecision::Cancelled));
        }
        if outcome.render_requested {
            self.page.refresh_resources_after_invalidation_for_viewport(
                self.viewport.style_width,
                self.viewport.height,
                &outcome.invalidation,
            );
            self.rebuild_layout();
        }
        if let Some(decision) = self.scroll_nested(target, &input, &mut outcome)? {
            return Ok((outcome, decision));
        }
        // The browser may still be animating earlier wheel inputs. An absolute position based
        // on input.viewport_y loses distance when multiple events were queued at that position.
        outcome.viewport_wheel_delta_y = input.delta_y;
        Ok((
            outcome,
            if input.delta_y == 0.0 {
                WheelDecision::NoMotion
            } else {
                WheelDecision::Viewport
            },
        ))
    }

    fn adopt_viewport_position(&mut self, position: f32) -> Result<(), String> {
        let (viewport_x, viewport_y) = self.page.dom.document.scroll_offset.get();
        if viewport_y == position {
            return Ok(());
        }
        // A later wheel can overtake an unsent native animation position.
        // Make that position visible to its listener and retain the one
        // pending CSSOM View scroll event for the rendering update.
        self.page
            .dom
            .document
            .scroll_offset
            .set((viewport_x, position));
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_native_viewport_scroll_offset(viewport_x, position)?;
        }
        self.pending_viewport_scroll_event = true;
        Ok(())
    }

    /// Scrolls the nearest ancestor of `target` that can move with this wheel, if any.
    fn scroll_nested(
        &mut self,
        target: Option<NodeRef>,
        input: &WheelInput,
        outcome: &mut ScriptOutcome,
    ) -> Result<Option<WheelDecision>, String> {
        let mut current = target;
        while let Some(node) = current {
            if let Some(scroll) = self.layout.scroll_boxes.get(&node.id()).copied()
                && scroll.can_scroll(input.delta_x, input.delta_y)
            {
                let offset = scroll.clamp(
                    scroll.offset_x + if scroll.user_x { input.delta_x } else { 0.0 },
                    scroll.offset_y + if scroll.user_y { input.delta_y } else { 0.0 },
                );
                let previous_offset = node.scroll_offset.get();
                node.scroll_offset.set(offset);
                let event = self.dispatch_user_input(UserInputEvent::ElementScroll {
                    target: node.clone(),
                })?;
                // CSSOM View scroll notifications are queued, not dispatched inline.
                // This verdict describes the default-action offset in its owning
                // snapshot; a later listener reset owns a separate presentation.
                // https://drafts.csswg.org/cssom-view/#scrolling-events
                let moved = node.scroll_offset.get() != previous_offset;
                merge_outcome(outcome, event.outcome, self.page.dom.document.id());
                outcome.request_full_render();
                self.merge_element_scroll(outcome, node.id());
                self.geometry_observers_pending = true;
                return Ok(Some(if moved {
                    WheelDecision::NestedScroll
                } else {
                    WheelDecision::NoMotion
                }));
            }
            current = Node::composed_parent(&node);
        }
        Ok(None)
    }
}
