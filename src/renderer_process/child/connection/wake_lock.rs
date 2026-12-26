use super::*;
use crate::renderer_protocol::WakeLockUpdate;

impl ChildConnection {
    pub(super) fn deliver_wake_lock_update(
        &mut self,
        update: WakeLockUpdate,
    ) -> Result<(), String> {
        let update = update.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(update.document, |runtime, connection| {
            runtime.apply_wake_lock_update(update, connection)
        })
    }
}
