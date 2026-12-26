use crate::renderer_protocol::wire::{WireReader, WireWriter};
use crate::renderer_protocol::{
    ProtocolError, SensorAction, SensorError, SensorEvent, SensorKind, SensorPermission,
    SensorReading, SensorRequest, SensorUpdate,
};

fn kind_tag(kind: SensorKind) -> u8 {
    match kind {
        SensorKind::Orientation => 1,
        SensorKind::Motion => 2,
        SensorKind::Accelerometer => 3,
        SensorKind::Gyroscope => 4,
        SensorKind::Magnetometer => 5,
        SensorKind::AbsoluteOrientation => 6,
        SensorKind::RelativeOrientation => 7,
        SensorKind::AmbientLight => 8,
        SensorKind::LinearAcceleration => 9,
        SensorKind::Gravity => 10,
        SensorKind::OrientationAbsoluteLegacy => 11,
    }
}

fn kind_from_tag(tag: u8) -> Result<SensorKind, ProtocolError> {
    match tag {
        1 => Ok(SensorKind::Orientation),
        2 => Ok(SensorKind::Motion),
        3 => Ok(SensorKind::Accelerometer),
        4 => Ok(SensorKind::Gyroscope),
        5 => Ok(SensorKind::Magnetometer),
        6 => Ok(SensorKind::AbsoluteOrientation),
        7 => Ok(SensorKind::RelativeOrientation),
        8 => Ok(SensorKind::AmbientLight),
        9 => Ok(SensorKind::LinearAcceleration),
        10 => Ok(SensorKind::Gravity),
        11 => Ok(SensorKind::OrientationAbsoluteLegacy),
        _ => Err(ProtocolError::InvalidPayload("sensor kind")),
    }
}

fn f64(writer: &mut WireWriter, value: f64) {
    writer.u64(value.to_bits());
}

fn read_f64(reader: &mut WireReader<'_>) -> Result<f64, ProtocolError> {
    Ok(f64::from_bits(reader.u64()?))
}

fn optional_f64(writer: &mut WireWriter, value: Option<f64>) {
    writer.bool(value.is_some());
    if let Some(value) = value {
        f64(writer, value);
    }
}

fn read_optional_f64(reader: &mut WireReader<'_>) -> Result<Option<f64>, ProtocolError> {
    reader.optional(read_f64)
}

fn optional_vector(writer: &mut WireWriter, value: Option<[f64; 3]>) {
    writer.bool(value.is_some());
    if let Some(value) = value {
        for coordinate in value {
            f64(writer, coordinate);
        }
    }
}

fn read_optional_vector(reader: &mut WireReader<'_>) -> Result<Option<[f64; 3]>, ProtocolError> {
    if !reader.bool()? {
        return Ok(None);
    }
    Ok(Some([
        read_f64(reader)?,
        read_f64(reader)?,
        read_f64(reader)?,
    ]))
}

pub(super) fn encode_request(request: &SensorRequest) -> Result<Vec<u8>, ProtocolError> {
    request.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(request.document.get());
    writer.u64(request.request_id);
    writer.u64(request.client.id);
    writer.bool(request.client.opaque);
    writer.bool(request.user_activation);
    match request.action {
        SensorAction::RequestPermission { kind, absolute } => {
            writer.u8(1);
            writer.u8(kind_tag(kind));
            writer.bool(absolute);
        }
        SensorAction::Start { kind, frequency_hz } => {
            writer.u8(2);
            writer.u8(kind_tag(kind));
            optional_f64(&mut writer, frequency_hz);
        }
        SensorAction::Stop { kind } => {
            writer.u8(3);
            writer.u8(kind_tag(kind));
        }
    }
    Ok(writer.finish())
}

fn decode_action(reader: &mut WireReader<'_>) -> Result<SensorAction, ProtocolError> {
    Ok(match reader.u8()? {
        1 => SensorAction::RequestPermission {
            kind: reader.u8().and_then(kind_from_tag)?,
            absolute: reader.bool()?,
        },
        2 => SensorAction::Start {
            kind: reader.u8().and_then(kind_from_tag)?,
            frequency_hz: read_optional_f64(reader)?,
        },
        3 => SensorAction::Stop {
            kind: reader.u8().and_then(kind_from_tag)?,
        },
        _ => return Err(ProtocolError::InvalidPayload("sensor action")),
    })
}

pub(super) fn decode_request(bytes: &[u8]) -> Result<SensorRequest, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let document = reader.document()?;
    let request_id = reader.u64()?;
    let client = reader.client()?;
    let user_activation = reader.bool()?;
    let action = decode_action(&mut reader)?;
    reader.finish()?;
    let request = SensorRequest {
        document,
        request_id,
        client,
        user_activation,
        action,
    };
    request.validate()?;
    Ok(request)
}

