//! Script-to-browser sensor bridge. Physical readings and consent remain browser-owned.

use super::super::binding_helpers::{argument_string, js_string};
use super::super::types::ScriptSensorAction;
use super::super::*;
use crate::renderer_protocol::{
    DocumentId, SensorAction, SensorEvent, SensorKind, SensorReading, SensorRequest, SensorUpdate,
};
use serde::Deserialize;

const MAX_SENSOR_ACTIONS_PER_TASK: usize = 64;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Command {
    RequestPermission {
        sensor: String,
        #[serde(default)]
        absolute: bool,
    },
    Start {
        sensor: String,
        #[serde(rename = "frequencyHz")]
        frequency_hz: Option<f64>,
    },
    Stop {
        sensor: String,
        id: u64,
    },
}

fn sensor_kind(name: &str) -> Option<SensorKind> {
    match name {
        "orientation" => Some(SensorKind::Orientation),
        "orientationAbsoluteLegacy" => Some(SensorKind::OrientationAbsoluteLegacy),
        "motion" => Some(SensorKind::Motion),
        "accelerometer" => Some(SensorKind::Accelerometer),
        "linearAcceleration" => Some(SensorKind::LinearAcceleration),
        "gravity" => Some(SensorKind::Gravity),
        "gyroscope" => Some(SensorKind::Gyroscope),
        "magnetometer" => Some(SensorKind::Magnetometer),
        "absoluteOrientation" => Some(SensorKind::AbsoluteOrientation),
        "relativeOrientation" => Some(SensorKind::RelativeOrientation),
        "ambientLight" => Some(SensorKind::AmbientLight),
        _ => None,
    }
}

fn available(state: &HostState) -> bool {
    cfg!(windows)
        && !state.embedded
        // An opaque origin (including file: and sandboxed documents) has no
        // origin-scoped permission key. Numeric loopback remains trustworthy.
        && super::super::engine::crypto::trustworthy_url(&state.document_origin.serialize())
}

fn type_failure(message: &'static str) -> JsError {
    JsNativeError::typ().with_message(message).into()
}

fn range_failure(message: &'static str) -> JsError {
    JsNativeError::range().with_message(message).into()
}

pub(super) fn dispatch(
    operation: &str,
    args: &[JsValue],
    state: &mut HostState,
) -> JsResult<Option<JsValue>> {
    let value = match operation {
        "sensorAvailable" => JsValue::from(available(state)),
        "sensorTakeUpdate" => js_string(state.pending_sensor_update.take().unwrap_or_default()),
        "sensorRequest" => request(args, state)?,
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn request(args: &[JsValue], state: &mut HostState) -> JsResult<JsValue> {
    if !available(state) {
        return Err(type_failure("Sensors require a secure top-level document"));
    }
    let payload = argument_string(args, 1)?;
    if payload.len() > 1024 {
        return Err(range_failure("Sensor request exceeds the browser limit"));
    }
    let command: Command = serde_json::from_str(&payload)
        .map_err(|_| JsNativeError::typ().with_message("Invalid sensor request"))?;
    if state.pending_sensor_actions.len() >= MAX_SENSOR_ACTIONS_PER_TASK {
        return Err(range_failure("Sensor task queue limit exceeded"));
    }
    let (id, action, allocated) = sensor_action(command, state)?;
    let request = SensorRequest {
        document: DocumentId::new(1).expect("nonzero protocol document"),
        request_id: id,
        client: state.fetch_client,
        user_activation: state.user_input_active,
        action,
    };
    let is_valid = request.validate().is_ok();
    // A failed request gives up its new identifier, and a stopped sensor its old one.
    if is_valid != allocated {
        state.fetch_identifiers.borrow_mut().finish(id as u32);
    }
    if !is_valid {
        return Err(range_failure("Sensor request has invalid values"));
    }
    state.pending_sensor_actions.push(ScriptSensorAction {
        request_id: id,
        client: state.fetch_client,
        user_activation: state.user_input_active,
        action,
    });
    Ok(JsValue::from(id as u32))
}

/// The request's identifier and action, and whether the identifier is new.
fn sensor_action(command: Command, state: &HostState) -> JsResult<(u64, SensorAction, bool)> {
    match command {
        Command::RequestPermission { sensor, absolute } => {
            let kind = known_kind(&sensor)?;
            if absolute && kind != SensorKind::Orientation {
                return Err(type_failure(
                    "Absolute permission applies only to orientation",
                ));
            }
            let action = SensorAction::RequestPermission { kind, absolute };
            Ok((allocate(state)?, action, true))
        }
        Command::Start {
            sensor,
            frequency_hz,
        } => {
            let kind = known_kind(&sensor)?;
            let action = SensorAction::Start { kind, frequency_hz };
            Ok((allocate(state)?, action, true))
        }
        Command::Stop { sensor, id } => {
            let kind = known_kind(&sensor)?;
            Ok((id, SensorAction::Stop { kind }, false))
        }
    }
}

fn known_kind(sensor: &str) -> JsResult<SensorKind> {
    sensor_kind(sensor).ok_or_else(|| type_failure("Unknown sensor kind"))
}

fn allocate(state: &HostState) -> JsResult<u64> {
    let id = state
        .fetch_identifiers
        .borrow_mut()
        .allocate(state.document.id())?;
    Ok(u64::from(id))
}

pub(in crate::engine::script) fn deliver_event(
    context: &mut Context,
    host: &Rc<RefCell<HostState>>,
    update: &SensorUpdate,
) -> JsResult<()> {
    let event = match &update.event {
        SensorEvent::Permission(permission) => serde_json::json!({
            "kind": "permission", "permission": permission.as_str(),
        }),
        SensorEvent::Activated => serde_json::json!({"kind": "activated"}),
        SensorEvent::Error(error) => serde_json::json!({
            "kind": "error", "name": error.dom_name(),
        }),
        SensorEvent::Reading(SensorReading::Orientation {
            alpha,
            beta,
            gamma,
            absolute,
        }) => serde_json::json!({
            "kind": "orientation", "alpha": alpha, "beta": beta,
            "gamma": gamma, "absolute": absolute,
        }),
        SensorEvent::Reading(SensorReading::Motion {
            acceleration,
            acceleration_including_gravity,
            rotation_rate,
            interval_ms,
        }) => serde_json::json!({
            "kind": "motion", "acceleration": acceleration,
            "accelerationIncludingGravity": acceleration_including_gravity,
            "rotationRate": rotation_rate, "interval": interval_ms,
        }),
        SensorEvent::Reading(SensorReading::ThreeAxis { x, y, z, .. }) => serde_json::json!({
            "kind": "threeAxis", "x": x, "y": y, "z": z,
        }),
        SensorEvent::Reading(SensorReading::Quaternion { x, y, z, w, .. }) => serde_json::json!({
            "kind": "quaternion", "x": x, "y": y, "z": z, "w": w,
        }),
        SensorEvent::Reading(SensorReading::Illuminance { illuminance, .. }) => serde_json::json!({
            "kind": "illuminance", "illuminance": illuminance,
        }),
    };
    let serialized = serde_json::json!({
        "id": update.request_id, "event": event,
    })
    .to_string();
    // Page script can see the delivery function, but cannot forge its input. The
    // native bridge atomically consumes this one pending browser-authenticated update.
    host.borrow_mut().pending_sensor_update = Some(serialized);
    let result = context.call_global("__receiveSensorUpdate", &[]);
    host.borrow_mut().pending_sensor_update = None;
    result?;
    context.run_jobs()
}
