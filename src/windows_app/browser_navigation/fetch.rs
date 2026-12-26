//! Browser-owned top-level navigation request construction.

use super::super::browser_app::TabMessageRouter;
use super::super::document_activation::NavigationResult;
use super::super::worker_services::WorkerServices;
use super::*;
use better_web_browser::fetch::csp::PolicyContainer;
use better_web_browser::fetch::{FetchRequest, FetchSignal, FetchUrl, Referrer};
use better_web_browser::renderer_process::NavigationBody;

/// One top-level document request, run on its own thread and reported to the tab's window.
pub(super) struct NavigationFetch {
    pub(super) tab: TabId,
    pub(super) generation: u64,
    pub(super) url: String,
    pub(super) signal: FetchSignal,
    pub(super) referrer: Option<String>,
    pub(super) post_body: Option<FormPost>,
    pub(super) user_activation: bool,
    pub(super) client: Arc<winhttp::HttpClient>,
    pub(super) services: WorkerServices,
    pub(super) metrics: Arc<BrowserMetrics>,
    pub(super) tab_router: TabMessageRouter,
}

impl NavigationFetch {
    pub(super) fn spawn(self) -> std::io::Result<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name("breeze-navigation".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || self.run())
    }

    fn run(mut self) {
        let _request = self.metrics.begin_request();
        let stream = NavigationBody::default();
        let result = self.load(&stream);
        if let Err(error) = &result {
            stream.finish(Err(error.clone()));
            self.metrics.record_failure();
        }
        self.post(result);
    }

    /// Posts the page as soon as its headers arrive, then streams its body.
    fn load(&mut self, stream: &NavigationBody) -> Result<NavigationResult, String> {
        let started = Instant::now();
        let mut response = fetch_navigation(
            &self.client,
            (&self.services, self.tab),
            &self.url,
            &self.signal,
            self.referrer.as_deref(),
            self.post_body.take(),
            self.user_activation,
        )?;
        let page = self.loaded_page(&response, stream, started.elapsed())?;
        if !self.post(Ok(NavigationResult::Headers(page))) {
            return Err("navigation destination closed".into());
        }
        let mut bytes = 0;
        while let Some(chunk) = response.next_chunk().map_err(|error| error.to_string())? {
            bytes += chunk.len() as u64;
            stream.append(&chunk)?;
        }
        stream.finish(Ok(()));
        self.metrics.record_success(bytes, 0);
        Ok(NavigationResult::Complete {
            bytes,
            network_time: started.elapsed(),
        })
    }

    fn loaded_page(
        &self,
        response: &winhttp::StreamingFetchResponse,
        stream: &NavigationBody,
        network_time: Duration,
    ) -> Result<LoadedPage, String> {
        let fetched_url = response
            .url_list
            .last()
            .ok_or("navigation response has no URL")?
            .as_str();
        let redirected = response.url_list.len() > 1;
        let final_url = response_document_url(&self.url, fetched_url, redirected);
        let content_type = response
            .headers
            .get("content-type")
            .unwrap_or_default()
            .to_string();
        let policy = PolicyContainer::from_headers(&final_url, &response.headers)
            .map_err(|error| error.to_string())?;
        Ok(LoadedPage {
            stream: Some(stream.clone()),
            body: Vec::new(),
            final_url,
            redirected,
            status: response.status,
            content_type,
            policy: Arc::new(policy),
            screen_wake_lock_allowed: super::super::wake_lock::screen_wake_lock_allowed(
                &response.headers,
            ),
            bytes: 0,
            network_time,
        })
    }

    /// Reports whether a window took the message.
    fn post(&self, result: Result<NavigationResult, String>) -> bool {
        let pointer = Box::into_raw(Box::new(LoadMessage {
            generation: self.generation,
            result,
        }));
        let posted = self
            .tab_router
            .destination(self.tab)
            .is_some_and(|window| unsafe {
                PostMessageW(
                    window as Hwnd,
                    WM_APP_PAGE_LOADED,
                    self.tab.get() as usize,
                    pointer as isize,
                ) != 0
            });
        if !posted {
            unsafe {
                drop(Box::from_raw(pointer));
            }
        }
        posted
    }
}

pub(super) fn response_document_url(
    requested_url: &str,
    fetched_url: &str,
    redirected: bool,
) -> String {
    // Fetch strips fragments from request URLs, but a non-redirecting navigation keeps the
    // requested fragment as the document URL and as the session-history entry's URL.
    if !redirected
        && requested_url.contains('#')
        && FetchUrl::parse(requested_url).is_ok_and(|url| url.as_str() == fetched_url)
    {
        requested_url.to_owned()
    } else {
        fetched_url.to_owned()
    }
}

pub(super) fn fetch_navigation(
    client: &winhttp::HttpClient,
    services: (&super::worker_services::WorkerServices, TabId),
    url: &str,
    signal: &FetchSignal,
    referrer: Option<&str>,
    post_body: Option<FormPost>,
    user_activation: bool,
) -> Result<winhttp::StreamingFetchResponse, String> {
    let mut request = FetchRequest::navigation(url).map_err(|error| error.to_string())?;
    request.user_activation = user_activation;
    if let Some(referrer) = referrer {
        request.origin = Some(Origin::parse(referrer).map_err(|error| error.to_string())?);
        request.referrer =
            Referrer::Url(FetchUrl::parse(referrer).map_err(|error| error.to_string())?);
    }
    if let Some(post) = post_body {
        request
            .set_method("POST")
            .map_err(|error| error.to_string())?;
        request
            .headers
            .set("content-type", &post.content_type)
            .map_err(|error| error.to_string())?;
        request.body = Some(better_web_browser::fetch::Body::from_bytes(post.body));
    }
    let request = request.with_signal(signal.clone());
    let (services, tab) = services;
    services
        .navigate(tab, &request, client)
        .unwrap_or_else(|| client.fetch_stream(request))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_redirecting_response_retains_requested_fragment() {
        assert_eq!(
            response_document_url(
                "https://example.test/route#pane",
                "https://example.test/route",
                false,
            ),
            "https://example.test/route#pane"
        );
        assert_eq!(
            response_document_url(
                "https://example.test/route#pane",
                "https://example.test/route",
                true,
            ),
            "https://example.test/route"
        );
        assert_eq!(
            response_document_url(
                "https://example.test/route#pane",
                "https://example.test/other",
                false,
            ),
            "https://example.test/other"
        );
    }
}