pub(super) fn encode_update(update: &SensorUpdate) -> Result<Vec<u8>, ProtocolError> {
    update.validate()?;
    let mut writer = WireWriter::new();
    writer.u64(update.document.get());
    writer.u64(update.request_id);
    match &update.event {
        SensorEvent::Permission(SensorPermission::Granted) => writer.u8(1),
        SensorEvent::Permission(SensorPermission::Denied) => writer.u8(2),
        SensorEvent::Activated => writer.u8(3),
        SensorEvent::Error(error) => {
            writer.u8(4);
            writer.u8(match error {
                SensorError::NotAllowed => 1,
                SensorError::NotReadable => 2,
                SensorError::NotSupported => 3,
            });
        }
        SensorEvent::Reading(reading) => encode_reading(&mut writer, reading),
    }
    Ok(writer.finish())
}

fn encode_reading(writer: &mut WireWriter, reading: &SensorReading) {
    match reading {
        SensorReading::Orientation {
            alpha,
            beta,
            gamma,
            absolute,
        } => {
            writer.u8(5);
            optional_f64(writer, *alpha);
            optional_f64(writer, *beta);
            optional_f64(writer, *gamma);
            writer.bool(*absolute);
        }
        SensorReading::Motion {
            acceleration,
            acceleration_including_gravity,
            rotation_rate,
            interval_ms,
        } => {
            writer.u8(6);
            optional_vector(writer, *acceleration);
            optional_vector(writer, *acceleration_including_gravity);
            optional_vector(writer, *rotation_rate);
            f64(writer, *interval_ms);
        }
        SensorReading::ThreeAxis {
            x,
            y,
            z,
            timestamp_ms,
        } => {
            writer.u8(7);
            for value in [x, y, z, timestamp_ms] {
                f64(writer, *value);
            }
        }
        SensorReading::Quaternion {
            x,
            y,
            z,
            w,
            timestamp_ms,
        } => {
            writer.u8(8);
            for value in [x, y, z, w, timestamp_ms] {
                f64(writer, *value);
            }
        }
        SensorReading::Illuminance {
            illuminance,
            timestamp_ms,
        } => {
            writer.u8(9);
            f64(writer, *illuminance);
            f64(writer, *timestamp_ms);
        }
    }
}

fn decode_event(reader: &mut WireReader<'_>) -> Result<SensorEvent, ProtocolError> {
    Ok(match reader.u8()? {
        1 => SensorEvent::Permission(SensorPermission::Granted),
        2 => SensorEvent::Permission(SensorPermission::Denied),
        3 => SensorEvent::Activated,
        4 => SensorEvent::Error(decode_error(reader)?),
        tag => SensorEvent::Reading(decode_reading(tag, reader)?),
    })
}

fn decode_error(reader: &mut WireReader<'_>) -> Result<SensorError, ProtocolError> {
    match reader.u8()? {
        1 => Ok(SensorError::NotAllowed),
        2 => Ok(SensorError::NotReadable),
        3 => Ok(SensorError::NotSupported),
        _ => Err(ProtocolError::InvalidPayload("sensor error")),
    }
}

fn decode_reading(tag: u8, reader: &mut WireReader<'_>) -> Result<SensorReading, ProtocolError> {
    match tag {
        5 => decode_orientation(reader),
        6 => decode_motion(reader),
        7 => {
            let [x, y, z, timestamp_ms] = reader.array(read_f64)?;
            Ok(SensorReading::ThreeAxis {
                x,
                y,
                z,
                timestamp_ms,
            })
        }
        8 => {
            let [x, y, z, w, timestamp_ms] = reader.array(read_f64)?;
            Ok(SensorReading::Quaternion {
                x,
                y,
                z,
                w,
                timestamp_ms,
            })
        }
        9 => {
            let [illuminance, timestamp_ms] = reader.array(read_f64)?;
            Ok(SensorReading::Illuminance {
                illuminance,
                timestamp_ms,
            })
        }
        _ => Err(ProtocolError::InvalidPayload("sensor event")),
    }
}

fn decode_orientation(reader: &mut WireReader<'_>) -> Result<SensorReading, ProtocolError> {
    let [alpha, beta, gamma] = reader.array(read_optional_f64)?;
    Ok(SensorReading::Orientation {
        alpha,
        beta,
        gamma,
        absolute: reader.bool()?,
    })
}

fn decode_motion(reader: &mut WireReader<'_>) -> Result<SensorReading, ProtocolError> {
    let [acceleration, acceleration_including_gravity, rotation_rate] =
        reader.array(read_optional_vector)?;
    Ok(SensorReading::Motion {
        acceleration,
        acceleration_including_gravity,
        rotation_rate,
        interval_ms: read_f64(reader)?,
    })
}

pub(super) fn decode_update(bytes: &[u8]) -> Result<SensorUpdate, ProtocolError> {
    let mut reader = WireReader::new(bytes);
    let document = reader.document()?;
    let request_id = reader.u64()?;
    let event = decode_event(&mut reader)?;
    reader.finish()?;
    let update = SensorUpdate {
        document,
        request_id,
        event,
    };
    update.validate()?;
    Ok(update)
}

#[cfg(test)]
#[path = "sensor/tests.rs"]
mod tests;
