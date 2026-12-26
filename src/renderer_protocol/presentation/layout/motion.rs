//! Running effects on paint groups: plain numbers, bounded before anything is allocated.
use super::*;
use crate::engine::affine::Affine2D;
use crate::engine::motion::{
    Direction, Easing, Frame, Function, MAX_FRAMES, MAX_FUNCTIONS, MAX_PARTS, OpacityTrack, Timing,
    Track, TransformMotion, TransformPart,
};
use std::sync::Arc;

const INVALID: ProtocolError = ProtocolError::InvalidPayload("paint motion");

/// Whether an effect is well formed and stays inside the presented coordinate range.
pub(in crate::renderer_protocol::presentation) fn valid(motion: &TransformMotion) -> bool {
    motion.is_valid()
        && motion
            .origin
            .iter()
            .all(|value| value.abs() <= f64::from(MAX_PRESENTATION_COORDINATE))
        && motion.parts.iter().all(|part| affine::valid(part.rest))
}

pub(in crate::renderer_protocol::presentation) fn valid_opacity(track: &OpacityTrack) -> bool {
    track.is_valid(|value| (0.0..=1.0).contains(value))
}

pub(super) fn encode(
    writer: &mut WireWriter,
    motion: Option<&TransformMotion>,
) -> Result<(), ProtocolError> {
    let Some(motion) = motion else {
        writer.u8(0);
        return Ok(());
    };
    if !valid(motion) {
        return Err(INVALID);
    }
    writer.u8(motion.parts.len() as u8);
    motion.origin.iter().for_each(|value| f64(writer, *value));
    for part in motion.parts.iter() {
        affine::encode(writer, part.rest)?;
        writer.bool(part.track.is_some());
        if let Some(track) = &part.track {
            encode_track(writer, track, |writer, functions| {
                writer.u8(functions.len() as u8);
                functions
                    .iter()
                    .for_each(|value| encode_function(writer, *value));
            });
        }
    }
    Ok(())
}

pub(super) fn decode(
    reader: &mut WireReader<'_>,
) -> Result<Option<Box<TransformMotion>>, ProtocolError> {
    let count = usize::from(reader.u8()?);
    if count == 0 {
        return Ok(None);
    }
    if count > MAX_PARTS {
        return Err(INVALID);
    }
    let origin = read_pair(reader)?;
    let parts = reader.list(count, decode_part)?;
    let motion = TransformMotion {
        origin,
        parts: Arc::from(parts),
    };
    valid(&motion)
        .then(|| Some(Box::new(motion)))
        .ok_or(INVALID)
}

fn decode_part(reader: &mut WireReader<'_>) -> Result<TransformPart, ProtocolError> {
    let rest: Affine2D = affine::decode(reader)?;
    let track = reader.optional(|reader| decode_track(reader, decode_functions))?;
    Ok(TransformPart { rest, track })
}

fn decode_functions(reader: &mut WireReader<'_>) -> Result<Vec<Function>, ProtocolError> {
    let count = usize::from(reader.u8()?);
    if count > MAX_FUNCTIONS {
        return Err(INVALID);
    }
    (0..count).map(|_| decode_function(reader)).collect()
}

pub(super) fn encode_opacity(
    writer: &mut WireWriter,
    track: Option<&OpacityTrack>,
) -> Result<(), ProtocolError> {
    writer.bool(track.is_some());
    if let Some(track) = track {
        if !valid_opacity(track) {
            return Err(INVALID);
        }
        encode_track(writer, track, |writer, value| writer.f32(*value));
    }
    Ok(())
}

pub(super) fn decode_opacity(
    reader: &mut WireReader<'_>,
) -> Result<Option<Arc<OpacityTrack>>, ProtocolError> {
    if !reader.bool()? {
        return Ok(None);
    }
    let track = decode_track(reader, |reader| reader.f32())?;
    valid_opacity(&track)
        .then(|| Some(Arc::new(track)))
        .ok_or(INVALID)
}

fn f64(writer: &mut WireWriter, value: f64) {
    writer.u64(value.to_bits());
}

fn read_f64(reader: &mut WireReader<'_>) -> Result<f64, ProtocolError> {
    Ok(f64::from_bits(reader.u64()?))
}

