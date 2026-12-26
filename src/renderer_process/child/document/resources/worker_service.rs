//! Browser messages about shared and service workers, for this page or for the workers it hosts.

use super::super::{AdvanceResult, DocumentRuntime};
use crate::renderer_process::child::connection::ChildConnection;
use crate::renderer_protocol::{WORKER_THREAD_TARGET, WorkerServiceUpdate};
use std::time::Instant;

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn deliver_worker_service(
        &mut self,
        update: WorkerServiceUpdate,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        if update.target & WORKER_THREAD_TARGET != 0 {
            self.workers.service(
                update.target,
                update.payload,
                &self.page.source_url,
                connection,
                self.id,
            )?;
            return Ok(None);
        }
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_worker_service(update.target, update.payload))
            .unwrap_or_default();
        self.complete_network_script_outcome(
            outcome,
            true,
            previous_timer_micros,
            started,
            connection,
        )
    }
}
