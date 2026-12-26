//! Transform-feedback objects own indexed capture ranges and lifecycle state.
use super::indexed_uniform_buffers::Binding;
use super::{ApiVersion, Command, Kind, Result, WebGl, gl};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) struct State {
    pub bound: u32,
    pub records: HashMap<u32, Record>,
    pub count: usize,
}
pub(super) struct Record {
    pub bindings: Vec<Binding>,
    pub active: bool,
    pub paused: bool,
    pub program: u32,
    pub ledger: super::transform_capacity::Ledger,
    seen: bool,
}
impl Record {
    fn new(count: usize) -> Self {
        Self {
            bindings: vec![Binding::default(); count],
            active: false,
            paused: false,
            seen: false,
            program: 0,
            ledger: super::transform_capacity::Ledger::default(),
        }
    }
    /// No buffer may receive two captures at once.
    fn captures_apart(&self) -> bool {
        let mut unique = std::collections::HashSet::new();
        self.bindings
            .iter()
            .all(|binding| binding.id == 0 || unique.insert(binding.id))
    }
}
impl State {
    pub(super) fn new(api: ApiVersion) -> std::result::Result<Self, String> {
        let mut count = 0;
        if api == ApiVersion::Two {
            unsafe { gl::GetIntegerv(0x8c8b, &mut count) };
            if !(4..=32).contains(&count) {
                return Err(
                    "ANGLE transform-feedback binding limit is outside admitted bounds".into(),
                );
            }
        }
        Ok(Self {
            bound: 0,
            records: HashMap::from([(0, Record::new(count as usize))]),
            count: count as usize,
        })
    }
    /// The capture state of the bound object.
    pub(super) fn current(&self) -> &Record {
        &self.records[&self.bound]
    }
    pub(super) fn current_mut(&mut self) -> &mut Record {
        self.records
            .get_mut(&self.bound)
            .expect("the bound object has a record")
    }
    pub(super) fn any_active(&self) -> bool {
        self.records.values().any(|record| record.active)
    }
}
impl WebGl {
    pub(super) fn transform_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match c.op.as_str() {
            "createTransformFeedback" => self.create_transform_feedback(),
            "isTransformFeedback" => c.u(0).map(|id| json!(self.is_transform_feedback(id))),
            "bindTransformFeedback" => self.bind_transform_feedback(c),
            "deleteTransformFeedback" => self.delete_transform_feedback(c),
            "beginTransformFeedback" => self.begin_transform_feedback(c),
            "endTransformFeedback" => self.end_transform_feedback(),
            "pauseTransformFeedback" => self.pause_transform_feedback(),
            "resumeTransformFeedback" => self.resume_transform_feedback(),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn transform_entries(&self) -> &super::transform_entries::Entries {
        &self.core.as_ref().unwrap().transform
    }

    fn create_transform_feedback(&mut self) -> Result<Value> {
        let mut native = 0;
        unsafe { (self.transform_entries().gen_objects)(1, &mut native) };
        let id = self.adopt_object(Kind::TransformFeedback, native)?;
        self.transform_feedback
            .records
            .insert(id, Record::new(self.transform_feedback.count));
        Ok(json!(id))
    }

    fn is_transform_feedback(&self, id: u32) -> bool {
        let record = self.transform_feedback.records.get(&id);
        id != 0 && record.is_some_and(|record| record.seen)
    }

    fn bind_transform_feedback(&mut self, c: &Command) -> Result<Value> {
        super::framebuffers::require_target(c, 0x8e22)?;
        let id = c.u(1)?;
        let native = self.objects.name(id, Kind::TransformFeedback)?;
        let record = self.transform_feedback.current();
        if record.active && !record.paused {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.transform_entries().bind)(0x8e22, native) };
        self.driver_result()?;
        self.transform_feedback.bound = id;
        self.transform_feedback.current_mut().seen = true;
        Ok(Value::Null)
    }

    fn delete_transform_feedback(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id == 0 {
            return Ok(Value::Null);
        }
        self.objects.get(id, Kind::TransformFeedback)?;
        if self.transform_feedback.records[&id].active {
            return Err(gl::INVALID_OPERATION);
        }
        if self.transform_feedback.bound == id {
            unsafe { (self.transform_entries().bind)(0x8e22, 0) };
            self.driver_result()?;
            self.transform_feedback.bound = 0;
        }
        self.objects.delete(id, Kind::TransformFeedback)?;
        let record = self.transform_feedback.records.remove(&id).unwrap();
        for binding in record.bindings {
            self.objects.release(binding.id);
        }
        self.driver_reply()
    }

    fn begin_transform_feedback(&mut self, c: &Command) -> Result<Value> {
        let mode = c.u(0)?;
        if ![gl::POINTS, gl::LINES, gl::TRIANGLES].contains(&mode) {
            return Err(gl::INVALID_ENUM);
        }
        if self.transform_feedback.current().active {
            return Err(gl::INVALID_OPERATION);
        }
        self.validate_program()?;
        if !self.transform_feedback.current().captures_apart() {
            return Err(gl::INVALID_OPERATION);
        }
        let ledger = self.new_transform_ledger(mode)?;
        unsafe { (self.transform_entries().begin)(mode) };
        self.driver_result()?;
        self.invalidate_captured_buffers()?;
        self.objects.retain(self.program, Kind::Program)?;
        let record = self.transform_feedback.current_mut();
        record.active = true;
        record.program = self.program;
        record.ledger = ledger;
        Ok(Value::Null)
    }

    /// Capture can overwrite any bound range. Conservatively invalidate
    /// the whole mirror before draws; paused uploads can become valid
    /// again, so resume must invalidate too. No synchronous GPU map here.
    fn invalidate_captured_buffers(&mut self) -> Result<()> {
        for binding in &self.transform_feedback.current().bindings {
            if binding.id != 0 {
                self.index_cache.remove(binding.id);
                self.objects
                    .get_mut(binding.id, Kind::Buffer)?
                    .buffer_mirror_valid = false;
            }
        }
        Ok(())
    }

    fn end_transform_feedback(&mut self) -> Result<Value> {
        if !self.transform_feedback.current().active {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.transform_entries().end)() };
        self.driver_result()?;
        self.objects
            .release(self.transform_feedback.current().program);
        let record = self.transform_feedback.current_mut();
        record.active = false;
        record.paused = false;
        record.program = 0;
        record.ledger = super::transform_capacity::Ledger::default();
        Ok(Value::Null)
    }

    fn pause_transform_feedback(&mut self) -> Result<Value> {
        let record = self.transform_feedback.current();
        if !record.active || record.paused {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.transform_entries().pause)() };
        self.driver_result()?;
        self.transform_feedback.current_mut().paused = true;
        Ok(Value::Null)
    }

    fn resume_transform_feedback(&mut self) -> Result<Value> {
        let record = self.transform_feedback.current();
        if !record.active || !record.paused || record.program != self.program {
            return Err(gl::INVALID_OPERATION);
        }
        unsafe { (self.transform_entries().resume)() };
        self.driver_result()?;
        self.invalidate_captured_buffers()?;
        self.transform_feedback.current_mut().paused = false;
        Ok(Value::Null)
    }
}
