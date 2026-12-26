//! Opaque fences keep native pointers on the owner and publish only between tasks.
use super::session::FenceNews;
use super::sync_entries::{Entries, Handle};
use super::{ApiVersion, Command, MAX_OBJECTS, Result, WebGl, gl};
use serde_json::{Value, json};
use std::collections::HashMap;

const STATUS: u32 = 0x9114;
const SIGNALED: u32 = 0x9119;
const UNSIGNALED: u32 = 0x9118;
const CONDITION: u32 = 0x9117;
const TIMEOUT: u32 = 0x911b;
const WAIT_FAILED: u32 = 0x911d;

#[derive(Default)]
pub(super) struct State {
    records: HashMap<u32, Record>,
    news: FenceNews,
}
struct Record {
    native: Handle,
    status: u32,
}
impl State {
    /// A fence its caller has already named could not be made.
    pub(super) fn refuse(&mut self, name: u32) {
        self.news.refused.push(name);
    }
    pub(super) fn take_news(&mut self) -> FenceNews {
        std::mem::take(&mut self.news)
    }
    pub(super) fn destroy(&mut self, entries: &Entries) {
        // The enclosing WebGl calls this BEFORE destroying its current EGL
        // context. Field drop order must never destroy pointer-valued resources.
        for (_, record) in self.records.drain() {
            unsafe { (entries.delete)(record.native) };
        }
    }
}

impl WebGl {
    pub(super) fn sync_command(&mut self, c: &Command) -> Result<Value> {
        if self.options.api != ApiVersion::Two {
            return Err(gl::INVALID_OPERATION);
        }
        match c.op.as_str() {
            "fenceSync" => self.fence_sync(c),
            "isSync" => {
                let id = c.u(0)?;
                Ok(json!(self.sync_objects.records.contains_key(&id)))
            }
            "deleteSync" => self.delete_sync(c),
            "clientWaitSync" => self.client_wait_sync(c),
            "waitSync" => self.wait_sync(c),
            "getSyncParameter" => self.sync_parameter(c),
            _ => Err(gl::INVALID_OPERATION),
        }
    }

    fn sync_entries(&self) -> &Entries {
        &self.core.as_ref().unwrap().sync
    }

    /// The driver's fence and the status published for the one a command names.
    fn sync_target(&self, c: &Command) -> Result<(Handle, u32)> {
        self.sync_objects
            .records
            .get(&c.u(0)?)
            .map(|record| (record.native, record.status))
            .ok_or(gl::INVALID_OPERATION)
    }

    fn fence_sync(&mut self, c: &Command) -> Result<Value> {
        if c.u(0)? != CONDITION {
            return Err(gl::INVALID_ENUM);
        }
        if c.u(1)? != 0 {
            return Err(gl::INVALID_VALUE);
        }
        if self.sync_objects.records.len() >= MAX_OBJECTS {
            return Err(gl::OUT_OF_MEMORY);
        }
        let id = super::objects::next_browser_name()?;
        let native = unsafe { (self.sync_entries().fence)(CONDITION, 0) };
        self.driver_result()?;
        if native.is_null() {
            return Err(gl::OUT_OF_MEMORY);
        }
        self.sync_objects.records.insert(
            id,
            Record {
                native,
                status: UNSIGNALED,
            },
        );
        Ok(json!(id))
    }

    fn delete_sync(&mut self, c: &Command) -> Result<Value> {
        let id = c.u(0)?;
        if id == 0 {
            return Ok(Value::Null);
        }
        let (native, _) = self.sync_target(c)?;
        unsafe { (self.sync_entries().delete)(native) };
        self.driver_result()?;
        self.sync_objects.records.remove(&id);
        Ok(Value::Null)
    }

    fn client_wait_sync(&mut self, c: &Command) -> Result<Value> {
        let (native, status) = self.sync_target(c)?;
        let flags = c.u(1)?;
        // The admitted maximum is zero; do not block the renderer owner
        // or other contexts behind a user-specified GPU wait.
        if flags & !1 != 0 || c.i.get(2) != Some(&0) {
            return Err(gl::INVALID_OPERATION);
        }
        if status == UNSIGNALED {
            if flags == 1 {
                unsafe { gl::Flush() };
            }
            self.driver_result()?;
            return Ok(json!(TIMEOUT));
        }
        let result = unsafe { (self.sync_entries().client_wait)(native, flags, 0) };
        self.driver_result()?;
        Ok(json!(result))
    }

    fn wait_sync(&mut self, c: &Command) -> Result<Value> {
        let (native, _) = self.sync_target(c)?;
        if c.u(1)? != 0 || c.i.get(2) != Some(&-1) {
            return Err(gl::INVALID_VALUE);
        }
        // TIMEOUT_IGNORED is all 64 bits, never a rounded JS Number.
        unsafe { (self.sync_entries().server_wait)(native, 0, u64::MAX) };
        self.driver_reply()
    }

    fn sync_parameter(&mut self, c: &Command) -> Result<Value> {
        let (native, status) = self.sync_target(c)?;
        let pname = c.u(1)?;
        if ![0x9112, 0x9113, STATUS, 0x9115].contains(&pname) {
            return Err(gl::INVALID_ENUM);
        }
        if pname == STATUS {
            return Ok(json!(status));
        }
        let mut length = 0;
        let mut value = 0;
        unsafe { (self.sync_entries().query)(native, pname, 1, &mut length, &mut value) };
        self.driver_result()?;
        if length != 1 {
            return Err(gl::INVALID_OPERATION);
        }
        Ok(json!(value))
    }

    pub(super) fn publish_sync_results(&mut self) -> Result<()> {
        let function = self
            .core
            .as_ref()
            .ok_or(gl::INVALID_OPERATION)?
            .sync
            .client_wait;
        for (&name, record) in &mut self.sync_objects.records {
            if record.status == SIGNALED {
                continue;
            }
            // A zero-time native wait supplies real completion without blocking.
            // Availability is sampled once at a trusted task boundary, then frozen.
            let result = unsafe { function(record.native, 0, 0) };
            match result {
                0x911a | 0x911c => {
                    record.status = SIGNALED;
                    self.sync_objects.news.signaled.push(name);
                }
                TIMEOUT => {}
                WAIT_FAILED => return Err(gl::INVALID_OPERATION),
                _ => return Err(gl::INVALID_OPERATION),
            }
        }
        self.driver_result()
    }
}
