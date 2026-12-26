//! Real sample allocation and resolves, with bounded native query output.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};
pub(super) const SAMPLES: u32 = 0x80a9;
const NUM_COUNTS: u32 = 0x9380;

impl WebGl {
    pub(super) fn multisample_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match c.op.as_str() {
            "getInternalformatParameter" => self.internalformat_parameter(c),
            "renderbufferStorageMultisample" => self.multisample_storage(c),
            "blitFramebuffer" => self.blit_framebuffer(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn internalformat_parameter(&mut self, c: &Command) -> Result<Value> {
        if c.u(0)? != gl::RENDERBUFFER || c.u(2)? != SAMPLES {
            return Err(gl::INVALID_ENUM);
        }
        Ok(json!(self.sample_counts(c.u(1)?)?))
    }

    fn sample_counts(&mut self, format: u32) -> Result<Vec<i32>> {
        // The closed renderability table prevents unknown driver output shapes.
        self.core_renderbuffer_bytes(format)?;
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .internalformat_query;
        let mut count = 0;
        unsafe { function(gl::RENDERBUFFER, format, NUM_COUNTS, 1, &mut count) };
        self.driver_result()?;
        if !(0..=32).contains(&count) {
            return Err(gl::OUT_OF_MEMORY);
        }
        let mut values = vec![0; count as usize];
        if count != 0 {
            unsafe {
                function(
                    gl::RENDERBUFFER,
                    format,
                    SAMPLES,
                    count,
                    values.as_mut_ptr(),
                )
            };
            self.driver_result()?;
        }
        // Sample counts are small positive integers returned in descending order.
        // Keep malformed provider data out of subsequent allocation arithmetic.
        if values.iter().any(|value| !(1..=64).contains(value))
            || values.windows(2).any(|pair| pair[0] <= pair[1])
        {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(values)
    }

    fn multisample_storage(&mut self, c: &Command) -> Result<Value> {
        if c.u(0)? != gl::RENDERBUFFER {
            return Err(gl::INVALID_ENUM);
        }
        self.objects.get(self.renderbuffer, Kind::Renderbuffer)?;
        let (samples, format, [width, height]) = storage_request(c)?;
        let bytes = self.core_renderbuffer_bytes(format)?;
        let native_samples = self.native_sample_count(samples, format)?;
        let allocation = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(bytes))
            .and_then(|n| n.checked_mul(native_samples))
            .ok_or(gl::OUT_OF_MEMORY)?;
        let reservation =
            self.prepare_object_storage(self.renderbuffer, Kind::Renderbuffer, allocation)?;
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .renderbuffer_multisample;
        unsafe { function(gl::RENDERBUFFER, samples, format, width, height) };
        self.driver_result()?;
        self.commit_object_storage(reservation)?;
        self.objects
            .get_mut(self.renderbuffer, Kind::Renderbuffer)?
            .renderbuffer_format = format;
        Ok(Value::Null)
    }

    /// The smallest supported sample count that is not below the requested one.
    fn native_sample_count(&mut self, samples: i32, format: u32) -> Result<usize> {
        if samples == 0 {
            return Ok(1);
        }
        if is_integer(format) {
            return Err(gl::INVALID_OPERATION);
        }
        self.sample_counts(format)?
            .into_iter()
            .rev()
            .find(|value| *value >= samples)
            .map(|value| value as usize)
            .ok_or(gl::INVALID_VALUE)
    }

    fn blit_framebuffer(&mut self, c: &Command) -> Result<Value> {
        let rectangle = blit_rectangle(c)?;
        let [mask, filter] = c.unsigned(8)?;
        check_blit_buffers(mask, filter)?;
        self.validate_framebuffer()?;
        self.validate_read_framebuffer()?;
        let function = self.core.as_ref().ok_or(gl::INVALID_OPERATION)?.blit;
        unsafe {
            function(
                rectangle[0],
                rectangle[1],
                rectangle[2],
                rectangle[3],
                rectangle[4],
                rectangle[5],
                rectangle[6],
                rectangle[7],
                mask,
                filter,
            )
        };
        self.driver_result()?;
        Ok(Value::Null)
    }
}

/// The sample count, format and size of a `renderbufferStorageMultisample`.
fn storage_request(c: &Command) -> Result<(i32, u32, [i32; 2])> {
    let samples = c.n(1)?;
    let format = c.u(2)?;
    let size = c.signed(3)?;
    if samples < 0 || size.iter().any(|extent| !(0..=4096).contains(extent)) {
        return Err(gl::INVALID_VALUE);
    }
    // WebGL2 retains the unsized alias only for zero-sample storage.
    if format != 0x84f9 {
        Ok((samples, format, size))
    } else if samples == 0 {
        Ok((samples, 0x88f0, size))
    } else {
        Err(gl::INVALID_OPERATION)
    }
}

fn is_integer(format: u32) -> bool {
    super::core_texture_formats::storage(format).is_ok_and(|storage| {
        [
            super::core_texture_formats::RED_INTEGER,
            super::core_texture_formats::RG_INTEGER,
            super::core_texture_formats::RGBA_INTEGER,
        ]
        .contains(&storage.base)
    })
}

/// The corners of the source and then the destination.
fn blit_rectangle(c: &Command) -> Result<[i32; 8]> {
    let rectangle: [i32; 8] = c.signed(0)?;
    // WebGL2 §3.7.4 prohibits overflow of a rectangle's GLint extent even
    // when each endpoint individually fits. Compute the difference in i64.
    for (start, end) in [(0, 2), (1, 3), (4, 6), (5, 7)] {
        if (i64::from(rectangle[end]) - i64::from(rectangle[start])).abs() > i64::from(i32::MAX) {
            return Err(gl::INVALID_VALUE);
        }
    }
    Ok(rectangle)
}

fn check_blit_buffers(mask: u32, filter: u32) -> Result<()> {
    if mask & !(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT) != 0 {
        return Err(gl::INVALID_VALUE);
    }
    if ![gl::NEAREST, gl::LINEAR].contains(&filter) {
        return Err(gl::INVALID_ENUM);
    }
    if filter == gl::LINEAR && mask & (gl::DEPTH_BUFFER_BIT | gl::STENCIL_BUFFER_BIT) != 0 {
        return Err(gl::INVALID_OPERATION);
    }
    Ok(())
}
