use super::*;

struct Stream {
    id: u32,
    output: Arc<dyn AudioRenderOutput>,
    admitted: u64,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.output.close(self.id);
    }
}

pub(super) fn run(
    shared: &Mutex<State>,
    clock: &AtomicU64,
    wake: mpsc::Receiver<()>,
) -> Result<(), String> {
    let mut renderer = Renderer::new()?;
    loop {
        let work = take_work(shared)?;
        renderer.follow(work.stream, work.output);
        renderer.apply(work.rate, work.updates, work.callbacks)?;
        let wait = match work.stream {
            Some((_, rate)) => renderer.feed(shared, clock, rate)?,
            None => IDLE_WAIT,
        };
        match wake.recv_timeout(wait) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

const IDLE_WAIT: Duration = Duration::from_millis(5);

struct Work {
    stream: Option<(u32, u32)>,
    rate: u32,
    output: Option<Arc<dyn AudioRenderOutput>>,
    updates: Vec<Update>,
    callbacks: Vec<Vec<JsValue>>,
}

fn take_work(shared: &Mutex<State>) -> Result<Work, String> {
    let mut state = shared
        .lock()
        .map_err(|_| "audio rendering control lock was poisoned")?;
    state.transfer_bytes = state
        .uncommitted_assets
        .iter()
        .map(|asset| {
            asset.description.len()
                + asset
                    .arrays
                    .iter()
                    .filter_map(JsValue::as_bytes)
                    .map(<[u8]>::len)
                    .sum::<usize>()
        })
        .sum();
    state.update_bytes = 0;
    Ok(Work {
        stream: state.stream,
        rate: state.rate,
        output: state.output.clone(),
        updates: std::mem::take(&mut state.updates),
        callbacks: std::mem::take(&mut state.callbacks),
    })
}

/// The fields drop in this order: the stream closes before its script context goes.
struct Renderer {
    /// Rendered samples that the output has not accepted yet.
    pending: Option<Vec<u8>>,
    stream: Option<Stream>,
    initialized: bool,
    context: Context,
}

impl Renderer {
    fn new() -> Result<Self, String> {
        let mut context = Context::new(HostBridge::Worker(Default::default()))
            .map_err(|error| error.to_string())?;
        context
            .eval(Source::from_bytes(bootstrap::BOOTSTRAP))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            pending: None,
            stream: None,
            initialized: false,
            context,
        })
    }

    /// Replaces the stream when the document asks for another one.
    fn follow(
        &mut self,
        requested: Option<(u32, u32)>,
        output: Option<Arc<dyn AudioRenderOutput>>,
    ) {
        if self.stream.as_ref().map(|s| s.id) == requested.map(|s| s.0) {
            return;
        }
        self.stream = None;
        if let (Some((id, _)), Some(output)) = (requested, output) {
            self.stream = Some(Stream {
                id,
                output,
                admitted: 0,
            });
        }
    }

    fn apply(
        &mut self,
        rate: u32,
        updates: Vec<Update>,
        callbacks: Vec<Vec<JsValue>>,
    ) -> Result<(), String> {
        let context = &mut self.context;
        if !self.initialized && rate != 0 {
            call(context, "__audioThreadInit", &[JsValue::from(rate)])?;
            self.initialized = true;
        }
        for update in updates {
            for asset in update.assets {
                call(
                    context,
                    "__audioThreadAsset",
                    &[
                        JsValue::from(asset.id),
                        JsValue::from(asset.description),
                        JsValue::Array(asset.arrays),
                    ],
                )?;
            }
            call(
                context,
                "__audioThreadGraph",
                &[JsValue::from(update.changes)],
            )?;
        }
        for callback in callbacks {
            call(context, "__audioThreadCallback", &callback)?;
        }
        Ok(())
    }

    /// Renders and submits a block when the output runs low. Returns how long to wait.
    fn feed(
        &mut self,
        shared: &Mutex<State>,
        clock: &AtomicU64,
        rate: u32,
    ) -> Result<Duration, String> {
        let Some(current) = &mut self.stream else {
            return Ok(IDLE_WAIT);
        };
        let queued = current.output.health(current.id).map_or(0, |health| {
            current.admitted.saturating_sub(health.played_frames)
        });
        if self.pending.is_none() && queued < u64::from(rate) * 120 / 1000 {
            self.pending = Some(render_block(&mut self.context, clock)?);
            collect_events(&mut self.context, shared)?;
            answer_feedback(&mut self.context, shared)?;
        }
        let mut wait = IDLE_WAIT;
        if let Some(pcm) = &self.pending
            && current.submit(pcm, rate, shared)?
        {
            current.admitted += pcm.len() as u64 / 4;
            self.pending = None;
            wait = Duration::ZERO;
        }
        if current.admitted != 0 {
            current.report_started(shared)?;
        }
        Ok(wait)
    }
}

