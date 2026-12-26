//! RSA key generation, encryption and signatures.

use super::arguments::{Arguments, invalid_input, native_error};
use super::{JsResult, JsValue, cng, key_pair};

pub(super) fn dispatch(operation: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    match operation {
        "cryptoSubtleRsaGenerate" => cng::rsa::generate(args.number(1)?)
            .map(key_pair)
            .map_err(native_error),
        "cryptoSubtleRsaValidate" => cng::rsa::validate(args.bytes(2)?, args.boolean(1)?)
            .map(|()| JsValue::Boolean(true))
            .map_err(native_error),
        "cryptoSubtleRsaOaep" => oaep(args),
        "cryptoSubtleRsaSignature" => signature(args),
        _ => Err(invalid_input()),
    }
}

fn oaep(args: Arguments<'_>) -> JsResult<JsValue> {
    cng::rsa::oaep(
        args.boolean(1)?,
        args.name(2)?,
        args.bytes(3)?,
        args.bytes(4)?,
        args.bytes(5)?,
    )
    .map(JsValue::Bytes)
    .map_err(native_error)
}

/// Verifies or creates a signature, as the first argument says.
fn signature(args: Arguments<'_>) -> JsResult<JsValue> {
    let verify = args.boolean(1)?;
    let result = cng::rsa::signature(
        verify,
        args.boolean(2)?,
        args.name(3)?,
        args.number(4)?,
        args.bytes(5)?,
        args.bytes(6)?,
        args.bytes(7)?,
    )
    .map_err(native_error)?;
    if verify {
        Ok(JsValue::Boolean(result.is_some()))
    } else {
        result.map(JsValue::Bytes).ok_or_else(invalid_input)
    }
}
