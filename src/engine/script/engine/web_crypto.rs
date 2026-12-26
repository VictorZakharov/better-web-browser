//! Native Web Crypto primitives. JS owns Web IDL conversion, key usages and extractability;
//! the host independently bounds allocations and never substitutes a non-cryptographic fallback.

mod aes;
mod arguments;
mod cng;
mod elliptic;
mod rsa;

use arguments::{Arguments, invalid_input, native_error};

use super::value::{JsNativeError, JsResult, JsValue};

const MAX_INPUT: usize = 16 * 1024 * 1024;
// PBKDF2 is synchronous in this isolated renderer. Bound CPU work as well as
// allocation so an untrusted page cannot monopolize its script thread.
const MAX_PBKDF2_ITERATIONS: u32 = 1_000_000;

pub(super) fn dispatch(operation: &str, args: &[JsValue]) -> JsResult<JsValue> {
    let args = Arguments(args);
    if operation.starts_with("cryptoSubtleEc") {
        return elliptic::dispatch(operation, args);
    }
    if operation.starts_with("cryptoSubtleRsa") {
        return rsa::dispatch(operation, args);
    }
    if operation.starts_with("cryptoSubtleAes") {
        return aes::dispatch(operation, args);
    }
    let result = match operation {
        "cryptoSubtleDigest" => digest(args),
        "cryptoSubtleHmac" => hmac(args),
        "cryptoSubtlePbkdf2" => pbkdf2(args),
        "cryptoSubtleHkdf" => hkdf(args),
        _ => Err(invalid_input()),
    };
    result?.map(JsValue::Bytes).map_err(native_error)
}

fn key_pair((public, private): (Vec<u8>, Vec<u8>)) -> JsValue {
    JsValue::Array(vec![JsValue::Bytes(public), JsValue::Bytes(private)])
}

/// Bytes from the platform provider, or its message.
type NativeResult = Result<Vec<u8>, String>;

fn digest(args: Arguments<'_>) -> JsResult<NativeResult> {
    Ok(cng::hash(args.name(1)?, None, args.bytes(2)?))
}

fn hmac(args: Arguments<'_>) -> JsResult<NativeResult> {
    Ok(cng::hash(
        args.name(1)?,
        Some(args.bytes(2)?),
        args.bytes(3)?,
    ))
}

fn pbkdf2(args: Arguments<'_>) -> JsResult<NativeResult> {
    let length = args.number(5)? as usize;
    let iterations = args.number(4)?;
    if length > MAX_INPUT || iterations > MAX_PBKDF2_ITERATIONS {
        return Err(invalid_input());
    }
    Ok(cng::pbkdf2(
        args.name(1)?,
        args.bytes(2)?,
        args.bytes(3)?,
        iterations,
        length,
    ))
}

fn hkdf(args: Arguments<'_>) -> JsResult<NativeResult> {
    let length = args.number(5)? as usize;
    if length > MAX_INPUT {
        return Err(invalid_input());
    }
    Ok(cng::hkdf(
        args.name(1)?,
        args.bytes(2)?,
        args.bytes(3)?,
        args.bytes(4)?,
        length,
    ))
}

#[cfg(test)]
mod tests;
