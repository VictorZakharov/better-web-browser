//! Native instanced draws with independent vertex and instance byte-range checks.
use super::{Command, MAX_DRAW_VERTICES, Result, WebGl, buffers::checked_mode, gl};
use serde_json::Value;

struct InstancedDraw {
    mode: u32,
    indexed: bool,
    count: u32,
    instances: u32,
}

impl InstancedDraw {
    #[inline]
    fn parse(c: &Command) -> Result<Self> {
        let mode = checked_mode(c.u(0)?)?;
        let indexed =
            ["drawElementsInstancedANGLE", "drawElementsInstanced"].contains(&c.op.as_str());
        let (count, instances) = if indexed { (1, 4) } else { (2, 3) };
        Ok(Self {
            mode,
            indexed,
            count: c.u(count)?,
            instances: c.u(instances)?,
        })
    }
}

impl WebGl {
    pub(super) fn instanced_command(&mut self, c: &Command) -> Result<Value> {
        if !self.extensions.instancing {
            return Err(gl::INVALID_OPERATION);
        }
        if ["vertexAttribDivisorANGLE", "vertexAttribDivisor"].contains(&c.op.as_str()) {
            return self.set_attribute_divisor(c);
        }
        let draw = InstancedDraw::parse(c)?;
        self.check_instanced_work(&draw)?;
        self.validate_program()?;
        self.validate_framebuffer()?;
        let captured = self.prepare_transform_capture(
            draw.mode,
            draw.indexed,
            std::iter::once((draw.count, draw.instances)),
        )?;
        let drawn = if draw.indexed {
            self.draw_instanced_elements(c, &draw)
        } else {
            self.draw_instanced_arrays(c, &draw)
        };
        if drawn? {
            self.driver_result()?;
            self.record_transform_capture(captured);
        }
        Ok(Value::Null)
    }

    fn set_attribute_divisor(&mut self, c: &Command) -> Result<Value> {
        let [index, divisor] = c.unsigned(0)?;
        if index as usize >= self.attributes.len() {
            return Err(gl::INVALID_VALUE);
        }
        let function = self.extensions.divisor.ok_or(gl::INVALID_OPERATION)?;
        unsafe {
            function(index, divisor);
        }
        self.driver_result()?;
        self.attributes[index as usize].divisor = divisor;
        Ok(Value::Null)
    }

    /// Protect the software rasterizer from multiplicative work even when each
    /// individual buffer access fits. This is the same admitted draw budget as
    /// non-instanced draws, counted across all instances rather than per copy.
    fn check_instanced_work(&self, draw: &InstancedDraw) -> Result<()> {
        let &InstancedDraw {
            mode,
            count,
            instances,
            ..
        } = draw;
        if count > MAX_DRAW_VERTICES
            || instances > MAX_DRAW_VERTICES
            || count
                .checked_mul(instances)
                .is_none_or(|work| work > MAX_DRAW_VERTICES)
        {
            if mode == gl::POINTS {
                self.validate_transform_point_capacity(count, instances)?;
            }
            return Err(gl::INVALID_VALUE);
        }
        Ok(())
    }

    /// Whether anything was drawn; an empty draw never reaches the driver.
    fn draw_instanced_elements(&mut self, c: &Command, draw: &InstancedDraw) -> Result<bool> {
        let &InstancedDraw {
            mode,
            count,
            instances,
            ..
        } = draw;
        let kind = c.u(2)?;
        let offset = c.u(3)? as usize;
        let size = self.index_size(kind)?;
        if !offset.is_multiple_of(size) {
            return Err(gl::INVALID_OPERATION);
        }
        if count == 0 || instances == 0 {
            return Ok(false);
        }
        let maximum = self.maximum_index(count as usize, size, offset)?;
        if let Some(maximum) = maximum {
            self.validate_instance_attributes(maximum, instances, true)?;
        }
        self.extensions.elements.ok_or(gl::INVALID_OPERATION)?;
        let _sampling = self.sampling_guard()?;
        self.native_draw_elements(mode, count as i32, kind, offset, Some(instances as i32));
        Ok(true)
    }

    fn draw_instanced_arrays(&mut self, c: &Command, draw: &InstancedDraw) -> Result<bool> {
        let &InstancedDraw {
            mode,
            count,
            instances,
            ..
        } = draw;
        let first = c.u(1)?;
        let end = first
            .checked_add(count)
            .filter(|end| first <= i32::MAX as u32 && *end <= i32::MAX as u32 + 1)
            .ok_or(gl::INVALID_VALUE)?;
        if count == 0 || instances == 0 {
            return Ok(false);
        }
        self.validate_instance_attributes(end - 1, instances, true)?;
        self.extensions.arrays.ok_or(gl::INVALID_OPERATION)?;
        let _sampling = self.sampling_guard()?;
        self.native_draw_arrays(mode, first as i32, count as i32, Some(instances as i32));
        Ok(true)
    }
}
