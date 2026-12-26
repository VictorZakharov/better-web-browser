//! Uniform names retain both their owning program and its link generation.
use super::{Command, Kind, Result, WebGl, gl, json};
use serde_json::Value;
use smallvec::SmallVec;

/// What the name of a float or integer uniform setter says about its values.
#[derive(Clone, Copy)]
struct Shape {
    matrix: bool,
    integer: bool,
    /// The setter takes a list, which may assign several array elements.
    list: bool,
    columns: usize,
}

impl Shape {
    fn of(op: &str) -> Result<Self> {
        let matrix = op.starts_with("uniformMatrix");
        let digit = op
            .as_bytes()
            .get(if matrix { 13 } else { 7 })
            .copied()
            .ok_or(gl::INVALID_OPERATION)?;
        let columns = usize::from(digit.checked_sub(b'0').ok_or(gl::INVALID_OPERATION)?);
        if !(1..=4).contains(&columns) {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(Self {
            matrix,
            integer: op.ends_with('i') || op.ends_with("iv"),
            list: op.ends_with('v'),
            columns,
        })
    }

    /// The number of array elements that `values` components assign.
    fn elements(self, values: usize) -> Result<i32> {
        let group = if self.matrix {
            self.columns * self.columns
        } else {
            self.columns
        };
        element_count(values, group, self.list)
    }
}

/// How many values of `group` components were given.
pub(super) fn element_count(values: usize, group: usize, list: bool) -> Result<i32> {
    // WebGL requires at least one complete assigned value, unlike GLES'
    // legal zero-count upload. A null location returned before this check.
    // https://registry.khronos.org/webgl/specs/latest/1.0/#5.14.10
    if values < group || !values.is_multiple_of(group) || (!list && values != group) {
        return Err(gl::INVALID_VALUE);
    }
    i32::try_from(values / group).map_err(|_| gl::INVALID_VALUE)
}

impl WebGl {
    pub(super) fn uniform_command(&mut self, c: &Command) -> Result<Value> {
        if c.op == "getUniformLocation" {
            return self.uniform_location(c);
        }
        let id = c.u(0)?;
        // A null location is a specified no-op, not an invalid program/location error.
        if id == 0 {
            return Ok(Value::Null);
        }
        let location = self.current_uniform(id)?;
        let shape = Shape::of(&c.op)?;
        if shape.integer {
            set_integers(c, location, shape)?;
        } else {
            set_floats(c, location, shape)?;
        }
        self.driver_reply()
    }

    fn uniform_location(&mut self, c: &Command) -> Result<Value> {
        let owner = c.u(0)?;
        let object = self.objects.get(owner, Kind::Program)?;
        let name = super::shader_names::location(&c.text, self.options.api)?;
        super::shader_names::linked(object.native)?;
        if super::shader_names::reserved(&c.text) {
            return Ok(Value::Null);
        }
        let location = unsafe { gl::GetUniformLocation(object.native, name.as_ptr()) };
        let generation = object.generation;
        self.driver_result()?;
        if location < 0 {
            return Ok(Value::Null);
        }
        if let Some(id) = self.objects.uniform(owner, generation, location as u32) {
            return Ok(json!(id));
        }
        let kind = self.uniform_type(owner, name.to_str().map_err(|_| gl::INVALID_VALUE)?)?;
        let id = self.objects.insert_uniform(owner, location as u32, kind)?;
        Ok(json!(id))
    }

    /// The driver location of `id`, if it belongs to the program in use since its last link.
    #[inline]
    pub(super) fn current_uniform(&self, id: u32) -> Result<i32> {
        let uniform = self.objects.uniform_location(id)?;
        let program = self.objects.get(uniform.owner, Kind::Program)?;
        if self.program != uniform.owner || program.generation != uniform.generation {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(uniform.native as i32)
    }
}

fn set_integers(c: &Command, location: i32, shape: Shape) -> Result<()> {
    let values =
        c.i.iter()
            .skip(1)
            .map(|value| i32::try_from(*value).map_err(|_| gl::INVALID_VALUE))
            .collect::<Result<SmallVec<[i32; 4]>>>()?;
    let count = shape.elements(values.len())?;
    // SAFETY: private typed location, generation/current-program checks, and initialized
    // vectors sized to count*components. GLES validates the declared uniform type.
    unsafe {
        match shape.columns {
            1 => gl::Uniform1iv(location, count, values.as_ptr()),
            2 => gl::Uniform2iv(location, count, values.as_ptr()),
            3 => gl::Uniform3iv(location, count, values.as_ptr()),
            _ => gl::Uniform4iv(location, count, values.as_ptr()),
        }
    }
    Ok(())
}

fn set_floats(c: &Command, location: i32, shape: Shape) -> Result<()> {
    let values =
        c.f.iter()
            .map(|value| *value as f32)
            .collect::<SmallVec<[f32; 16]>>();
    let count = shape.elements(values.len())?;
    if shape.matrix {
        return set_matrices(c, location, shape.columns, count, &values);
    }
    // SAFETY: as for the integers.
    unsafe {
        match shape.columns {
            1 => gl::Uniform1fv(location, count, values.as_ptr()),
            2 => gl::Uniform2fv(location, count, values.as_ptr()),
            3 => gl::Uniform3fv(location, count, values.as_ptr()),
            _ => gl::Uniform4fv(location, count, values.as_ptr()),
        }
    }
    Ok(())
}

fn set_matrices(
    c: &Command,
    location: i32,
    columns: usize,
    count: i32,
    values: &[f32],
) -> Result<()> {
    // Transposition does not exist in WebGL.
    if c.u(1)? != 0 {
        return Err(gl::INVALID_VALUE);
    }
    // SAFETY: as for the integers; `values` holds count*columns*columns components.
    unsafe {
        match columns {
            2 => gl::UniformMatrix2fv(location, count, 0, values.as_ptr()),
            3 => gl::UniformMatrix3fv(location, count, 0, values.as_ptr()),
            4 => gl::UniformMatrix4fv(location, count, 0, values.as_ptr()),
            _ => return Err(gl::INVALID_OPERATION),
        }
    }
    Ok(())
}
