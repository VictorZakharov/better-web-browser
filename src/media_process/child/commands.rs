//! The media worker's command loop after its handshake.

use super::*;
use crate::media_protocol::{GraphPcmFormat, GraphPcmStatus, MediaPlaybackState};
use std::ops::ControlFlow;

/// Playback state drops before the pipes that it reports to.
pub(super) struct Worker {
    stream_audio: audio::graph::GraphAudio,
    graph_audio: audio::graph::GraphAudio,
    live: backend::LiveVideo,
    playback: Playback,
    frame_writer: DecodedFrameWriter<File>,
    data_reader: MediaDataReader<File>,
    writer: MediaFrameWriter<File>,
    reader: MediaFrameReader<File>,
    limits: MediaLimits,
    test_mode: bool,
}

impl Worker {
    pub(super) fn new(
        (reader, writer): (MediaFrameReader<File>, MediaFrameWriter<File>),
        data_reader: MediaDataReader<File>,
        frame_writer: DecodedFrameWriter<File>,
        limits: MediaLimits,
        test_mode: bool,
        silent_audio: bool,
    ) -> Self {
        Self {
            playback: Playback::new(silent_audio),
            live: backend::LiveVideo::default(),
            graph_audio: audio::graph::GraphAudio::new(silent_audio),
            stream_audio: audio::graph::GraphAudio::new(silent_audio),
            frame_writer,
            data_reader,
            writer,
            reader,
            limits,
            test_mode,
        }
    }

    pub(super) fn run(mut self) -> Result<(), String> {
        loop {
            let message = self
                .reader
                .read_browser()
                .map_err(|error| format!("read media command: {error}"))?;
            if self.handle(message)?.is_break() {
                return Ok(());
            }
        }
    }

    fn send(&mut self, message: &WorkerMediaMessage) -> Result<(), String> {
        self.writer
            .send_worker(message)
            .map_err(|error| error.to_string())
    }

    fn send_decode_failure(&mut self, request_id: u64, error: String) -> Result<(), String> {
        self.send(&WorkerMediaMessage::DecodeFailed {
            request_id,
            error: bounded_media_failure(error),
        })
    }

    fn handle(&mut self, message: BrowserMediaMessage) -> Result<ControlFlow<()>, String> {
        match message {
            BrowserMediaMessage::Ping(token) => self.send(&WorkerMediaMessage::Pong(token)),
            BrowserMediaMessage::Shutdown => {
                self.send(&WorkerMediaMessage::ShutdownComplete)?;
                return Ok(ControlFlow::Break(()));
            }
            BrowserMediaMessage::Probe { request_id } => {
                let report = backend::probe(self.limits);
                self.send(&WorkerMediaMessage::Capability { request_id, report })
            }
            BrowserMediaMessage::SetPlayback {
                source_id,
                playing,
                volume_millis,
            } => {
                let state = self
                    .playback
                    .set_playback(source_id, playing, volume_millis);
                self.send_playback_state(state)
            }
            BrowserMediaMessage::PlaybackState { source_id } => {
                let state = self.playback.playback_state(source_id);
                self.send_playback_state(state)
            }
            BrowserMediaMessage::SeekPlayback {
                source_id,
                position_100ns,
            } => {
                let state = self.playback.seek(source_id, position_100ns);
                self.send_playback_state(state)
            }
            BrowserMediaMessage::Test(command) if self.test_mode => {
                testing::handle(command, &mut self.writer, &mut self.frame_writer)
            }
            BrowserMediaMessage::Test(_) => Err("media test command denied".into()),
            BrowserMediaMessage::Hello { .. } => {
                Err("media worker received a duplicate Hello".into())
            }
            message => self.handle_media(message),
        }?;
        Ok(ControlFlow::Continue(()))
    }

    /// Handles the messages that carry or request media data.
    fn handle_media(&mut self, message: BrowserMediaMessage) -> Result<(), String> {
        match message {
            BrowserMediaMessage::DecodeSource { .. } | BrowserMediaMessage::DecodeTracks { .. } => {
                self.decode(message)
            }
            BrowserMediaMessage::AppendTracks { .. } => self.append_tracks(message),
            BrowserMediaMessage::AcknowledgeFrame {
                source_id,
                frame_id,
            } => self
                .playback
                .acknowledge(source_id, frame_id, &mut self.writer),
            BrowserMediaMessage::RequestFrame {
                source_id,
                frame_id,
            } => self.request_frame(source_id, frame_id),
            BrowserMediaMessage::QueueGraphPcm {
                request_id,
                document_id,
                context_id,
                format,
                pcm,
            } => self.queue_graph_pcm(request_id, (document_id, context_id), format, pcm),
            BrowserMediaMessage::CloseGraphPcm {
                request_id,
                document_id,
                context_id,
            } => self.close_graph_pcm(request_id, (document_id, context_id)),
            BrowserMediaMessage::LiveVideo(picture) => live_video::process(
                &mut self.live,
                picture,
                &mut self.data_reader,
                &mut self.frame_writer,
                &mut self.writer,
            ),
            BrowserMediaMessage::CloseLiveVideo { stream_id } => {
                self.live.close(stream_id);
                Ok(())
            }
            _ => unreachable!("control messages are handled first"),
        }
    }

