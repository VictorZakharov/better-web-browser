//! Per-document admission and bounded scheduling of renderer Fetch intents.

use super::*;
use better_web_browser::limits::MAX_PARALLEL_RENDERER_FETCHES;
use std::time::Instant;

pub(in crate::windows_app) fn spawn_fetch_batch(batch: RendererFetchBatch) -> Result<(), String> {
    let RendererFetchBatch {
        tab_id,
        document,
        document_url,
        requests,
        client,
        signal,
        mut registry,
        sink,
        tab_router,
        services,
    } = batch;
    registry.interceptor = Some(crate::windows_app::worker_services::Interceptor::new(
        services, tab_id,
    ));
    registry
        .clients
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .activate(document);
    let mut jobs = Vec::new();
    let timings = timing::BatchTimings::default();
    let admitted = Instant::now();
    for request in requests {
        if request.head.initiator == FetchInitiator::Beacon {
            // Beacon is one-way and best-effort. A rejected intent or a failed
            // delivery worker cannot be reported to its already-returned JS
            // caller, and must not terminate the page engine.
            let _ = beacon::submit(request, document, &document_url, &client, &registry);
            continue;
        }
        let request_id = request.head.request_id;
        if request.head.keepalive {
            match keepalive::prepare(request, document, &document_url, &registry) {
                Ok(prepared) => {
                    // Only an explicit AbortSignal can cancel this upload; document
                    // retirement must not revoke a request already admitted here.
                    let request_signal = registry.register(document, request_id);
                    jobs.push(pump::Job::Keepalive(Box::new(prepared), request_signal));
                }
                Err(error) => {
                    let _ = send_failure(&sink, request_id, &error);
                }
            }
        } else {
            let request_signal = registry.register(document, request_id);
            timings.admit(&request, admitted);
            jobs.push(pump::Job::Request(
                Box::new(request),
                signal.any(&request_signal),
            ));
        }
    }
    if jobs.is_empty() {
        return Ok(());
    }
    let batch = RunningBatch {
        document,
        document_url,
        client,
        registry,
        sink,
        timings,
    };
    std::thread::Builder::new()
        .name(format!("breeze-renderer-fetch-{}", tab_id.get()))
        .spawn(move || {
            let completion = batch.run(jobs);
            post_completion(&tab_router, tab_id, completion);
        })
        .map(|_| ())
        .map_err(|error| format!("start renderer Fetch worker: {error}"))
}

/// The admitted requests' shared state, owned by the batch's worker thread.
struct RunningBatch {
    document: DocumentId,
    document_url: String,
    client: Arc<winhttp::HttpClient>,
    registry: RendererFetchRegistry,
    sink: FetchResponseSink,
    timings: timing::BatchTimings,
}

impl RunningBatch {
    fn run(self, jobs: Vec<pump::Job>) -> RendererFetchCompletion {
        let started = Instant::now();
        // Keep every available network slot useful. Partitioning requests into fixed waves
        // lets one slow media or font response prevent later styles and images from starting.
        let bytes =
            scheduler::execute_bounded(jobs, MAX_PARALLEL_RENDERER_FETCHES, |job| self.step(job));
        RendererFetchCompletion {
            document: self.document,
            bytes,
            network_time: started.elapsed(),
            timings: self.timings.into_sorted(),
        }
    }

    fn step(&self, job: pump::Job) -> scheduler::Step<pump::Job> {
        let request_id = job.id();
        let started = job.started();
        let before = Instant::now();
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job.step(
                &self.client,
                &self.sink,
                self.document,
                &self.document_url,
                &self.registry,
            )
        }))
        .unwrap_or_else(|_| {
            self.report_panic(request_id, started);
            scheduler::Step::Done(0)
        });
        let done = matches!(step, scheduler::Step::Done(_));
        if done {
            self.registry.complete(self.document, request_id);
        }
        let received = match &step {
            scheduler::Step::Ready(job) | scheduler::Step::Parked(job) => job.received(),
            scheduler::Step::Done(_) => None,
        };
        self.timings
            .step(request_id, !started, before, received, done);
        step
    }

    fn report_panic(&self, request_id: u64, started: bool) {
        let error = FetchError::new(FetchErrorKind::Network, "browser Fetch worker panicked");
        if started {
            let _ = self.sink.abort(request_id, wire_error(&error));
        } else {
            let _ = send_failure(&self.sink, request_id, &error);
        }
    }
}

fn post_completion(
    tab_router: &crate::windows_app::browser_app::TabMessageRouter,
    tab_id: crate::windows_app::tabs::TabId,
    completion: RendererFetchCompletion,
) {
    let pointer = Box::into_raw(Box::new(completion));
    let posted = tab_router.destination(tab_id).is_some_and(|window| unsafe {
        PostMessageW(
            window as Hwnd,
            WM_APP_RENDERER_FETCH_COMPLETE,
            tab_id.get() as usize,
            pointer as isize,
        ) != 0
    });
    if !posted {
        unsafe { drop(Box::from_raw(pointer)) };
    }
}
