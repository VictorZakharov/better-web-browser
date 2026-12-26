//! One parsed bridge command; every malformed or missing argument is INVALID_VALUE.
use super::{Result, float_values, gl};

#[derive(Default, serde::Deserialize)]
#[cfg_attr(test, derive(Clone))]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    pub(super) op: String,
    #[serde(default)]
    pub(super) i: Vec<i64>,
    #[serde(default, deserialize_with = "float_values::deserialize")]
    pub(super) f: Vec<f64>,
    #[serde(default)]
    pub(super) text: String,
}

impl Command {
    pub(super) fn u(&self, index: usize) -> Result<u32> {
        self.i
            .get(index)
            .copied()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(gl::INVALID_VALUE)
    }
    pub(super) fn n(&self, index: usize) -> Result<i32> {
        self.i
            .get(index)
            .copied()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or(gl::INVALID_VALUE)
    }
    pub(super) fn float(&self, index: usize) -> Result<f32> {
        self.f
            .get(index)
            .copied()
            .map(|n| n as f32)
            .ok_or(gl::INVALID_VALUE)
    }

    /// `N` consecutive unsigned arguments, starting at `first`.
    #[inline]
    pub(super) fn unsigned<const N: usize>(&self, first: usize) -> Result<[u32; N]> {
        let mut values = [0; N];
        for (offset, value) in values.iter_mut().enumerate() {
            *value = self.u(first + offset)?;
        }
        Ok(values)
    }
    /// `N` consecutive signed arguments, starting at `first`.
    #[inline]
    pub(super) fn signed<const N: usize>(&self, first: usize) -> Result<[i32; N]> {
        let mut values = [0; N];
        for (offset, value) in values.iter_mut().enumerate() {
            *value = self.n(first + offset)?;
        }
        Ok(values)
    }
    /// `N` consecutive GL booleans, starting at `first`.
    #[inline]
    pub(super) fn flags<const N: usize>(&self, first: usize) -> Result<[u8; N]> {
        self.unsigned(first)
            .map(|values| values.map(|value| u8::from(value != 0)))
    }
    /// The first `N` floating-point arguments.
    #[inline]
    pub(super) fn floats<const N: usize>(&self) -> Result<[f32; N]> {
        let mut values = [0.0; N];
        for (index, value) in values.iter_mut().enumerate() {
            *value = self.float(index)?;
        }
        Ok(values)
    }
}
