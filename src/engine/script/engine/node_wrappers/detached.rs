//! Which detached nodes still have a wrapper.
use super::*;
use crate::engine::script::host_state::Sweep;

impl Wrappers {
    /// Looks without `to_local`, which would mark the wrapper and keep it for another cycle.
    fn is_live(&self, id: NodeId) -> bool {
        self.0
            .borrow()
            .get(&id)
            .is_some_and(|wrapper| !wrapper.is_empty())
    }
}

/// Sweeps the document's registry if that is due or forced. Also returns how many nodes remain.
pub(in crate::engine::script::engine) fn sweep(
    context: v8::Local<v8::Context>,
    force: bool,
) -> Option<(Sweep, usize)> {
    let host = host(context)?;
    let wrappers = context.get_slot::<Wrappers>()?;
    let mut host = host.borrow_mut();
    if !force && !host.detached_sweep_due() {
        return None;
    }
    let sweep = host.sweep_detached_trees(|id| wrappers.is_live(id));
    let mut table = wrappers.0.borrow_mut();
    for id in &sweep.dropped {
        table.remove(id);
    }
    Some((sweep, host.nodes.len()))
}
