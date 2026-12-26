//! The network of peer-to-peer connections, for a page and its frames.

use super::*;
use crate::engine::script::network::peer_connections::{
    PeerConnections, PeerSocketAction, PeerVideoJob, PeerVideoResult,
};
use crate::fetch::RequestClient;
use crate::renderer_protocol::{DocumentId, MediaCaptureFrame, PeerSocketEvent};

impl ScriptRuntime {
    fn peer_hosts(&self) -> impl Iterator<Item = &Rc<RefCell<HostState>>> {
        let children = self.frames.iter().flat_map(|frames| frames.hosts());
        std::iter::once(&self.host).chain(children)
    }

    pub(crate) fn has_peer_socket_actions(&self) -> bool {
        self.peer_hosts()
            .any(|host| host.borrow().peer_connections.has_outgoing())
    }

    /// What the connections want from the network since the last call.
    pub(crate) fn take_peer_socket_actions(&mut self) -> Vec<PeerSocketAction> {
        self.peer_hosts()
            .flat_map(|host| host.borrow_mut().peer_connections.take_outgoing())
            .collect()
    }

    pub(crate) fn deliver_peer_socket_event(
        &mut self,
        connection: u32,
        event: PeerSocketEvent,
    ) -> ScriptOutcome {
        if let Some(child) = self.child_for_fetch(connection) {
            let owner = child.host.borrow().document.id();
            let outcome = child.deliver_peer_socket_event(connection, event);
            let outcome = self.collect_frame_result(owner, outcome);
            return self.finish_guarded_run(Ok(outcome));
        }
        self.report_peers(|peers, client| {
            let report = peers.deliver(connection, client, event);
            report
                .map(|report| (connection, report))
                .into_iter()
                .collect()
        })
    }

    /// Whether a picture of a connection is with the media process.
    pub(crate) fn waits_for_peer_video(&self) -> bool {
        self.peer_hosts()
            .any(|host| host.borrow().peer_connections.waits_for_video())
    }

    pub(crate) fn take_peer_video_jobs(&mut self) -> Vec<PeerVideoJob> {
        self.peer_hosts()
            .flat_map(|host| host.borrow_mut().peer_connections.take_video_jobs())
            .collect()
    }

    /// What the connections of this page and its frames received.
    pub(crate) fn take_peer_frames(&mut self, document: DocumentId) -> Vec<MediaCaptureFrame> {
        self.peer_hosts()
            .flat_map(|host| host.borrow_mut().peer_connections.take_frames(document))
            .collect()
    }

    pub(crate) fn deliver_peer_video(&mut self, result: PeerVideoResult) -> ScriptOutcome {
        if let Some(child) = self.child_for_fetch(result.end.0) {
            let owner = child.host.borrow().document.id();
            let outcome = child.deliver_peer_video(result);
            let outcome = self.collect_frame_result(owner, outcome);
            return self.finish_guarded_run(Ok(outcome));
        }
        self.report_peers(|peers, client| peers.finish_video(client, result).into_iter().collect())
    }

    /// Sends a frame of a local or received track to the peers that should get it.
    pub(crate) fn offer_peer_frame(&mut self, frame: &MediaCaptureFrame) -> ScriptOutcome {
        self.report_peers(|peers, client| peers.offer(client, frame))
    }

    /// How loud the elements of the page play a track. Without a gesture of the user nothing is
    /// heard, except on a page that may already listen itself.
    pub(crate) fn stream_audio_gain(&self, track: u64) -> f32 {
        let host = self.host.borrow();
        if host.audio_activated || host.capture_granted {
            host.capture.gain(track)
        } else {
            0.0
        }
    }

    /// Tells script what `work` changed. Each report is for the connection before it.
    fn report_peers(
        &mut self,
        work: impl FnOnce(&mut PeerConnections, RequestClient) -> Vec<(u32, JsValue)>,
    ) -> ScriptOutcome {
        if !self.initialized {
            return ScriptOutcome::default();
        }
        let Some(context) = self.context.as_deref_mut() else {
            return inactive_runtime_outcome();
        };
        let host = Rc::clone(&self.host);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let started = Instant::now();
            let mut outcome = ScriptOutcome::default();
            let reports = {
                let mut host = host.borrow_mut();
                let client = host.fetch_client;
                work(&mut host.peer_connections, client)
            };
            if reports.is_empty() {
                return outcome;
            }
            host.borrow_mut().begin_task();
            for (connection, report) in reports {
                let arguments = [JsValue::from(connection), report];
                let called = context
                    .call_global("__receivePeerConnection", &arguments)
                    .and_then(|_| context.run_jobs());
                if let Err(error) = called {
                    outcome
                        .errors
                        .push(format!("Peer connection callback: {error}"));
                }
            }
            super::super::module_lifecycle::drain(context, &host, &mut outcome);
            outcome.record_timing("JavaScript peer connection callback", started.elapsed());
            outcome
        }));
        self.finish_guarded_run(result)
    }
}
