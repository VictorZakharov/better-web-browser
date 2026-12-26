//! Document-scoped BroadcastChannel event delivery.

use super::*;
use crate::renderer_protocol::BroadcastDelivery;

impl ChildConnection {
    pub(super) fn deliver_broadcast(&mut self, delivery: BroadcastDelivery) -> Result<(), String> {
        delivery.validate().map_err(|error| error.to_string())?;
        self.deliver_to_document(delivery.document, |runtime, connection| {
            runtime.deliver_broadcast(delivery, connection)
        })
    }
}
