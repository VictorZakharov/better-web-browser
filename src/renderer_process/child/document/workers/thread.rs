//! One dedicated worker's asynchronous message, timer, and Fetch event loop.
use super::*;

/// A page can keep dozens of workers waiting for their next job. After this long without one, a
/// worker returns its garbage and compiler memory once.
const IDLE_RELEASE_DELAY: Duration = Duration::from_secs(1);

/// Runs the worker and reports its end even if its thread panics, so that the page never waits
/// for a worker that no longer exists.
pub(super) fn run_worker(config: WorkerConfig) {
    let (id, events, service) = (config.id, config.events.clone(), config.service.clone());
    let run = std::panic::AssertUnwindSafe(|| run_worker_loop(config));
    if std::panic::catch_unwind(run).is_err() {
        if let Some(service) = service {
            service.send_ended(Some("the worker's thread stopped unexpectedly"));
        }
        let _ = events.send(failed_event(
            id,
            "worker thread stopped unexpectedly".into(),
        ));
    }
}

fn run_worker_loop(config: WorkerConfig) {
    let Some(mut runtime) = start_runtime(&config) else {
        return;
    };
    serve_commands(&config, &mut runtime);
    runtime.cancel();
}

struct EntryScript {
    url: String,
    /// The URL that the worker's requests come from. A `blob:` worker uses its creator's.
    client_url: String,
    policy: Arc<crate::fetch::csp::PolicyContainer>,
    source: String,
}

fn load_entry_script(
    config: &WorkerConfig,
    source_request: &WorkerSourceRequest,
) -> Result<EntryScript, String> {
    if let Some(script) = &config.local_script {
        return Ok(EntryScript {
            url: config.url.clone(),
            client_url: config.document_url.clone(),
            policy: script.policy.clone(),
            source: script.source.clone(),
        });
    }
    let response = worker_source_request(source_request, &config.url, config.kind, true)
        .map_err(|error| error.to_string())?;
    if !response.is_success() {
        return Err(format!("entry script returned HTTP {}", response.status));
    }
    validate_script_response(&response, config.kind).map_err(|error| error.to_string())?;
    // External Worker globals use the entry response's policy, not the
    // creator document's policy. The creator still gates this entry request
    // through worker-src in the browser network process.
    let url = response
        .url_list
        .last()
        .map_or(config.url.as_str(), |url| url.as_str());
    let policy = crate::fetch::csp::PolicyContainer::from_headers(url, &response.headers)
        .map_err(|error| error.to_string())?;
    Ok(EntryScript {
        url: url.to_string(),
        client_url: url.to_string(),
        policy: Arc::new(policy),
        source: crate::winhttp::decode_text(response.body.as_bytes(), response.content_type()),
    })
}

fn import_loader(
    source_request: WorkerSourceRequest,
    import_policy: Arc<crate::fetch::csp::PolicyContainer>,
) -> Arc<WorkerSourceLoader> {
    Arc::new(move |url, kind| {
        import_policy
            .check_request_with_script(
                crate::fetch::RequestDestination::Script,
                url,
                0,
                Some(&crate::fetch::csp::ScriptSource {
                    nonce: None,
                    parser_inserted: false,
                }),
            )
            .map_err(|error| error.to_string())?;
        let response = worker_source_request(&source_request, url, kind, false)
            .map_err(|error| error.to_string())?;
        if !response.is_success() {
            return Err(format!("server returned HTTP {}", response.status));
        }
        validate_script_response(&response, kind).map_err(|error| error.to_string())?;
        Ok(crate::winhttp::decode_text(
            response.body.as_bytes(),
            response.content_type(),
        ))
    })
}

/// Loads the entry script and runs it. Reports why when the worker cannot go on after it.
fn start_runtime(config: &WorkerConfig) -> Option<WorkerRuntime> {
    let mut source_request = WorkerSourceRequest {
        network: config.network.clone(),
        cancelled: config.cancelled.clone(),
        base_url: config.document_url.clone(),
        credentials: config.credentials,
        creator_client: config.client,
        worker_client: config.worker_client,
        service: config.service.clone(),
    };
    let entry = match load_entry_script(config, &source_request) {
        Ok(entry) => entry,
        Err(error) => {
            emit_error(config, error);
            return None;
        }
    };
    source_request.base_url.clone_from(&entry.client_url);
    let (runtime, initial) = WorkerRuntime::start_with_execution_control(
        &entry.url,
        &entry.source,
        &config.name,
        config.kind,
        import_loader(source_request, entry.policy.clone()),
        WorkerExecutionPolicy {
            policy: entry.policy,
            client_url: Some(entry.client_url),
            creator_secure_context: config.creator_secure_context,
            cancellation: config.execution.clone(),
            service_info: config
                .service
                .as_ref()
                .map(|service| service.info.clone())
                .unwrap_or_default(),
        },
    );
    let Some(mut runtime) = runtime else {
        emit(config, initial);
        return None;
    };
    runtime.set_execution_diagnostics(config.execution_diagnostics);
    if drive_worker_outcome(config, initial) {
        return None;
    }
    Some(runtime)
}

