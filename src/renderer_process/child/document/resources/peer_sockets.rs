//! Traffic and media of this page's peer-to-peer connections, including those of its frames.

use super::super::reporting::merge_outcome;
use super::super::{AdvanceResult, DocumentRuntime};
use crate::engine::ScriptOutcome;
use crate::engine::script::network::peer_connections::PeerVideoResult;
use crate::renderer_process::child::connection::ChildConnection;
use crate::renderer_protocol::{PeerSocketCommand, PeerSocketUpdate};
use std::time::Instant;

const PEER_VIDEO_POLL_MICROS: u64 = 4_000;

impl DocumentRuntime {
    pub(in crate::renderer_process::child) fn send_peer_socket_commands(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        let Some(runtime) = &mut self.script_runtime else {
            return Ok(());
        };
        for action in runtime.take_peer_socket_actions() {
            connection.send_peer_socket_command(PeerSocketCommand {
                document: self.id,
                connection: action.connection,
                client: action.client,
                operation: action.operation,
            })?;
        }
        self.start_peer_video(connection);
        Ok(())
    }

    fn start_peer_video(&mut self, connection: &mut ChildConnection) {
        let Some(runtime) = &mut self.script_runtime else {
            return;
        };
        for result in connection.start_peer_video(runtime.take_peer_video_jobs()) {
            merge_outcome(
                &mut self.pending_async_outcome,
                runtime.deliver_peer_video(result),
                self.page.dom.document.id(),
            );
        }
    }

    /// While the media process has a picture, somebody has to look for the answer.
    pub(in crate::renderer_process::child::document) fn peer_video_timer_micros(
        &self,
    ) -> Option<u64> {
        let runtime = self.script_runtime.as_ref()?;
        runtime
            .waits_for_peer_video()
            .then_some(PEER_VIDEO_POLL_MICROS)
    }

    pub(in crate::renderer_process::child) fn deliver_peer_video(
        &mut self,
        results: Vec<PeerVideoResult>,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let mut outcome = ScriptOutcome::default();
        if let Some(runtime) = &mut self.script_runtime {
            for result in results {
                merge_outcome(
                    &mut outcome,
                    runtime.deliver_peer_video(result),
                    self.page.dom.document.id(),
                );
            }
        }
        self.present_peer_frames(outcome, previous_timer_micros, started, connection)
    }

    /// Shows and plays what peers sent, after the callbacks behind `outcome`.
    fn present_peer_frames(
        &mut self,
        mut outcome: ScriptOutcome,
        previous_timer_micros: Option<u64>,
        started: Instant,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        let runtime = self.script_runtime.as_mut();
        let frames = runtime
            .map(|runtime| runtime.take_peer_frames(self.id))
            .unwrap_or_default();
        let mut pictures = Vec::new();
        for frame in frames {
            let (presented, picture) = self.present_capture_frame(frame, connection)?;
            merge_outcome(&mut outcome, presented, self.page.dom.document.id());
            pictures.extend(picture);
        }
        let result = self.complete_network_script_outcome(
            outcome,
            false,
            previous_timer_micros,
            started,
            connection,
        )?;
        for picture in pictures {
            self.send_capture_picture(picture, connection)?;
        }
        Ok(result)
    }

    pub(in crate::renderer_process::child) fn deliver_peer_socket_update(
        &mut self,
        update: PeerSocketUpdate,
        connection: &mut ChildConnection,
    ) -> Result<Option<AdvanceResult>, String> {
        let previous_timer_micros = self.next_timer_micros();
        let started = Instant::now();
        let outcome = self
            .script_runtime
            .as_mut()
            .map(|runtime| runtime.deliver_peer_socket_event(update.connection, update.event))
            .unwrap_or_default();
        self.present_peer_frames(outcome, previous_timer_micros, started, connection)
    }
}
