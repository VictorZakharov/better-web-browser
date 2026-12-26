//! AES modes. Where a call both encrypts and decrypts, the first argument chooses decryption.

use super::arguments::{Arguments, invalid_input, native_error};
use super::{JsResult, JsValue, cng};

pub(super) fn dispatch(operation: &str, args: Arguments<'_>) -> JsResult<JsValue> {
    match operation {
        "cryptoSubtleAesCbc" => cbc(args),
        "cryptoSubtleAesCtr" => ctr(args),
        "cryptoSubtleAesGcm" => gcm(args),
        "cryptoSubtleAesKw" => key_wrap(args),
        _ => Err(invalid_input()),
    }
}

fn cbc(args: Arguments<'_>) -> JsResult<JsValue> {
    cng::aes_cbc(
        args.boolean(1)?,
        args.bytes(2)?,
        args.bytes(3)?,
        args.bytes(4)?,
    )
    .map(JsValue::Bytes)
    .map_err(native_error)
}

fn ctr(args: Arguments<'_>) -> JsResult<JsValue> {
    cng::aes_ctr(
        args.bytes(1)?,
        args.bytes(2)?,
        args.number(3)?,
        args.bytes(4)?,
    )
    .map(JsValue::Bytes)
    .map_err(native_error)
}

fn gcm(args: Arguments<'_>) -> JsResult<JsValue> {
    cng::aes_gcm(
        args.boolean(1)?,
        args.bytes(2)?,
        args.bytes(3)?,
        args.bytes(4)?,
        args.bytes(5)?,
        args.number(6)? as usize,
    )
    .map(JsValue::Bytes)
    .map_err(native_error)
}

fn key_wrap(args: Arguments<'_>) -> JsResult<JsValue> {
    let result = if args.boolean(1)? {
        cng::kw::unwrap(args.bytes(2)?, args.bytes(3)?)
    } else {
        cng::kw::wrap(args.bytes(2)?, args.bytes(3)?)
    };
    result.map(JsValue::Bytes).map_err(native_error)
}
