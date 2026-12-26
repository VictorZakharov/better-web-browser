//! Small explicit primitive codec shared by typed renderer payloads.

use super::{DocumentId, ProtocolError};
use crate::fetch::RequestClient;

pub(super) struct WireWriter {
    bytes: Vec<u8>,
    /// For a writer that only measures (`counting`), the length of what it was given.
    counted: Option<usize>,
}

impl WireWriter {
    pub(super) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            counted: None,
        }
    }

    /// A writer that keeps nothing but the length of the payload it is given, to size a payload
    /// without building it.
    pub(super) fn counting() -> Self {
        Self {
            bytes: Vec::new(),
            counted: Some(0),
        }
    }

    pub(super) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    pub(super) fn len(&self) -> usize {
        self.counted.unwrap_or(self.bytes.len())
    }

    fn put(&mut self, value: &[u8]) {
        match &mut self.counted {
            Some(length) => *length += value.len(),
            None => self.bytes.extend_from_slice(value),
        }
    }

    pub(super) fn u8(&mut self, value: u8) {
        self.put(&[value]);
    }

    pub(super) fn bool(&mut self, value: bool) {
        self.u8(value.into());
    }

    pub(super) fn u16(&mut self, value: u16) {
        self.put(&value.to_le_bytes());
    }

    pub(super) fn u32(&mut self, value: u32) {
        self.put(&value.to_le_bytes());
    }

    pub(super) fn i32(&mut self, value: i32) {
        self.u32(value as u32);
    }

    pub(super) fn u64(&mut self, value: u64) {
        self.put(&value.to_le_bytes());
    }

    pub(super) fn u128(&mut self, value: u128) {
        self.put(&value.to_le_bytes());
    }

    pub(super) fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    pub(super) fn string(&mut self, value: &str) -> Result<(), ProtocolError> {
        let length = u32::try_from(value.len())
            .map_err(|_| ProtocolError::InvalidPayload("wire string length"))?;
        self.u32(length);
        self.put(value.as_bytes());
        Ok(())
    }

    pub(super) fn bytes(&mut self, value: &[u8]) -> Result<(), ProtocolError> {
        let length = u32::try_from(value.len())
            .map_err(|_| ProtocolError::InvalidPayload("wire byte length"))?;
        self.u32(length);
        self.put(value);
        Ok(())
    }

    /// A presence flag and then the value, if there is one.
    pub(super) fn optional<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.bool(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }

    pub(super) fn storage_string(
        &mut self,
        value: &crate::storage::StorageString,
    ) -> Result<(), ProtocolError> {
        self.u32(
            u32::try_from(value.units().len() * 2)
                .map_err(|_| ProtocolError::InvalidPayload("storage string length"))?,
        );
        for unit in value.units() {
            self.u16(*unit);
        }
        Ok(())
    }
}

pub(super) struct WireReader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> WireReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    pub(super) fn finish(self) -> Result<(), ProtocolError> {
        (self.cursor == self.bytes.len())
            .then_some(())
            .ok_or(ProtocolError::InvalidPayload("trailing wire bytes"))
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], ProtocolError> {
        let end = self
            .cursor
            .checked_add(length)
            .ok_or(ProtocolError::InvalidPayload("wire length overflow"))?;
        let value = self
            .bytes
            .get(self.cursor..end)
            .ok_or(ProtocolError::InvalidPayload("truncated wire value"))?;
        self.cursor = end;
        Ok(value)
    }

    pub(super) fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn bool(&mut self) -> Result<bool, ProtocolError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProtocolError::InvalidPayload("wire boolean")),
        }
    }

    pub(super) fn u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    pub(super) fn u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub(super) fn i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(self.u32()? as i32)
    }

    pub(super) fn u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    pub(super) fn u128(&mut self) -> Result<u128, ProtocolError> {
        Ok(u128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }

    pub(super) fn f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub(super) fn string(&mut self, maximum: usize) -> Result<String, ProtocolError> {
        let length = self.u32()? as usize;
        if length > maximum {
            return Err(ProtocolError::InvalidPayload("wire string budget"));
        }
        String::from_utf8(self.take(length)?.to_vec()).map_err(|_| ProtocolError::InvalidUtf8)
    }

    pub(super) fn bytes(&mut self, maximum: usize) -> Result<Vec<u8>, ProtocolError> {
        let length = self.u32()? as usize;
        if length > maximum {
            return Err(ProtocolError::InvalidPayload("wire byte budget"));
        }
        Ok(self.take(length)?.to_vec())
    }

    /// Several values of one kind, in wire order.
    pub(super) fn array<T: Default, const N: usize>(
        &mut self,
        read: impl Fn(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<[T; N], ProtocolError> {
        let mut values = std::array::from_fn(|_| T::default());
        for value in &mut values {
            *value = read(self)?;
        }
        Ok(values)
    }

    /// A value behind a presence flag.
    pub(super) fn optional<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<Option<T>, ProtocolError> {
        self.bool()?.then(|| read(self)).transpose()
    }

    /// An element count, checked before anything is allocated for it.
    pub(super) fn count(
        &mut self,
        maximum: usize,
        field: &'static str,
    ) -> Result<usize, ProtocolError> {
        let value = self.u32()? as usize;
        (value <= maximum)
            .then_some(value)
            .ok_or(ProtocolError::InvalidPayload(field))
    }

    /// `count` elements; the caller has bounded `count`.
    pub(super) fn list<T>(
        &mut self,
        count: usize,
        read: impl Fn(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<Vec<T>, ProtocolError> {
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(read(self)?);
        }
        Ok(values)
    }

    pub(super) fn nonzero(&mut self, field: &'static str) -> Result<u64, ProtocolError> {
        let value = self.u64()?;
        (value != 0)
            .then_some(value)
            .ok_or(ProtocolError::InvalidPayload(field))
    }

    pub(super) fn document(&mut self) -> Result<DocumentId, ProtocolError> {
        DocumentId::new(self.u64()?)
    }

    pub(super) fn client(&mut self) -> Result<RequestClient, ProtocolError> {
        Ok(RequestClient {
            id: self.u64()?,
            opaque: self.bool()?,
        })
    }

    pub(super) fn storage_string(
        &mut self,
        maximum: usize,
    ) -> Result<crate::storage::StorageString, ProtocolError> {
        let length = self.u32()? as usize;
        if length > maximum.saturating_mul(2) || !length.is_multiple_of(2) {
            return Err(ProtocolError::InvalidPayload(
                "storage string budget or encoding",
            ));
        }
        let units = self
            .take(length)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        Ok(crate::storage::StorageString::from_units(units))
    }
}

/// Adds one decoded or encoded element to a payload-wide total.
pub(super) fn charge(
    total: &mut usize,
    amount: usize,
    maximum: usize,
    field: &'static str,
) -> Result<(), ProtocolError> {
    *total = total
        .checked_add(amount)
        .filter(|total| *total <= maximum)
        .ok_or(ProtocolError::InvalidPayload(field))?;
    Ok(())
}
