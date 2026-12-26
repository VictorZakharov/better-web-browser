//! ECDSA and ECDH operations. Every call names the key family and the curve first.

use super::arguments::{Arguments, invalid_input, native_error};
use super::{JsResult, JsValue, cng, key_pair};

pub(super) fn dispatch(operation: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    let family = args.name(1)?;
    let curve = args.name(2)?;
    match operation {
        "cryptoSubtleEcGenerate" => cng::ec::generate(family, curve)
            .map(key_pair)
            .map_err(native_error),
        "cryptoSubtleEcValidate" => cng::ec::validate(family, curve, args.bytes(3)?)
            .map(|()| JsValue::Boolean(true))
            .map_err(native_error),
        "cryptoSubtleEcDerive" => derive(curve, args),
        "cryptoSubtleEcSign" => sign(curve, args),
        "cryptoSubtleEcVerify" => verify(curve, args),
        _ => Err(invalid_input()),
    }
}

fn derive(curve: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    cng::ec::derive(curve, args.bytes(3)?, args.bytes(4)?)
        .map(JsValue::Bytes)
        .map_err(native_error)
}

fn sign(curve: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    cng::ec::sign(curve, args.name(3)?, args.bytes(4)?, args.bytes(5)?)
        .map(JsValue::Bytes)
        .map_err(native_error)
}

fn verify(curve: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    cng::ec::verify(
        curve,
        args.name(3)?,
        args.bytes(4)?,
        args.bytes(5)?,
        args.bytes(6)?,
    )
    .map(JsValue::Boolean)
    .map_err(native_error)
}