fn serve_commands(config: &WorkerConfig, runtime: &mut WorkerRuntime) {
    let mut starting = config.service.is_some();
    let mut last_tick = Instant::now();
    let mut idle_since = Some(Instant::now());
    loop {
        if starting && !runtime.is_starting() {
            starting = false;
            config.report_started();
        }
        let timeout = runtime
            .next_timer_delay()
            .unwrap_or(Duration::from_millis(100))
            .min(Duration::from_millis(100));
        let (command, _charged_command) = match config.commands.recv_timeout(timeout) {
            Ok(mut queued) => (Ok(queued.take()), Some(queued)),
            Err(error) => (Err(error), None),
        };
        if config.cancelled.load(Ordering::Acquire) {
            break;
        }
        if command.is_ok() {
            idle_since = Some(Instant::now());
        } else {
            release_when_idle(&mut idle_since, runtime);
        }
        let elapsed = last_tick.elapsed();
        last_tick = Instant::now();
        let timed = runtime.advance_time(elapsed, 64);
        if drive_worker_outcome(config, timed) {
            break;
        }
        if !handle_command(config, runtime, command) {
            break;
        }
    }
}

fn release_when_idle(idle_since: &mut Option<Instant>, runtime: &mut WorkerRuntime) {
    if idle_since.is_some_and(|since| since.elapsed() >= IDLE_RELEASE_DELAY)
        && runtime
            .next_timer_delay()
            .is_none_or(|delay| delay >= IDLE_RELEASE_DELAY)
    {
        *idle_since = None;
        runtime.release_idle_memory();
    }
}

/// Returns whether the worker goes on.
fn handle_command(
    config: &WorkerConfig,
    runtime: &mut WorkerRuntime,
    command: Result<WorkerCommand, mpsc::RecvTimeoutError>,
) -> bool {
    let outcome = match command {
        Ok(WorkerCommand::Fetch { id, event }) => runtime.deliver_fetch_event(id, event),
        Ok(WorkerCommand::Database { id, payload }) => runtime.deliver_database_event(id, payload),
        Ok(WorkerCommand::Service(payload)) => runtime.dispatch_service_message(payload),
        Ok(WorkerCommand::WebSocket(event)) => runtime.deliver_websocket_event(event),
        Ok(WorkerCommand::Message(serialized)) => runtime.dispatch_packet(serialized),
        Ok(WorkerCommand::PortMessage {
            endpoint,
            serialized,
        }) => runtime.dispatch_port_message(endpoint, &serialized),
        Ok(WorkerCommand::PortClose(endpoint)) => runtime.dispatch_port_close(endpoint),
        Ok(WorkerCommand::Terminate) | Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        Err(mpsc::RecvTimeoutError::Timeout) => return true,
    };
    !drive_worker_outcome(config, outcome)
}

fn drive_worker_outcome(config: &WorkerConfig, outcome: WorkerRuntimeOutcome) -> bool {
    let closed = config.ends_with(&outcome);
    emit(config, outcome);
    closed
}

fn emit(config: &WorkerConfig, mut outcome: WorkerRuntimeOutcome) {
    if config.cancelled.load(Ordering::Acquire) {
        return;
    }
    if let Some(service) = &config.service {
        service.send(std::mem::take(&mut outcome.service_messages));
    }
    let closed = config.ends_with(&outcome);
    for action in &mut outcome.fetch_actions {
        if let ScriptFetchAction::Start { request, .. } = action {
            request.client = config.worker_client;
        }
    }
    for action in &mut outcome.database_actions {
        action.client = config.worker_client;
    }
    for action in &mut outcome.websocket_actions {
        action.client = config.worker_client;
    }
    let messages = outcome
        .messages
        .into_iter()
        .map(Ok)
        .chain(outcome.errors.iter().cloned().map(Err))
        .collect();
    if closed {
        config.report_ended(outcome.errors.first());
    }
    let work = !outcome.fetch_actions.is_empty()
        || !outcome.database_actions.is_empty()
        || !outcome.websocket_actions.is_empty()
        || closed;
    let event = WorkerEvent {
        id: config.id,
        fetch_actions: outcome.fetch_actions,
        database_actions: outcome.database_actions,
        websocket_actions: outcome.websocket_actions,
        messages,
        port_events: outcome.port_events,
        console: outcome.console,
        closed,
        errors: outcome.errors,
        diagnostics: outcome.diagnostics,
    };
    if event.is_empty() {
        return;
    }
    if config.events.send(event).is_ok() {
        config.answered.notify();
        if work {
            config.wake_host();
        }
    }
}

fn emit_error(config: &WorkerConfig, error: String) {
    if config.cancelled.load(Ordering::Acquire) {
        return;
    }
    config.report_ended(Some(&error));
    let _ = config.events.send(failed_event(config.id, error));
    config.answered.notify();
    config.wake_host();
}

fn failed_event(id: u32, error: String) -> WorkerEvent {
    WorkerEvent {
        id,
        fetch_actions: Vec::new(),
        database_actions: Vec::new(),
        websocket_actions: Vec::new(),
        messages: vec![Err(error.clone())],
        port_events: Vec::new(),
        console: Vec::new(),
        errors: vec![error],
        diagnostics: Vec::new(),
        closed: true,
    }
}
