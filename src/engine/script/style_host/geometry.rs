//! Positions, boxes and scale of rendered elements.
use super::*;

pub(super) fn call(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "intersectionGeometry" => intersection::geometry(args, state),
        "effectiveZoom" => {
            let scale = state
                .node(argument_id(args, 1))
                .map_or(1.0, |node| state.effective_zoom(&node));
            JsValue::from(f64::from(scale))
        }
        "elementsAtPoint" => point_query::elements_at(args, state),
        "clientRects" | "rangeTextRects" => {
            client_rect::client_rect_host_call(operation, args, state)
        }
        "resizeObservation" => resize_observation(args, state),
        "offsetParent" => {
            let parent = state
                .node(argument_id(args, 1))
                .and_then(|node| state.offset_parent(&node));
            JsValue::from(
                parent
                    .map(|parent| state.id_for(&parent))
                    .unwrap_or_default(),
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn resize_observation(args: &[JsValue], state: &mut HostState) -> JsValue {
    state.flush_layout_for(state.node(argument_id(args, 1)), false);
    let node = state.node(argument_id(args, 1));
    let mut depth = 0;
    let mut current = node.clone();
    while let Some(node) = current {
        depth += 1;
        current = Node::composed_parent(&node);
    }
    let boxes = node
        .as_ref()
        .filter(|node| state.is_connected(node))
        .and_then(|node| state.resize_boxes.get(&node.id()).copied())
        .unwrap_or_default();
    let zoom = node.as_ref().map_or(1.0, |node| state.effective_zoom(node));
    JsValue::Array(vec![
        JsValue::from(f64::from(boxes.content.x / zoom)),
        JsValue::from(f64::from(boxes.content.y / zoom)),
        JsValue::from(f64::from(boxes.content.width / zoom)),
        JsValue::from(f64::from(boxes.content.height / zoom)),
        JsValue::from(f64::from(boxes.border_width / zoom)),
        JsValue::from(f64::from(boxes.border_height / zoom)),
        JsValue::from(f64::from(state.media_environment.resolution_dppx * zoom)),
        JsValue::from(depth),
    ])
}
