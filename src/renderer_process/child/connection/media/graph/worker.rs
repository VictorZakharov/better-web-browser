use super::*;

/// One voice of a graph; any other generation of the same context is stale.
#[derive(Clone, Copy)]
struct GraphStream {
    document_id: u64,
    context_id: u64,
    generation: u64,
}

impl GraphStream {
    fn is_current(self, state: &GraphState) -> bool {
        state.document_id == self.document_id
            && state.context_id == self.context_id
            && state.generation == self.generation
    }
}

struct GraphWorker {
    client: Arc<Mutex<crate::media_process::MediaClient>>,
    state: Arc<Mutex<GraphState>>,
    fault: Arc<Mutex<Option<String>>>,
    active: Option<GraphStream>,
}

pub(super) fn run(
    client: Arc<Mutex<crate::media_process::MediaClient>>,
    receiver: mpsc::Receiver<GraphCommand>,
    state: Arc<Mutex<GraphState>>,
    fault: Arc<Mutex<Option<String>>>,
) {
    let mut worker = GraphWorker {
        client,
        state,
        fault,
        active: None,
    };
    while let Ok(command) = receiver.recv() {
        worker.process(command);
    }
    if let Some(stream) = worker.active {
        worker.close(stream);
    }
}

impl GraphWorker {
    fn process(&mut self, command: GraphCommand) {
        let current = *self.lock_state();
        if let Some(stale) = self.active.filter(|stream| !stream.is_current(&current)) {
            self.close(stale);
            self.active = None;
        }
        // The worker has observed this generation only after a prior graph voice was
        // released. A document may settle close() when its ticket has been observed.
        let mut latest = self.lock_state();
        if latest.generation == current.generation {
            latest.worker_generation_seen = current.generation;
        }
        drop(latest);
        let GraphCommand::Queue {
            document_id,
            context_id,
            generation,
            format,
            pcm,
        } = command
        else {
            return;
        };
        let stream = GraphStream {
            document_id,
            context_id,
            generation,
        };
        if stream.is_current(&current) {
            self.queue(stream, format, pcm);
        }
    }

    fn queue(&mut self, stream: GraphStream, format: GraphPcmFormat, pcm: Vec<u8>) {
        let mut health = GraphPcmHealth::default();
        let result = retry_backpressure(
            || {
                let reply = with_client(&self.client, |client| {
                    client.queue_graph_pcm(
                        stream.document_id,
                        stream.context_id,
                        format,
                        pcm.clone(),
                    )
                })?;
                health = reply.1;
                Ok(reply.0)
            },
            || stream.is_current(&self.lock_state()),
            || std::thread::sleep(Duration::from_millis(10)),
            GRAPH_PCM_STALL_TIMEOUT,
        );
        match result {
            Ok(Some(GraphPcmStatus::Accepted)) => self.accept(stream, format, health),
            Ok(None) => {
                // Invalidation can race a successful IPC response. The worker may
                // have created a voice although the retry loop now sees a stale
                // generation, so close that exact identity before acknowledging it.
                self.close(stream);
            }
            Ok(Some(GraphPcmStatus::Backpressure)) => unreachable!(),
            Ok(Some(GraphPcmStatus::Rejected)) => self.fail(
                stream,
                "graph PCM stream was rejected by the media worker".into(),
            ),
            Err(error) => self.fail(stream, error),
        }
    }

    fn accept(&mut self, stream: GraphStream, format: GraphPcmFormat, health: GraphPcmHealth) {
        let mut latest = self.lock_state();
        let current = stream.is_current(&latest);
        if current {
            latest.worker_accepted_generation = stream.generation;
            latest.health = health;
            latest.health_observed = Instant::now();
            latest.sample_rate = format.sample_rate;
        }
        drop(latest);
        if current {
            self.active = Some(stream);
        } else {
            self.close(stream);
        }
    }

    fn fail(&mut self, stream: GraphStream, error: String) {
        record_fault_if_current(
            &self.state,
            &self.fault,
            stream.document_id,
            stream.context_id,
            stream.generation,
            error,
        );
        // A lost reply may follow successful device admission. Close by identity even
        // when acceptance is unknown; this never affects decoded-media playback.
        self.close(stream);
        self.active = None;
    }

    fn close(&self, stream: GraphStream) {
        let _ = with_client(&self.client, |client| {
            client.close_graph_pcm(stream.document_id, stream.context_id)
        });
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, GraphState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}
