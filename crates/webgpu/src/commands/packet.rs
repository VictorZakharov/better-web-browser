//! Checked reads from a little-endian `f64` packet.
//!
//! Doubles represent every WebGPU integer the bindings can produce (sizes are
//! limited to 2^53 - 1 by Web IDL) and need no per-field type tags. `NaN` marks
//! an omitted optional argument.
pub(super) struct Reader<'a> {
    words: std::slice::ChunksExact<'a, u8>,
}

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if !bytes.len().is_multiple_of(8) {
            return Err("command packet is not a sequence of doubles".into());
        }
        Ok(Self {
            words: bytes.chunks_exact(8),
        })
    }

    fn next(&mut self) -> Option<f64> {
        let word = self.words.next()?;
        Some(f64::from_le_bytes(word.try_into().ok()?))
    }

    pub(super) fn operation(&mut self) -> Result<Option<u32>, String> {
        match self.next() {
            None => Ok(None),
            Some(value) => integer(value, f64::from(u32::MAX)).map(|value| Some(value as u32)),
        }
    }

    pub(super) fn number(&mut self) -> Result<f64, String> {
        self.next().ok_or_else(|| "truncated command packet".into())
    }

    pub(super) fn f32(&mut self) -> Result<f32, String> {
        Ok(self.number()? as f32)
    }

    pub(super) fn u32(&mut self) -> Result<u32, String> {
        integer(self.number()?, f64::from(u32::MAX)).map(|value| value as u32)
    }

    pub(super) fn u32s<const N: usize>(&mut self) -> Result<[u32; N], String> {
        self.array(Self::u32)
    }

    /// `N` consecutive arguments of one kind.
    pub(super) fn array<T: Copy + Default, const N: usize>(
        &mut self,
        read: impl Fn(&mut Self) -> Result<T, String>,
    ) -> Result<[T; N], String> {
        let mut values = [T::default(); N];
        for value in &mut values {
            *value = read(self)?;
        }
        Ok(values)
    }

    pub(super) fn i32(&mut self) -> Result<i32, String> {
        let value = self.number()?;
        if value.fract() != 0.0 || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
            return Err("command argument is not a 32-bit integer".into());
        }
        Ok(value as i32)
    }

    pub(super) fn u64(&mut self) -> Result<u64, String> {
        integer(self.number()?, MAX_SAFE_INTEGER)
    }

    pub(super) fn optional_u64(&mut self) -> Result<Option<u64>, String> {
        let value = self.number()?;
        if value.is_nan() {
            return Ok(None);
        }
        integer(value, MAX_SAFE_INTEGER).map(Some)
    }

    pub(super) fn optional_u32(&mut self) -> Result<Option<u32>, String> {
        self.optional_u64()?
            .map(|value| u32::try_from(value).map_err(|error| error.to_string()))
            .transpose()
    }

    /// Count-prefixed lists cannot name more items than the packet holds.
    pub(super) fn count(&mut self) -> Result<usize, String> {
        let count = self.u32()? as usize;
        if count > self.words.len() {
            return Err("command list exceeds its packet".into());
        }
        Ok(count)
    }
}

fn integer(value: f64, max: f64) -> Result<u64, String> {
    if value.fract() != 0.0 || !(0.0..=max).contains(&value) {
        return Err("command argument is not an unsigned integer in range".into());
    }
    Ok(value as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(values: &[f64]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn malformed_numbers_and_lengths_are_rejected() {
        assert!(Reader::new(&[0; 7]).is_err());
        let bytes = packet(&[-1.0, 1.5, 4_294_967_296.0, f64::INFINITY, 9.1e15]);
        let mut reader = Reader::new(&bytes).unwrap();
        assert!(reader.u32().is_err());
        assert!(reader.u32().is_err());
        assert!(reader.u32().is_err());
        assert!(reader.u64().is_err());
        assert!(reader.u64().is_err());
        assert!(reader.u32().is_err(), "truncated");
        assert_eq!(reader.operation(), Ok(None));
    }

    #[test]
    fn lists_cannot_outgrow_the_packet() {
        let bytes = packet(&[3.0, 1.0, 2.0]);
        assert!(Reader::new(&bytes).unwrap().count().is_err());
        let bytes = packet(&[2.0, 1.0, 2.0]);
        assert_eq!(Reader::new(&bytes).unwrap().count(), Ok(2));
    }

    #[test]
    fn omitted_arguments_are_not_zero() {
        let bytes = packet(&[f64::NAN, 0.0]);
        let mut reader = Reader::new(&bytes).unwrap();
        assert_eq!(reader.optional_u64(), Ok(None));
        assert_eq!(reader.optional_u64(), Ok(Some(0)));
    }
}
