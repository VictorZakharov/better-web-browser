//! The JSON that the bootstrap's native-event dispatcher takes for each input event.
use super::*;
use serde_json::{Value, json};

/// Every event belongs to one of the groups below.
pub(super) fn payload(host: &RefCell<HostState>, event: &UserInputEvent) -> Value {
    let payload = match event {
        UserInputEvent::Wheel { .. }
        | UserInputEvent::Pointer { .. }
        | UserInputEvent::Keyboard { .. }
        | UserInputEvent::ElementScroll { .. }
        | UserInputEvent::Focus { .. } => input_payload(host, event),
        UserInputEvent::Text { .. }
        | UserInputEvent::NativeText { .. }
        | UserInputEvent::Selection { .. } => text_payload(host, event),
        UserInputEvent::Simple { .. }
        | UserInputEvent::ImageResource { .. }
        | UserInputEvent::Media { .. }
        | UserInputEvent::MediaSource { .. } => resource_payload(host, event),
        UserInputEvent::FragmentNavigation { .. }
        | UserInputEvent::Scroll { .. }
        | UserInputEvent::Viewport { .. }
        | UserInputEvent::Lifecycle { .. } => document_payload(host, event),
        UserInputEvent::Fullscreen { .. }
        | UserInputEvent::WakeLock { .. }
        | UserInputEvent::PointerLock { .. } => request_payload(event),
    };
    payload.unwrap_or_default()
}

fn node_id(host: &RefCell<HostState>, node: &NodeRef) -> u32 {
    host.borrow_mut().id_for(node)
}

/// The identifier of an event target, or 0 when the event has none.
fn target_id(host: &RefCell<HostState>, node: &Option<NodeRef>) -> u32 {
    node.as_ref().map_or(0, |node| node_id(host, node))
}

fn input_payload(host: &RefCell<HostState>, event: &UserInputEvent) -> Option<Value> {
    Some(match event {
        UserInputEvent::Wheel {
            target: node,
            x,
            y,
            delta_x,
            delta_y,
            modifiers,
        } => json!({
            "kind": "wheel", "target": target_id(host, node), "x": x, "y": y, "deltaX": delta_x, "deltaY": delta_y,
            "alt": modifiers.alt, "control": modifiers.control, "shift": modifiers.shift, "meta": modifiers.meta
        }),
        UserInputEvent::ElementScroll { target: node } => {
            json!({ "kind": "elementScroll", "target": node_id(host, node) })
        }
        UserInputEvent::Pointer {
            target: node,
            phase,
            button,
            buttons,
            x,
            y,
            activate,
            modifiers,
        } => {
            let boundary = pointer_boundary(&mut host.borrow_mut(), node.clone());
            json!({
                "kind": "pointer", "target": target_id(host, node), "phase": phase,
                "boundary": boundary,
                "button": button, "buttons": buttons, "x": x, "y": y,
                "activate": activate, "alt": modifiers.alt,
                "control": modifiers.control, "shift": modifiers.shift, "meta": modifiers.meta
            })
        }
        UserInputEvent::Keyboard {
            target: node,
            phase,
            key,
            code,
            key_code,
            repeat,
            modifiers,
        } => json!({
            "kind": "keyboard", "target": target_id(host, node), "phase": phase,
            "key": key, "code": code, "keyCode": key_code, "repeat": repeat,
            "alt": modifiers.alt, "control": modifiers.control,
            "shift": modifiers.shift, "meta": modifiers.meta
        }),
        UserInputEvent::Focus {
            target: node,
            focused,
        } => json!({
            "kind": "focus", "target": target_id(host, node), "focused": focused
        }),
        _ => return None,
    })
}

fn pointer_boundary(state: &mut HostState, target: Option<NodeRef>) -> Value {
    let boundary = Node::update_hover_path(&mut state.pointer_path, target);
    for node in boundary.leaving.iter().chain(&boundary.entering) {
        if state.mutation_requires_render(node) {
            state.pending_invalidation.record(
                &state.document,
                Some(node),
                MutationKind::PointerDesignation,
            );
            state.pending_layout_invalidation.record(
                &state.document,
                Some(node),
                MutationKind::PointerDesignation,
            );
            state.record_script_style_mutation(Some(node), MutationKind::PointerDesignation);
            state.timers.request_render();
        }
    }
    json!({
        "previous": boundary.previous.as_ref().map(|node| state.id_for(node)).unwrap_or(0),
        "next": boundary.next.as_ref().map(|node| state.id_for(node)).unwrap_or(0),
        "leave": boundary.leaving.iter().map(|node| state.id_for(node)).collect::<Vec<_>>(),
        "enter": boundary.entering.iter().rev().map(|node| state.id_for(node)).collect::<Vec<_>>()
    })
}

