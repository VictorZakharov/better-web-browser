//! A service worker's scripts. It installs with the files it downloads then, and runs with those
//! same files later, so that it works offline and cannot change by itself.

use super::super::tabs::TabId;
use super::WorkerServices;
use super::state::{WorkerKind, run_client};
use better_web_browser::fetch::{
    Body, FetchError, FetchErrorKind, FetchRequest, FetchResponse, FetchUrl, HeaderList,
    RedirectMode, RequestCache, RequestContext, RequestDestination, RequestMode, ResponseType,
    is_javascript_type,
};
use better_web_browser::service_worker::{MAX_WORKER_SCRIPT_BYTES, StoredScript};
use better_web_browser::winhttp::StreamingFetchResponse;
use std::sync::Arc;

impl WorkerServices {
    /// Downloads a script. `cached` allows the HTTP cache to answer without asking the server.
    pub(super) fn fetch_script(
        &self,
        client: &str,
        url: &str,
        main: bool,
        cached: bool,
    ) -> Result<StoredScript, String> {
        let request = || -> Result<FetchRequest, FetchError> {
            let mut request = FetchRequest::script(url, client)?;
            request.context = RequestContext::WorkerScript;
            request.response_body_limit = MAX_WORKER_SCRIPT_BYTES;
            if main {
                request.destination = RequestDestination::Worker;
                request.mode = RequestMode::SameOrigin;
                request.redirect = RedirectMode::Error;
                request.headers.set("service-worker", "script")?;
            } else {
                request.destination = RequestDestination::Script;
                request.mode = RequestMode::NoCors;
            }
            if !cached {
                request.cache = RequestCache::NoCache;
            }
            Ok(request)
        };
        let response = request()
            .and_then(|request| self.http.fetch_stream(request))
            .and_then(StreamingFetchResponse::into_buffered)
            .map_err(|error| {
                format!("The script {url} could not be fetched: {}", error.message())
            })?;
        if !response.is_success() {
            return Err(format!(
                "The script {url} answered with HTTP {}",
                response.status
            ));
        }
        if !is_javascript_type(response.content_type()) {
            return Err(format!("The script {url} is not served as JavaScript"));
        }
        Ok(StoredScript {
            headers: response
                .headers
                .iter()
                .filter(|header| !header.name().eq_ignore_ascii_case("set-cookie"))
                .map(|header| (header.name().into(), header.value().into()))
                .collect(),
            body: response.body.into_bytes(),
        })
    }

    /// Answers a service worker's request for one of its own scripts. `None` means that this
    /// request is not one, or comes from another kind of worker.
    pub(super) fn worker_script(
        &self,
        tab: TabId,
        client: u64,
        request: &FetchRequest,
    ) -> Option<Result<StreamingFetchResponse, FetchError>> {
        let url = request.url.as_str();
        let (worker, main, stored, installing, cached) = self.with(|state| {
            let worker = state.workers.values().find(|worker| {
                worker
                    .run
                    .as_ref()
                    .is_some_and(|run| run.host.tab == tab && run_client(run.id) == client)
            })?;
            let WorkerKind::Service { registration } = worker.kind else {
                return None;
            };
            let cached = state.registrations.get(&registration)?.update_via_cache != "none";
            let installing = matches!(worker.state, "parsed" | "installing");
            let stored = worker.scripts.get(url).cloned();
            Some((worker.id, worker.url.clone(), stored, installing, cached))
        })?;
        let script = match stored {
            Some(script) => Ok(script),
            None if installing => self
                .fetch_script(&main, url, false, cached)
                .and_then(|script| self.keep_script(worker, url, script)),
            None => Err(format!("{url} was not imported during installation")),
        };
        Some(
            script
                .map_err(|error| FetchError::new(FetchErrorKind::Network, error))
                .and_then(|script| script_response(&request.url, &script)),
        )
    }

    fn keep_script(
        &self,
        worker: u32,
        url: &str,
        script: StoredScript,
    ) -> Result<Arc<StoredScript>, String> {
        self.with(|state| {
            let worker = state.workers.get_mut(&worker).ok_or("the worker is gone")?;
            let size: usize = worker
                .scripts
                .values()
                .map(|script| script.body.len())
                .sum();
            if size + script.body.len() > MAX_WORKER_SCRIPT_BYTES {
                return Err("the service worker's scripts are too large".into());
            }
            let script = Arc::new(script);
            worker.scripts.insert(url.into(), Arc::clone(&script));
            Ok(script)
        })
    }
}

fn script_response(
    url: &FetchUrl,
    script: &StoredScript,
) -> Result<StreamingFetchResponse, FetchError> {
    let mut headers = HeaderList::new();
    for (name, value) in &script.headers {
        headers.append(name, value)?;
    }
    Ok(StreamingFetchResponse::from_buffered(
        FetchResponse {
            response_type: ResponseType::Basic,
            url_list: vec![url.clone()],
            status: 200,
            headers,
            body: Body::from_bytes(script.body.clone()),
        },
        MAX_WORKER_SCRIPT_BYTES,
    ))
}
