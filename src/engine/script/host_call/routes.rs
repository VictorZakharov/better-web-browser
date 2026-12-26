//! Finds the handler of a native operation.
//!
//! Each handler owns the operations it names, so the first answer to a name also
//! tells where every later call of that name belongs.
use super::*;

type Handler = fn(&str, &[JsValue], &mut HostState) -> JsResult<Option<JsValue>>;

/// Asked in this order when an operation has not been answered before.
const HANDLERS: &[Handler] = &[
    navigation::dispatch,
    |operation, args, _| super::super::url_host::dispatch(operation, args),
    task_scheduling::dispatch,
    storage::dispatch,
    broadcast_channel::dispatch,
    module_completion::dispatch,
    super::super::network::network_host_call,
    super::super::network::websocket_host::dispatch,
    super::super::network::database_host::dispatch,
    #[cfg(windows)]
    super::super::network::peer_connections::dispatch,
    user_capabilities::dispatch,
    protocol_handler::dispatch,
    popover::dispatch,
    clipboard::dispatch,
    credential::dispatch,
    device::dispatch,
    file_picker::dispatch,
    text_selection::dispatch,
    super::super::wake_lock_host::dispatch,
    permission::dispatch,
    graph_audio::dispatch,
    audio_decode::dispatch,
    |operation, args, state| {
        super::super::audio_codecs::dispatch(operation, args, &mut state.audio_codecs)
    },
    |operation, args, state| {
        super::super::video_codecs::dispatch(operation, args, &mut state.video_codecs)
    },
    |operation, args, state| {
        super::super::image_frames::dispatch(operation, args, &mut state.image_frames)
    },
    media_recorder::dispatch,
    super::super::workers::worker_host_call,
    graphics::dispatch,
    super::super::attribute_host::attribute_host_call,
    super::super::dom_host::dom_host_call,
    super::super::shadow_host::shadow_host_call,
    super::super::cssom_host::cssom_host_call,
    super::super::style_host::style_host_call,
    super::super::viewport_host::viewport_host_call,
    super::super::mutation_host::mutation_host_call,
    |operation, args, state| {
        super::super::text_encoding_host::text_encoding_host_call(
            operation,
            args,
            &mut state.text_decoders,
        )
    },
    |operation, args, state| {
        compression_host::dispatch(operation, args, &mut state.compression_streams)
    },
    super::super::history_host::history_host_call,
    dom_queries::dispatch,
];

/// The handler that answered each operation. Only answered names are kept, so
/// the browser's own operations bound the size.
#[derive(Default)]
pub(in crate::engine::script) struct Routes(HashMap<Box<str>, Handler>);

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    super::super::mutation_host::enforce_tree_budget_for_operation(operation, state)?;
    if let Some(handler) = state.host_call_routes.0.get(operation).copied()
        && let Some(value) = handler(operation, args, state)?
    {
        return Ok(Some(value));
    }
    for handler in HANDLERS {
        if let Some(value) = handler(operation, args, state)? {
            state.host_call_routes.0.insert(operation.into(), *handler);
            return Ok(Some(value));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom;
    use std::rc::Rc;

    #[test]
    fn a_remembered_handler_answers_again_and_unknown_names_are_not_kept() {
        let dom = dom::parse("<p id=a></p>");
        let mut state = HostState::new(
            dom.document.clone(),
            "https://example.com/",
            "UTF-8",
            Rc::new(crate::engine::script::module_loader::WebModuleLoader::new()),
        );
        assert!(
            dispatch("noSuchOperation", &[], &mut state)
                .unwrap()
                .is_none()
        );
        assert!(state.host_call_routes.0.is_empty());
        for _ in 0..2 {
            assert!(
                dispatch("performanceNow", &[], &mut state)
                    .unwrap()
                    .is_some()
            );
            assert_eq!(state.host_call_routes.0.len(), 1);
        }
    }
}
