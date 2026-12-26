//! What a page gives back before its V8 isolate goes away.
use super::*;

impl Drop for Context {
    /// Releases what each document keeps on its V8 context while the isolate still exists.
    ///
    /// The bindings otherwise do it during disposal, after they have marked the isolate as gone.
    /// A weak reference dropped then frees its record without cancelling V8's callback, and a
    /// final collection that finds the object dead reads the freed record.
    fn drop(&mut self) {
        // Frames share the isolate, so only the last handle may do this.
        if Rc::strong_count(&self.agent) != 1 {
            return;
        }
        let Ok(mut agent) = self.agent.try_borrow_mut() else {
            return;
        };
        agent.retire(|isolate| {
            v8::scope!(let scope, isolate);
            v8::Local::new(scope, &self.context).clear_all_slots();
            self._frames.release_documents(scope);
        });
    }
}

#[cfg(test)]
mod probe {
    use super::*;

    /// Whether V8 still existed when each document's native state was released.
    type Releases = Rc<RefCell<Vec<bool>>>;

    struct Probe {
        isolate: v8::IsolateHandle,
        releases: Releases,
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            // Reports false once the isolate is gone.
            let alive = self.isolate.cancel_terminate_execution();
            self.releases.borrow_mut().push(alive);
        }
    }

    impl Context {
        /// Watches this document and its frames.
        pub(in crate::engine::script) fn watch_teardown(&mut self) -> Releases {
            let releases = Releases::default();
            let mut realms = vec![self.context.clone()];
            realms.extend(self._frames.snapshot().into_iter().map(|realm| realm.1));
            self.agent
                .borrow_mut()
                .run(|isolate| {
                    let handle = isolate.thread_safe_handle();
                    v8::scope!(let scope, isolate);
                    for realm in &realms {
                        v8::Local::new(scope, realm).set_slot(Rc::new(Probe {
                            isolate: handle.clone(),
                            releases: Rc::clone(&releases),
                        }));
                    }
                    Ok(())
                })
                .unwrap();
            releases
        }
    }
}
