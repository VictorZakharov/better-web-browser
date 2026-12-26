//! Bounded requests and updates for browser-owned physical sensors.

use super::{DocumentId, ProtocolError};
use crate::fetch::RequestClient;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SensorKind {
    Orientation,
    Motion,
    Accelerometer,
    Gyroscope,
    Magnetometer,
    AbsoluteOrientation,
    RelativeOrientation,
    AmbientLight,
    LinearAcceleration,
    Gravity,
    OrientationAbsoluteLegacy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensorPermission {
    Granted,
    Denied,
}

impl SensorPermission {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensorError {
    NotAllowed,
    NotReadable,
    NotSupported,
}

impl SensorError {
    pub const fn dom_name(self) -> &'static str {
        match self {
            Self::NotAllowed => "NotAllowedError",
            Self::NotReadable => "NotReadableError",
            Self::NotSupported => "NotSupportedError",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SensorAction {
    RequestPermission {
        kind: SensorKind,
        absolute: bool,
    },
    Start {
        kind: SensorKind,
        frequency_hz: Option<f64>,
    },
    Stop {
        kind: SensorKind,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SensorRequest {
    pub document: DocumentId,
    pub request_id: u64,
    pub client: RequestClient,
    pub user_activation: bool,
    pub action: SensorAction,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SensorReading {
    Orientation {
        alpha: Option<f64>,
        beta: Option<f64>,
        gamma: Option<f64>,
        absolute: bool,
    },
    Motion {
        acceleration: Option<[f64; 3]>,
        acceleration_including_gravity: Option<[f64; 3]>,
        rotation_rate: Option<[f64; 3]>,
        interval_ms: f64,
    },
    ThreeAxis {
        x: f64,
        y: f64,
        z: f64,
        timestamp_ms: f64,
    },
    Quaternion {
        x: f64,
        y: f64,
        z: f64,
        w: f64,
        timestamp_ms: f64,
    },
    Illuminance {
        illuminance: f64,
        timestamp_ms: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SensorEvent {
    Permission(SensorPermission),
    Activated,
    Reading(SensorReading),
    Error(SensorError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SensorUpdate {
    pub document: DocumentId,
    pub request_id: u64,
    pub event: SensorEvent,
}

impl SensorReading {
    fn is_valid(&self) -> bool {
        match self {
            Self::Orientation {
                alpha, beta, gamma, ..
            } => alpha
                .iter()
                .chain(beta.iter())
                .chain(gamma.iter())
                .copied()
                .all(f64::is_finite),
            Self::Motion {
                acceleration,
                acceleration_including_gravity,
                rotation_rate,
                interval_ms,
            } => {
                nonnegative(*interval_ms)
                    && acceleration.as_ref().is_none_or(|values| finite(values))
                    && acceleration_including_gravity
                        .as_ref()
                        .is_none_or(|values| finite(values))
                    && rotation_rate.as_ref().is_none_or(|values| finite(values))
            }
            Self::ThreeAxis {
                x,
                y,
                z,
                timestamp_ms,
            } => finite(&[*x, *y, *z]) && nonnegative(*timestamp_ms),
            Self::Quaternion {
                x,
                y,
                z,
                w,
                timestamp_ms,
            } => {
                let values = [*x, *y, *z, *w];
                finite(&values)
                    && nonnegative(*timestamp_ms)
                    && values.into_iter().map(|value| value * value).sum::<f64>() > 0.0
            }
            Self::Illuminance {
                illuminance,
                timestamp_ms,
            } => nonnegative(*illuminance) && nonnegative(*timestamp_ms),
        }
    }
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

impl SensorRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.request_id == 0 {
            return Err(ProtocolError::InvalidPayload("sensor request identifier"));
        }
        if let SensorAction::RequestPermission { kind, absolute } = self.action
            && (!matches!(kind, SensorKind::Orientation | SensorKind::Motion)
                || (absolute && kind != SensorKind::Orientation))
        {
            return Err(ProtocolError::InvalidPayload("sensor permission kind"));
        }
        if let SensorAction::Start { frequency_hz, .. } = self.action
            && frequency_hz.is_some_and(|frequency| {
                !frequency.is_finite() || frequency <= 0.0 || frequency > 60.0
            })
        {
            return Err(ProtocolError::InvalidPayload("sensor frequency"));
        }
        Ok(())
    }
}

impl SensorUpdate {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.request_id == 0 {
            return Err(ProtocolError::InvalidPayload("sensor update identifier"));
        }
        if let SensorEvent::Reading(reading) = &self.event
            && !reading.is_valid()
        {
            return Err(ProtocolError::InvalidPayload("sensor reading"));
        }
        Ok(())
    }
}