    fn decode(&mut self, message: BrowserMediaMessage) -> Result<(), String> {
        let (request_id, decoded) = match message {
            BrowserMediaMessage::DecodeSource {
                request_id,
                source_id,
                frame_id,
                encoded_length,
            } => (
                request_id,
                self.playback.decode_source(
                    request_id,
                    source_id,
                    frame_id,
                    encoded_length,
                    &mut self.data_reader,
                    &mut self.frame_writer,
                    &mut self.writer,
                    self.limits,
                ),
            ),
            BrowserMediaMessage::DecodeTracks {
                request_id,
                video_source_id,
                audio_source_id,
                frame_id,
                video_length,
                audio_length,
            } => (
                request_id,
                self.playback.decode_tracks(
                    request_id,
                    video_source_id,
                    audio_source_id,
                    frame_id,
                    video_length,
                    audio_length,
                    &mut self.data_reader,
                    &mut self.frame_writer,
                    &mut self.writer,
                    self.limits,
                ),
            ),
            _ => unreachable!("only complete sources are decoded here"),
        };
        match decoded {
            Ok(()) => Ok(()),
            Err(error) => self.send_decode_failure(request_id, error),
        }
    }

    fn append_tracks(&mut self, message: BrowserMediaMessage) -> Result<(), String> {
        let BrowserMediaMessage::AppendTracks {
            request_id,
            source_id,
            video_source_id,
            audio_source_id,
            video_length,
            audio_length,
            retain_from_100ns,
        } = message
        else {
            unreachable!("only appends are handled here");
        };
        self.playback.release_before(retain_from_100ns);
        match self.playback.append_tracks(
            source_id,
            video_source_id,
            audio_source_id,
            video_length,
            audio_length,
            &mut self.data_reader,
            self.limits,
        ) {
            Ok((encoded_bytes, duration_100ns, buffered)) => {
                self.send(&WorkerMediaMessage::Appended {
                    buffered,
                    request_id,
                    source_id,
                    encoded_bytes,
                    duration_100ns,
                })
            }
            Err(error) => self.send_decode_failure(request_id, error),
        }
    }

    fn request_frame(&mut self, source_id: u64, frame_id: u64) -> Result<(), String> {
        self.playback
            .request_frame(
                source_id,
                frame_id,
                &mut self.frame_writer,
                &mut self.writer,
            )
            .inspect_err(|error| {
                let _ = self.writer.send_worker(&WorkerMediaMessage::DecodeFailed {
                    request_id: frame_id,
                    error: bounded_media_failure(error.clone()),
                });
            })
    }

    fn send_playback_state(
        &mut self,
        state: Result<MediaPlaybackState, String>,
    ) -> Result<(), String> {
        self.send(&WorkerMediaMessage::PlaybackState(state?))
    }

    fn graph_voice(&mut self, context_id: u64) -> &mut audio::graph::GraphAudio {
        match context_id {
            STREAM_PCM_CONTEXT => &mut self.stream_audio,
            _ => &mut self.graph_audio,
        }
    }

    fn queue_graph_pcm(
        &mut self,
        request_id: u64,
        (document_id, context_id): (u64, u64),
        format: GraphPcmFormat,
        pcm: Vec<u8>,
    ) -> Result<(), String> {
        let voice = self.graph_voice(context_id);
        // A graph voice failure must not terminate the worker's unrelated decode path.
        let status = voice
            .queue(document_id, context_id, format, pcm)
            .unwrap_or(GraphPcmStatus::Rejected);
        let health = voice.health(document_id, context_id);
        self.send(&WorkerMediaMessage::GraphPcmStatus {
            request_id,
            status,
            health,
        })
    }

    fn close_graph_pcm(
        &mut self,
        request_id: u64,
        (document_id, context_id): (u64, u64),
    ) -> Result<(), String> {
        let status = if self.graph_voice(context_id).close(document_id, context_id) {
            GraphPcmStatus::Accepted
        } else {
            GraphPcmStatus::Rejected
        };
        self.send(&WorkerMediaMessage::GraphPcmStatus {
            request_id,
            status,
            health: Default::default(),
        })
    }
}
