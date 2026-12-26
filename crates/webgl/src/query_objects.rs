//! Occlusion/primitive counters are native; publication is cached between tasks.
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};
use std::collections::HashMap;

const ANY: u32 = 0x8c2f;
const CONSERVATIVE: u32 = 0x8d6a;
const PRIMITIVES: u32 = 0x8c88;
const CURRENT: u32 = 0x8865;
const RESULT: u32 = 0x8866;
const AVAILABLE: u32 = 0x8867;

#[derive(Default)]
pub(super) struct State {
    records: HashMap<u32, Record>,
    active: [u32; 2],
}
#[derive(Default)]
struct Record {
    target: u32,
    ended: bool,
    available: bool,
    result: u32,
}
impl State {
    /// Whether `active`, the query of a slot, counts for this very target.
    fn is_counting(&self, active: u32, target: u32) -> bool {
        active != 0 && self.records[&active].target == target
    }
}
fn slot(target: u32) -> Result<usize> {
    match target {
        ANY | CONSERVATIVE => Ok(0),
        PRIMITIVES => Ok(1),
        _ => Err(gl::INVALID_ENUM),
    }
}

pub(super) unsafe fn delete_native(name: u32) {
    // SAFETY: compile-time GLES3 symbol, exact pinned Khronos ABI, current owner.
    let pointer = unsafe { mozangle::egl::ffi::GetProcAddress(c"glDeleteQueries".as_ptr()) };
    let function = unsafe {
        std::mem::transmute::<
            mozangle::egl::ffi::types::__eglMustCastToProperFunctionPointerType,
            super::extensions::DeleteArrays,
        >(pointer)
    };
    unsafe { function(1, &name) };
}

impl WebGl {
    pub(super) fn query_object_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match c.op.as_str() {
            "createQuery" => self.create_query(),
            "isQuery" => {
                let record = self.query_objects.records.get(&c.u(0)?);
                // glGenQueries reserves a name; a query object exists after first begin.
                Ok(json!(record.is_some_and(|record| record.target != 0)))
            }
            "beginQuery" => self.begin_query(c),
            "endQuery" => self.end_query(c),
            "getQuery" => self.active_query(c),
            "deleteQuery" => self.delete_query(c),
            _ => self.query_parameter(c),
        }
    }

    fn create_query(&mut self) -> Result<Value> {
        let mut native = 0;
        unsafe { (self.core.as_ref().unwrap().gen_queries)(1, &mut native) };
        let id = self.adopt_object(Kind::Query, native)?;
        self.query_objects.records.insert(id, Record::default());
        Ok(json!(id))
    }

    fn active_query(&self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let active = self.query_objects.active[slot(target)?];
        if c.u(1)? != CURRENT {
            return Err(gl::INVALID_ENUM);
        }
        Ok(if self.query_objects.is_counting(active, target) {
            json!(active)
        } else {
            Value::Null
        })
    }

    fn begin_query(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let slot = slot(target)?;
        let id = c.u(1)?;
        let native = self.objects.get(id, Kind::Query)?.native;
        let owner = self.query_objects.records[&id].target;
        if self.query_objects.active[slot] != 0 || ![0, target].contains(&owner) {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.core.as_ref().unwrap().begin_query)(target, native) };
        self.driver_result()?;
        self.query_objects.records.insert(
            id,
            Record {
                target,
                ..Record::default()
            },
        );
        self.query_objects.active[slot] = id;
        Ok(Value::Null)
    }

    fn end_query(&mut self, c: &Command) -> Result<Value> {
        let target = c.u(0)?;
        let slot = slot(target)?;
        let active = self.query_objects.active[slot];
        if !self.query_objects.is_counting(active, target) {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.core.as_ref().unwrap().end_query)(target) };
        self.driver_result()?;
        self.query_objects.active[slot] = 0;
        self.query_objects.records.get_mut(&active).unwrap().ended = true;
        Ok(Value::Null)
    }

    fn delete_query(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id == 0 {
            return Ok(Value::Null);
        }
        self.objects.get(id, Kind::Query)?;
        if let Some(slot) = self
            .query_objects
            .active
            .iter()
            .position(|&active| active == id)
        {
            let target = self.query_objects.records[&id].target;
            unsafe { (self.core.as_ref().unwrap().end_query)(target) };
            self.driver_result()?;
            self.query_objects.active[slot] = 0;
        }
        self.objects.delete(id, Kind::Query)?;
        self.query_objects.records.remove(&id);
        self.driver_reply()
    }

    fn query_parameter(&self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        self.objects.get(id, Kind::Query)?;
        let record = &self.query_objects.records[&id];
        if !record.ended {
            return Err(gl::INVALID_OPERATION);
        }
        match c.u(1)? {
            RESULT => Ok(json!(record.result)),
            AVAILABLE => Ok(json!(record.available)),
            _ => Err(gl::INVALID_ENUM),
        }
    }

    pub(super) fn publish_query_results(&mut self) -> Result<Value> {
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .query_result;
        for (&id, record) in &mut self.query_objects.records {
            if !record.ended || record.available {
                continue;
            }
            let native = self.objects.get(id, Kind::Query)?.native;
            let mut available = 0;
            unsafe { function(native, AVAILABLE, &mut available) };
            if available != 0 {
                // Querying RESULT can block unless AVAILABLE has become true.
                // Never poll it from an author's same-task busy loop.
                unsafe { function(native, RESULT, &mut record.result) };
                record.available = true;
            }
        }
        self.driver_result()?;
        Ok(Value::Null)
    }
}