fn text_payload(host: &RefCell<HostState>, event: &UserInputEvent) -> Option<Value> {
    Some(match event {
        UserInputEvent::Text {
            target: node,
            value,
            selection_start,
            selection_end,
        } => json!({
            "kind": "text", "target": node_id(host, node), "value": value,
            "selectionStart": selection_start, "selectionEnd": selection_end
        }),
        UserInputEvent::NativeText {
            target: node,
            value,
            selection_start,
            selection_end,
            input_type,
            pre_selection,
        } => json!({
            "kind": "nativeText", "target": node_id(host, node), "value": value,
            "selectionStart": selection_start, "selectionEnd": selection_end,
            "inputType": input_type,
            "beforeSelectionStart": pre_selection.map(|(start, _)| start),
            "beforeSelectionEnd": pre_selection.map(|(_, end)| end)
        }),
        UserInputEvent::Selection {
            target: node,
            selection_start,
            selection_end,
            direction,
        } => json!({
            "kind": "selection", "target": node_id(host, node),
            "selectionStart": selection_start, "selectionEnd": selection_end,
            "direction": direction.as_str()
        }),
        _ => return None,
    })
}

fn resource_payload(host: &RefCell<HostState>, event: &UserInputEvent) -> Option<Value> {
    Some(match event {
        UserInputEvent::Simple {
            target: node,
            event_type,
            bubbles,
            cancelable,
        } => json!({
            "kind": "simple", "target": node_id(host, node), "type": event_type,
            "bubbles": bubbles, "cancelable": cancelable
        }),
        UserInputEvent::ImageResource {
            target: node,
            event_type,
            natural_width,
            natural_height,
        } => json!({
            "kind": "imageResource", "target": node_id(host, node), "type": event_type,
            "naturalWidth": natural_width, "naturalHeight": natural_height
        }),
        UserInputEvent::Media {
            target: node,
            request_id,
            disposition,
            current_time,
            duration,
            width,
            height,
            buffered,
        } => json!({
            "kind": "media", "target": node_id(host, node), "requestId": request_id,
            "disposition": disposition, "currentTime": current_time, "duration": duration,
            "width": width, "height": height, "buffered": buffered
        }),
        UserInputEvent::MediaSource {
            target: node,
            disposition,
            source_url,
            reason,
        } => json!({
            "kind": "mediaSource", "target": node_id(host, node),
            "disposition": disposition, "sourceUrl": source_url,
            "reason": reason
        }),
        _ => return None,
    })
}

fn document_payload(host: &RefCell<HostState>, event: &UserInputEvent) -> Option<Value> {
    Some(match event {
        UserInputEvent::FragmentNavigation { url } => {
            json!({ "kind": "fragmentNavigation", "url": url })
        }
        UserInputEvent::Scroll { x, y } => {
            host.borrow().document.scroll_offset.set((*x, *y));
            json!({ "kind": "scroll", "x": x, "y": y })
        }
        UserInputEvent::Viewport {
            width,
            height,
            layout_width,
            layout_height,
            scale,
        } => json!({
            "kind": "viewport", "width": width, "height": height,
            "layoutWidth": layout_width, "layoutHeight": layout_height, "scale": scale
        }),
        UserInputEvent::Lifecycle { state, previous } => json!({
            "kind": "lifecycle", "state": state, "previous": previous
        }),
        _ => return None,
    })
}

/// How the browser answered a request that the document made.
fn request_payload(event: &UserInputEvent) -> Option<Value> {
    let (kind, request_id, disposition) = match event {
        UserInputEvent::Fullscreen {
            request_id,
            disposition,
        } => ("fullscreen", request_id, disposition),
        UserInputEvent::WakeLock {
            request_id,
            disposition,
        } => ("wakeLock", request_id, disposition),
        UserInputEvent::PointerLock {
            request_id,
            disposition,
        } => ("pointerLock", request_id, disposition),
        _ => return None,
    };
    Some(json!({ "kind": kind, "requestId": request_id, "disposition": disposition }))
}