fn render_block(context: &mut Context, clock: &AtomicU64) -> Result<Vec<u8>, String> {
    let pcm = call(context, "__audioThreadRender", &[])?;
    let pcm = pcm
        .as_bytes()
        .ok_or("audio renderer returned invalid PCM")?
        .to_vec();
    let frame = call(context, "__audioThreadFrame", &[])?;
    clock.store(
        frame
            .as_number()
            .ok_or("audio renderer returned invalid clock")? as u64,
        Ordering::Release,
    );
    Ok(pcm)
}

fn collect_events(context: &mut Context, shared: &Mutex<State>) -> Result<(), String> {
    let events = call(context, "__audioThreadEvents", &[])?;
    let JsValue::Array(parts) = &events else {
        return Ok(());
    };
    let bytes = parts
        .iter()
        .filter_map(JsValue::as_bytes)
        .map(<[u8]>::len)
        .sum::<usize>();
    let mut state = shared
        .lock()
        .map_err(|_| "audio rendering event lock was poisoned")?;
    if state.packets.len() >= 4096
        || bytes > (32 * 1024 * 1024_usize).saturating_sub(state.packet_bytes)
    {
        return Err("audio rendering event queue exceeded its bounded budget".into());
    }
    if matches!(parts.first(), Some(JsValue::String(s)) if s != "{\"events\":[],\"retired\":[]}") {
        state.packet_bytes += bytes;
        state.packets.push(events);
    }
    Ok(())
}

fn answer_feedback(context: &mut Context, shared: &Mutex<State>) -> Result<(), String> {
    let requests = shared
        .lock()
        .map_err(|_| "audio feedback lock was poisoned")?
        .feedback_requests
        .iter()
        .copied()
        .map(JsValue::from)
        .collect::<Vec<_>>();
    if requests.is_empty() {
        return Ok(());
    }
    let requests = [JsValue::Array(requests)];
    let JsValue::Array(replies) = call(context, "__audioThreadFeedback", &requests)? else {
        return Ok(());
    };
    let mut state = shared
        .lock()
        .map_err(|_| "audio feedback lock was poisoned")?;
    for reply in replies {
        if let JsValue::Array(values) = reply {
            state.store_feedback(values);
        }
    }
    Ok(())
}

impl State {
    /// Keeps the values that follow the request's id. A reply without any ends the request.
    fn store_feedback(&mut self, mut values: Vec<JsValue>) {
        let Some(id) = values.first().and_then(JsValue::as_number) else {
            return;
        };
        let id = id as u32;
        if values.len() > 1 {
            values.remove(0);
            self.feedback.insert(id, JsValue::Array(values));
        } else {
            self.feedback_requests.remove(&id);
            self.feedback.remove(&id);
        }
    }
}

impl Stream {
    /// Whether the output took the samples. An error of a stream that the document has
    /// already replaced does not matter.
    fn submit(&self, pcm: &[u8], rate: u32, shared: &Mutex<State>) -> Result<bool, String> {
        let format = GraphPcmFormat {
            sample_rate: rate,
            channels: 2,
        };
        let accepted = self.output.queue(self.id, format, pcm.to_vec());
        let current_request = shared
            .lock()
            .map_err(|_| "audio rendering control lock was poisoned")?
            .stream;
        match accepted {
            Err(_) if current_request.map(|s| s.0) != Some(self.id) => Ok(false),
            result => result,
        }
    }

    fn report_started(&self, shared: &Mutex<State>) -> Result<(), String> {
        let started = self.output.started(self.id);
        let mut state = shared
            .lock()
            .map_err(|_| "audio rendering status lock was poisoned")?;
        if state.stream.map(|s| s.0) == Some(self.id) {
            state.started = started?;
        }
        Ok(())
    }
}

fn call(context: &mut Context, name: &str, arguments: &[JsValue]) -> Result<JsValue, String> {
    context
        .call_global(name, arguments)
        .map_err(|error| format!("Web Audio rendering {name}: {error}"))
}
