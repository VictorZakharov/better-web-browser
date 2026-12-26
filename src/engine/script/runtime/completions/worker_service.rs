//! Browser messages about shared and service workers.

use super::*;

impl ScriptRuntime {
    pub fn deliver_worker_service(&mut self, channel: u32, payload: String) -> ScriptOutcome {
        if let Some(child) = self.child_for_fetch(channel) {
            let owner = child.host.borrow().document.id();
            let outcome = child.deliver_worker_service(channel, payload);
            let outcome = self.collect_frame_result(owner, outcome);
            return self.finish_guarded_run(Ok(outcome));
        }
        if !self.initialized {
            return lifecycle_error("the document's initial scripts have not executed");
        }
        let Some(context) = self.context.as_deref_mut() else {
            return inactive_runtime_outcome();
        };
        let host = Rc::clone(&self.host);
        let result = catch_unwind(AssertUnwindSafe(|| {
            host.borrow_mut().begin_task();
            let mut outcome = ScriptOutcome::default();
            let started = Instant::now();
            if let Err(error) =
                super::super::super::workers::deliver_worker_service(context, channel, payload)
            {
                outcome
                    .errors
                    .push(format!("Worker service callback: {error}"));
            }
            super::super::module_lifecycle::drain(context, &host, &mut outcome);
            outcome.record_timing("JavaScript worker service callback", started.elapsed());
            outcome
        }));
        self.finish_guarded_run(result)
    }
}