fn read_pair(reader: &mut WireReader<'_>) -> Result<[f64; 2], ProtocolError> {
    Ok([read_f64(reader)?, read_f64(reader)?])
}

fn encode_track<T>(writer: &mut WireWriter, track: &Track<T>, value: impl Fn(&mut WireWriter, &T)) {
    let timing = &track.timing;
    writer.u64(timing.anchor as u64);
    for number in [
        timing.hold,
        timing.rate,
        timing.delay,
        timing.duration,
        timing.iterations,
        timing.iteration_start,
    ] {
        f64(writer, number);
    }
    writer.u8(match timing.direction {
        Direction::Normal => 0,
        Direction::Reverse => 1,
        Direction::Alternate => 2,
        Direction::AlternateReverse => 3,
    });
    writer.bool(timing.fills_backwards);
    encode_easing(writer, timing.easing);
    writer.u16(track.frames.len() as u16);
    for frame in &track.frames {
        f64(writer, frame.offset);
        encode_easing(writer, frame.easing);
        value(writer, &frame.value);
    }
}

fn decode_track<T>(
    reader: &mut WireReader<'_>,
    value: impl Fn(&mut WireReader<'_>) -> Result<T, ProtocolError>,
) -> Result<Track<T>, ProtocolError> {
    let timing = decode_timing(reader)?;
    let count = usize::from(reader.u16()?);
    if count > MAX_FRAMES {
        return Err(INVALID);
    }
    let frames = (0..count)
        .map(|_| {
            Ok(Frame {
                offset: read_f64(reader)?,
                easing: decode_easing(reader)?,
                value: value(reader)?,
            })
        })
        .collect::<Result<_, ProtocolError>>()?;
    Ok(Track { timing, frames })
}

fn decode_timing(reader: &mut WireReader<'_>) -> Result<Timing, ProtocolError> {
    let anchor = reader.u64()? as i64;
    let [hold, rate, delay, duration, iterations, iteration_start] = reader.array(read_f64)?;
    Ok(Timing {
        anchor,
        hold,
        rate,
        delay,
        duration,
        iterations,
        iteration_start,
        direction: decode_direction(reader)?,
        fills_backwards: reader.bool()?,
        easing: decode_easing(reader)?,
    })
}

fn decode_direction(reader: &mut WireReader<'_>) -> Result<Direction, ProtocolError> {
    match reader.u8()? {
        0 => Ok(Direction::Normal),
        1 => Ok(Direction::Reverse),
        2 => Ok(Direction::Alternate),
        3 => Ok(Direction::AlternateReverse),
        _ => Err(INVALID),
    }
}

fn encode_easing(writer: &mut WireWriter, easing: Easing) {
    match easing {
        Easing::Linear => writer.u8(0),
        Easing::CubicBezier(points) => {
            writer.u8(1);
            points.iter().for_each(|value| f64(writer, *value));
        }
        Easing::Steps(count, start, end) => {
            writer.u8(2);
            writer.u32(count);
            writer.bool(start);
            writer.bool(end);
        }
    }
}

fn decode_easing(reader: &mut WireReader<'_>) -> Result<Easing, ProtocolError> {
    Ok(match reader.u8()? {
        0 => Easing::Linear,
        1 => {
            let [a, b] = read_pair(reader)?;
            let [c, d] = read_pair(reader)?;
            Easing::CubicBezier([a, b, c, d])
        }
        2 => Easing::Steps(reader.u32()?, reader.bool()?, reader.bool()?),
        _ => return Err(INVALID),
    })
}

fn encode_function(writer: &mut WireWriter, function: Function) {
    let (tag, values) = match function {
        Function::Translate(values) => (0, values),
        Function::Scale(values) => (1, values),
        Function::Rotate(angle) => (2, [angle, 0.0]),
        Function::Skew(values) => (3, values),
    };
    writer.u8(tag);
    values.iter().for_each(|value| f64(writer, *value));
}

fn decode_function(reader: &mut WireReader<'_>) -> Result<Function, ProtocolError> {
    let tag = reader.u8()?;
    let values = read_pair(reader)?;
    Ok(match tag {
        0 => Function::Translate(values),
        1 => Function::Scale(values),
        2 => Function::Rotate(values[0]),
        3 => Function::Skew(values),
        _ => return Err(INVALID),
    })
}

#[cfg(test)]
mod tests;
