//! A bounded, synchronous read-only bitmap predicate. Unlike a painter it
//! returns no storage, needs no copied allocation and retains no author handle.
use super::*;
use crate::engine::script::canvas_host::hidden_rgb::hidden_rgb;

pub(super) fn dispatch(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut output: v8::ReturnValue,
) {
    let Some(bridge) = scope.get_current_context().get_slot::<HostBridge>() else {
        throw_error(scope, inactive_host());
        return;
    };
    let active = match &*bridge {
        HostBridge::Document(host) => host.upgrade().is_some(),
        HostBridge::Worker(host) => host.upgrade().is_some(),
    };
    if !active {
        throw_error(scope, inactive_host());
        return;
    }
    let started = bridge.profile_start();
    let result = inspect(scope, &arguments);
    bridge.profile_bridge("canvasBitmapHasHiddenRgb", started);
    match result {
        Some(hidden) => output.set(v8::Boolean::new(scope, hidden).into()),
        None => output.set(v8::null(scope).into()),
    }
}

fn inspect(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<bool> {
    let value = args.get(1);
    if args.length() != 2 || (!value.is_uint8_array() && !value.is_uint8_clamped_array()) {
        return None;
    }
    let view = v8::Local::<v8::ArrayBufferView>::try_from(value).ok()?;
    let buffer = view.buffer(scope)?;
    let storage = buffer.get_backing_store();
    if buffer.is_shared_array_buffer()
        || buffer.was_detached()
        || storage.is_resizable_by_user_javascript()
    {
        return None;
    }
    let offset = view.byte_offset();
    let length = view.byte_length();
    if !length.is_multiple_of(4)
        || length > crate::limits::MAX_CANVAS_PIXELS * 4
        || offset.checked_add(length)? > storage.byte_length()
    {
        return None;
    }
    if length == 0 {
        return Some(false);
    }
    let pointer = storage.data()?.as_ptr().cast::<u8>();
    // SAFETY: The retained backing store pins the admitted in-bounds span.
    // Shared/growable/resizable/detached buffers are rejected. This pure Rust
    // predicate calls no V8/author code and neither mutates nor retains bytes;
    // the calling isolate cannot repaint or detach its fixed storage meanwhile.
    let bytes = unsafe { std::slice::from_raw_parts(pointer.add(offset), length) };
    Some(hidden_rgb(bytes))
}
