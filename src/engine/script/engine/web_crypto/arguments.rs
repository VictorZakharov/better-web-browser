//! Typed and bounded access to the arguments of a Web Crypto host call.

use super::{JsNativeError, JsResult, JsValue, MAX_INPUT};

#[derive(Clone, Copy)]
pub(super) struct Arguments<'a>(pub(super) &'a [JsValue]);

impl<'a> Arguments<'a> {
    pub(super) fn bytes(self, at: usize) -> JsResult<&'a [u8]> {
        let value = self
            .0
            .get(at)
            .and_then(JsValue::as_bytes)
            .ok_or_else(invalid_input)?;
        if value.len() > MAX_INPUT {
            return Err(invalid_input());
        }
        Ok(value)
    }

    pub(super) fn name(self, at: usize) -> JsResult<&'a str> {
        match self.0.get(at) {
            Some(JsValue::String(value)) => Ok(value.as_str()),
            _ => Err(invalid_input()),
        }
    }

    pub(super) fn number(self, at: usize) -> JsResult<u32> {
        let value = self
            .0
            .get(at)
            .and_then(JsValue::as_number)
            .ok_or_else(invalid_input)?;
        if !value.is_finite() || value.fract() != 0.0 || !(0.0..=u32::MAX as f64).contains(&value) {
            return Err(invalid_input());
        }
        Ok(value as u32)
    }

    pub(super) fn boolean(self, at: usize) -> JsResult<bool> {
        match self.0.get(at) {
            Some(JsValue::Boolean(value)) => Ok(*value),
            _ => Err(invalid_input()),
        }
    }
}

pub(super) fn invalid_input() -> super::super::value::JsError {
    JsNativeError::typ()
        .with_message("invalid Web Crypto host input")
        .into()
}

/// The error that script sees when the platform provider refuses an operation.
pub(super) fn native_error(message: String) -> super::super::value::JsError {
    JsNativeError::error().with_message(message).into()
}
