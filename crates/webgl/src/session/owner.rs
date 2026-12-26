//! The native owner thread: retires contexts, then runs one operation at a time.
use super::*;

#[derive(Default)]
struct Owner {
    backend: BackendContexts,
    leases: HashMap<u32, Weak<()>>,
}

pub(super) fn run(incoming: mpsc::Receiver<Request>) {
    let mut owner = Owner::default();
    loop {
        let pending = incoming.recv_timeout(Duration::from_millis(10));
        owner.retire();
        let Request { operation, reply } = match pending {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                owner.backend.progress_compilers();
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let batch_ids: HashSet<_> = match &operation {
            Operation::Batch(commands) => commands
                .iter()
                .flat_map(crate::command_batch::contexts)
                .copied()
                .collect(),
            _ => HashSet::new(),
        };
        let (response, orphan) = owner.perform(operation);
        // A timed-out creation/command cannot leave an unowned native context alive.
        if reply.send(response).is_err() {
            for id in orphan.into_iter().chain(batch_ids) {
                owner.remove(id);
            }
        }
    }
}

impl Owner {
    fn remove(&mut self, id: u32) {
        self.backend.remove(id);
        self.leases.remove(&id);
    }

    /// Destroy the contexts given up by name, and those whose realm is gone.
    fn retire(&mut self) {
        let retired = std::mem::take(
            &mut *RETIRED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for id in retired {
            self.remove(id);
        }
        self.leases.retain(|id, lease| {
            let owned = lease.strong_count() != 0;
            if !owned {
                self.backend.remove(*id);
            }
            owned
        });
    }

    /// The reply, and the context that must not outlive a caller who stopped waiting.
    fn perform(&mut self, operation: Operation) -> (Reply, Option<u32>) {
        let backend = &mut self.backend;
        match operation {
            Operation::Create(width, height, options, lease, profiling) => {
                let id = self.create(width, height, &options, lease, profiling);
                (Reply::Created(id), id)
            }
            Operation::Command(id, command, bytes) => {
                let value = backend.execute_owned(id, &command, bytes);
                (Reply::Command(value), Some(id))
            }
            Operation::Poll(id, command) => {
                (Reply::Command(backend.execute(id, &command, None)), None)
            }
            Operation::Batch(commands) => (Reply::Batch(backend.execute_batch(commands)), None),
            Operation::Snapshot(id, straight_alpha) => {
                let bitmap = if straight_alpha {
                    backend.canvas_snapshot(id)
                } else {
                    backend.snapshot(id)
                };
                (Reply::Snapshot(bitmap), Some(id))
            }
            Operation::GpuFrame(id) => (Reply::GpuFrame(backend.gpu_frame(id)), Some(id)),
            Operation::PaintFallback(id) => {
                (Reply::PaintFallback(backend.paint_fallback(id)), Some(id))
            }
            Operation::TaskBoundary(ids) => {
                let (lost, news) = backend.complete_task(&ids);
                for id in &lost {
                    self.leases.remove(id);
                }
                (Reply::TaskBoundary(lost, news), None)
            }
            Operation::ResourceDiagnostics(ids) => {
                let lines = backend.resource_diagnostics(&ids);
                (Reply::ResourceDiagnostics(lines), None)
            }
            Operation::Profiling(ids, enabled) => {
                backend.set_profiling(&ids, enabled);
                (Reply::Profiling, None)
            }
            Operation::Pixels(id, command, bytes) => {
                let pixels = backend.read_pixels_owned(id, &command, bytes);
                (Reply::Pixels(pixels), Some(id))
            }
            #[cfg(test)]
            Operation::NativeTest(probe) => (Reply::NativeTest(run_probe(probe)), None),
        }
    }

    fn create(
        &mut self,
        width: u32,
        height: u32,
        options: &str,
        lease: Weak<()>,
        profiling: bool,
    ) -> Option<u32> {
        if lease.strong_count() == 0 {
            return None;
        }
        let id = self.backend.create(width, height, options)?;
        self.leases.insert(id, lease);
        self.backend.set_profiling(&[id], profiling);
        Some(id)
    }
}

/// The panic message of a failed native test.
#[cfg(test)]
fn run_probe(probe: fn()) -> Option<String> {
    std::panic::catch_unwind(probe).err().map(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).into()))
            .unwrap_or_else(|| "native test panicked".into())
    })
}
