//! The network of peer-to-peer connections. A renderer has none, so it asks for sockets here and
//! hands over finished datagrams. An address gets nothing but connection checks until it has
//! answered one, so a page cannot direct traffic at a host that did not agree to it.
//!
//! https://www.rfc-editor.org/rfc/rfc8827#section-6.2

mod guard;
mod interfaces;
mod mdns;
mod registry;
mod socket;
#[cfg(test)]
mod tests;

pub(super) use registry::PeerSockets;

use super::app_state::BrowserState;
use super::tabs::TabId;
use better_web_browser::renderer_protocol::PeerSocketCommand;
use registry::Policy;

impl BrowserState {
    pub(super) fn handle_peer_socket_command(&mut self, id: TabId, command: PeerSocketCommand) {
        if command.validate().is_err() {
            return;
        }
        let Some((owner, sink, sockets)) = self.tabs.get_mut(id).and_then(|tab| {
            if !tab.navigation.owns_document(command.document) {
                return None;
            }
            let owner = tab
                .renderer_fetches
                .resolve_client(command.document, &tab.reader_url, command.client)
                .ok()?;
            let sink = tab
                .renderer_session
                .as_ref()?
                .peer_socket_sink(command.document);
            Some((owner, sink, tab.peer_sockets.clone()))
        }) else {
            return;
        };
        let policy = Policy {
            // Hidden automation must neither reach the network nor ask the firewall.
            loopback: self.benchmark.is_some(),
            // A page that may see and hear the user already knows more than an address.
            hide_addresses: !self.app.capture.borrow().is_capturing(id, &owner.origin),
        };
        sockets.command(command, policy, sink);
    }
}
