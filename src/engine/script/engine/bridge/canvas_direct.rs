//! Canvas operations that read and write the engine's own typed arrays during
//! one synchronous call, so a small stroke does not copy whole bitmap regions.
use super::*;
use crate::engine::script::canvas_host::{curves, path_batch};

pub(super) fn dispatch(
    scope: &mut v8::PinScope,
    operation: &str,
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
    if operation == "canvasArcPointsDirect" {
        let count = arc(scope, &arguments);
        bridge.profile_bridge(operation, started);
        output.set_int32(count);
    } else {
        let painted = paint(scope, &arguments).is_some();
        bridge.profile_bridge(operation, started);
        output.set_bool(painted);
    }
}

/// Reads the arc from the first numbers of the array and writes its points over
/// them. Returns the point count, or -1 when the general curve call must run.
fn arc(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> i32 {
    let Some(span) = Span::of(scope, args.get(1)) else {
        return -1;
    };
    if args.length() != 2 || !args.get(1).is_float64_array() {
        return -1;
    }
    let Some(values) = span
        .numbers(13)
        .and_then(|values| <[f64; 13]>::try_from(values).ok())
    else {
        return -1;
    };
    let Some(points) = curves::arc_points(&values) else {
        return -1;
    };
    if points.len() * 16 > span.length {
        return -1;
    }
    // SAFETY: `Span::of` admitted this fixed, unshared storage, no other borrow
    // of it exists, and nothing below runs script or V8 code.
    let bytes = unsafe { span.bytes_mut() };
    for (output, value) in bytes
        .chunks_exact_mut(8)
        .zip(points.iter().flat_map(|point| point.iter()))
    {
        output.copy_from_slice(&value.to_ne_bytes());
    }
    points.len() as i32
}

/// Arguments: bitmap, its width and height, path numbers, path count, geometry,
/// geometry length, then the clips the paths refer to.
fn paint(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<()> {
    if args.length() < 8
        || !args.get(1).is_uint8_clamped_array()
        || !args.get(4).is_float64_array()
        || !args.get(6).is_float64_array()
    {
        return None;
    }
    let count = |index| {
        let value = args.get(index).integer_value(scope)?;
        usize::try_from(value).ok().filter(|value| *value <= 65536)
    };
    let (width, height, paths, geometry_length) = (count(2)?, count(3)?, count(5)?, count(7)?);
    let numbers = Span::of(scope, args.get(4))?.numbers(paths * path_batch::NUMBERS)?;
    let geometry = Span::of(scope, args.get(6))?.numbers(geometry_length)?;
    let bitmap = Span::of(scope, args.get(1))?;
    let mut clips = Vec::new();
    for index in 8..args.length() {
        if !args.get(index).is_uint8_array() {
            return None;
        }
        let clip = Span::of(scope, args.get(index))?;
        if clip.overlaps(&bitmap) {
            return None;
        }
        clips.push(clip);
    }
    // SAFETY: the spans keep their fixed, unshared storage alive, and no clip
    // shares bytes with the bitmap. The painter calls neither script nor V8, and
    // its threads end before it returns.
    let clips: Vec<&[u8]> = clips.iter().map(|clip| unsafe { clip.bytes() }).collect();
    let bitmap = unsafe { bitmap.bytes_mut() };
    path_batch::paint(bitmap, &numbers, &geometry, &clips, [width, height])
}

/// A typed array's bytes in storage that script cannot resize, share or detach
/// while this synchronous call runs.
struct Span {
    storage: v8::SharedRef<v8::BackingStore>,
    offset: usize,
    length: usize,
}

impl Span {
    fn of(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Option<Self> {
        let view = v8::Local::<v8::ArrayBufferView>::try_from(value).ok()?;
        let buffer = view.buffer(scope)?;
        let storage = buffer.get_backing_store();
        if buffer.is_shared_array_buffer()
            || buffer.was_detached()
            || storage.is_resizable_by_user_javascript()
        {
            return None;
        }
        let (offset, length) = (view.byte_offset(), view.byte_length());
        (length > 0 && offset.checked_add(length)? <= storage.byte_length()).then_some(Self {
            storage,
            offset,
            length,
        })
    }

    fn start(&self) -> *mut u8 {
        let base = self
            .storage
            .data()
            .map_or(std::ptr::null_mut(), |data| data.as_ptr().cast::<u8>());
        base.wrapping_add(self.offset)
    }

    fn overlaps(&self, other: &Self) -> bool {
        let (left, right) = (self.start() as usize, other.start() as usize);
        left < right + other.length && right < left + self.length
    }

    fn numbers(&self, count: usize) -> Option<Vec<f64>> {
        // SAFETY: see `bytes`; the borrow ends with this function.
        let bytes = unsafe { self.bytes() }.get(..count * 8)?;
        let (values, _) = bytes.as_chunks::<8>();
        Some(
            values
                .iter()
                .map(|value| f64::from_ne_bytes(*value))
                .collect(),
        )
    }

    /// SAFETY: no mutable borrow of the same storage may exist, and no script
    /// may run, while the slice is used.
    unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: a nonempty in-bounds span has a data pointer, and `storage`
        // keeps it alive.
        unsafe { std::slice::from_raw_parts(self.start(), self.length) }
    }

    /// SAFETY: this must be the only borrow of the storage, and no script may
    /// run, while the slice is used.
    #[allow(clippy::mut_from_ref)]
    unsafe fn bytes_mut(&self) -> &mut [u8] {
        // SAFETY: as in `bytes`.
        unsafe { std::slice::from_raw_parts_mut(self.start(), self.length) }
    }
}
