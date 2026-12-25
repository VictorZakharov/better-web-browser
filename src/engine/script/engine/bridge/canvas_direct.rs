//! Canvas operations that read and write the engine's own typed arrays, so a
//! small stroke does not copy whole bitmap regions. Paints wait on a tape: the
//! script settles a bitmap before it looks at it, see `canvas_later.js`.
use super::*;
use crate::engine::script::canvas_host::{
    curves,
    image_paint::Draw,
    later::{self, Later},
    path_batch,
    tape::Tape,
};
use crate::engine::script::engine::SharedBytes;
use std::rc::Rc;
use std::sync::Arc;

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
        return;
    }
    let queued = match operation {
        "canvasPaintPaths" => paint(scope, &arguments),
        "canvasPaintLater" => paint_later(scope, &arguments),
        "canvasDrawImage" => draw_image(scope, &arguments),
        _ => settle(scope, &arguments),
    };
    bridge.profile_bridge(operation, started);
    output.set_bool(queued.is_some());
}

/// The agent's tape. Isolate slots are dropped before the isolate, and dropping
/// the tape waits for its helper, so no paint outlives the bitmaps' owner.
fn tape(scope: &mut v8::PinScope) -> Rc<Tape> {
    if let Some(tape) = scope.get_slot::<Rc<Tape>>() {
        return tape.clone();
    }
    let tape = Rc::new(Tape::default());
    scope.set_slot(tape.clone());
    tape
}

fn settle(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<()> {
    let bitmap = Span::of(scope, args.get(1))?;
    tape(scope).settle(bitmap.key());
    Some(())
}

/// Arguments: bitmap, its width and height, the region's left, top, right and
/// bottom, the operator, whether the bitmap is opaque, then those of the
/// painter with null for the pixels.
fn paint_later(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<()> {
    if !args.get(1).is_uint8_clamped_array() {
        return None;
    }
    let mut numbers = [0; 6];
    for (index, number) in (2..).zip(&mut numbers) {
        *number = count(scope, args, index)?;
    }
    let [width, height, left, top, right, bottom] = numbers;
    let operator = args.get(8).to_rust_string_lossy(scope);
    let opaque = args.get(9).is_true();
    let bitmap = Span::of(scope, args.get(1))?;
    let name = args.get(10).to_rust_string_lossy(scope);
    let clip = later::clip_slot(&name).map(|slot| 10 + slot as i32);
    let mut values = Vec::with_capacity(16);
    for index in 10..args.length() {
        let value = args.get(index);
        // A clip has a bit for every pixel of the bitmap, too much to copy for every rectangle.
        let shared = match clip == Some(index) && value.is_uint8_array() {
            true => Span::of(scope, value).filter(|clip| !clip.overlaps(&bitmap)),
            false => None,
        };
        values.push(match shared {
            Some(clip) => JsValue::Shared(SharedBytes(Arc::new(ClipBits(clip)))),
            None => values::value_from_v8(scope, value).ok()?,
        });
    }
    let region = [left, top, right, bottom];
    let later = Later::new(values, &operator, opaque, [width, height], region)?;
    if bitmap.length != width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    tape(scope).post(bitmap.key(), later.pixels(), move || {
        // SAFETY: the span keeps the storage alive, and the script settles this
        // paint before it reads, writes or hands over the bitmap.
        let painted = later.paint(unsafe { bitmap.bytes_mut() });
        debug_assert!(painted.is_some(), "an admitted canvas paint was declined");
    });
    Some(())
}

/// Arguments: bitmap, the encoded draw, the source's pixels, then the clip or null.
/// The source may be the bitmap itself: its texels are copied here, after the
/// script settled it.
fn draw_image(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<()> {
    let clip = args.get(4);
    if !args.get(1).is_uint8_clamped_array()
        || !(args.get(3).is_uint8_clamped_array() || args.get(3).is_uint8_array())
        || !(clip.is_null() || clip.is_uint8_array())
    {
        return None;
    }
    let encoded = args.get(2).to_rust_string_lossy(scope);
    let bitmap = Span::of(scope, args.get(1))?;
    let source = Span::of(scope, args.get(3))?;
    let clip = match clip.is_null() {
        true => None,
        false => Some(Span::of(scope, clip)?),
    };
    if clip.as_ref().is_some_and(|clip| clip.overlaps(&bitmap)) {
        return None;
    }
    let clip_length = clip.as_ref().map(|clip| clip.length);
    // SAFETY: no script runs here, and no waiting paint writes to the source.
    let texels = unsafe { source.bytes() };
    let draw = Draw::new(&encoded, texels, bitmap.length, clip_length)?;
    tape(scope).post(bitmap.key(), draw.weight(), move || {
        // SAFETY: the spans keep their storage alive, clips never change once
        // made, and the script settles this paint before it touches the bitmap.
        let clip = clip.as_ref().map(|clip| unsafe { clip.bytes() });
        draw.paint(unsafe { bitmap.bytes_mut() }, clip);
    });
    Some(())
}

fn count(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<usize> {
    let value = args.get(index).integer_value(scope)?;
    usize::try_from(value).ok().filter(|value| *value <= 65536)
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
    let [width, height] = [count(scope, args, 2)?, count(scope, args, 3)?];
    let [paths, geometry_length] = [count(scope, args, 5)?, count(scope, args, 7)?];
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
    let pixels = path_batch::pixels(&numbers);
    tape(scope).post(bitmap.key(), pixels, move || {
        // SAFETY: the spans keep their fixed, unshared storage alive, and no clip
        // shares bytes with the bitmap. Clips never change once made, and the
        // script settles this paint before it touches the bitmap. The painter
        // calls neither script nor V8.
        let clips: Vec<&[u8]> = clips.iter().map(|clip| unsafe { clip.bytes() }).collect();
        let bitmap = unsafe { bitmap.bytes_mut() };
        path_batch::paint(bitmap, &numbers, &geometry, &clips, [width, height]);
    });
    Some(())
}

/// A canvas clip, which nothing writes to once it is made.
struct ClipBits(Span);

impl AsRef<[u8]> for ClipBits {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: the span keeps the storage alive, and `canvas_clip.js` makes a new array for
        // every clip and never hands one to the page.
        unsafe { self.0.bytes() }
    }
}

/// A typed array's bytes in storage that script cannot resize or share. Detaching
/// moves the storage's ownership; the span keeps its own.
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

    /// Differs between live spans, unless they share bytes.
    fn key(&self) -> usize {
        self.start() as usize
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
