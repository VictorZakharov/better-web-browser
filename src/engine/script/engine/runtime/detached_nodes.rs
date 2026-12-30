//! Lets V8 collect the wrappers of trees that script has let go of.
//! See docs/detached-node-collection.md.
use super::super::node_wrappers;
use super::*;
use crate::engine::script::host_state::Sweep;

const RELEASE_HOOK: &str = "__releaseDetachedTrees";
/// Ask V8 to start marking once this many nodes wait for it.
const NODES_WORTH_COLLECTING: usize = 5_000;
/// Close to the node limit the page waits for a full collection instead of failing.
const COLLECT_NOW: usize = crate::limits::MAX_DOM_NODES / 4 * 3;

impl Context {
    pub(super) fn release_detached_nodes(&mut self) -> JsResult<()> {
        if !self.private_hooks.contains_key(RELEASE_HOOK) {
            return Ok(());
        }
        let Some((sweep, nodes)) = self.sweep_detached_nodes(false)? else {
            return Ok(());
        };
        self.forget_released(&sweep)?;
        if nodes >= COLLECT_NOW {
            self.collect_released_nodes()?;
        } else if sweep.released_nodes >= NODES_WORTH_COLLECTING {
            self.agent.borrow_mut().start_collection()?;
        }
        Ok(())
    }

    fn collect_released_nodes(&mut self) -> JsResult<()> {
        // A weak reference keeps its target until the end of the job that made it.
        self.run_jobs()?;
        self.agent.borrow_mut().release_idle_memory()?;
        if let Some((sweep, _)) = self.sweep_detached_nodes(true)? {
            self.forget_released(&sweep)?;
        }
        Ok(())
    }

    /// Everything that a page near the node limit gets, whatever its size.
    #[cfg(test)]
    pub(in crate::engine::script) fn collect_detached_nodes_now(&mut self) -> JsResult<()> {
        if let Some((sweep, _)) = self.sweep_detached_nodes(true)? {
            self.forget_released(&sweep)?;
        }
        self.collect_released_nodes()
    }

    fn forget_released(&mut self, sweep: &Sweep) -> JsResult<()> {
        if sweep.released.is_empty() && sweep.gone.is_empty() {
            return Ok(());
        }
        let arguments = [&sweep.released, &sweep.gone].map(|text| JsValue::from(text.clone()));
        self.call_private_hook(RELEASE_HOOK, &arguments).map(|_| ())
    }

    /// The sweep, if one is due or forced, and the number of nodes that are left.
    fn sweep_detached_nodes(&mut self, force: bool) -> JsResult<Option<(Sweep, usize)>> {
        let context = self.context.clone();
        self.agent.borrow_mut().run(|isolate| {
            v8::scope!(let scope, isolate);
            let context = v8::Local::new(scope, &context);
            Ok(node_wrappers::sweep(context, force))
        })
    }
}
