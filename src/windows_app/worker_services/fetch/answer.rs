//! Turns a service worker's answer into the response that the page's request receives.

use super::super::WorkerServices;
use super::super::messages::ResponseHead;
use super::{Answer, Asked, FetchReply, network};
use crate::windows_app::tabs::TabId;
use better_web_browser::fetch::{
    FetchError, FetchErrorKind, FetchRequest, FetchSignal, FetchUrl, HeaderList, RedirectMode,
    RequestContext, RequestMode, ResponseType,
};
use better_web_browser::limits::{MAX_FETCH_STREAM_CHUNK_BYTES, MAX_RESPONSE_BODY_BYTES};
use better_web_browser::winhttp::{HttpClient, StreamingFetchResponse};

/// As many as the network follows. https://fetch.spec.whatwg.org/#http-redirect-fetch
const MAX_NAVIGATION_REDIRECTS: usize = 20;

impl WorkerServices {
    pub(super) fn respond(
        &self,
        asked: Asked,
        head: ResponseHead,
        request: &FetchRequest,
        signal: &FetchSignal,
        client: &HttpClient,
    ) -> Option<Answer> {
        match head.response_type.as_str() {
            "opaque" if request.mode != RequestMode::NoCors => {
                return Some(Err(network(
                    "an opaque response cannot answer this request",
                )));
            }
            // Without its content, as after a stay in the cache, the page needs the original.
            "opaque" => {
                let kept = self.with(|state| state.opaque_responses.remove(&head.opaque?));
                let (_, mut response) = kept?;
                if request.context == RequestContext::Script {
                    return Some(Ok(StreamingFetchResponse::supplied(
                        ResponseType::Opaque,
                        vec![request.url.clone()],
                        0,
                        HeaderList::new(),
                        None,
                    )));
                }
                response.url_list.insert(0, request.url.clone());
                response.url_list.dedup();
                return Some(Ok(response));
            }
            // Only the network knows where this leads. A navigation follows it from there.
            "opaqueredirect" if request.redirect != RedirectMode::Error => return None,
            "opaqueredirect" => return Some(Err(network("this request cannot be redirected"))),
            _ => {}
        }
        let mut headers = HeaderList::new();
        for (name, value) in &head.headers {
            if headers.append(name, value).is_err() {
                return Some(Err(network(
                    "the service worker's response has a bad header",
                )));
            }
        }
        if matches!(head.status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = headers.get("location")
        {
            let navigation = asked.navigation;
            return Some(self.redirect(
                (head.status, location),
                request,
                navigation,
                signal,
                client,
            ));
        }
        let own = || request.url.clone();
        // A page keeps the address that was opened, whatever address answered.
        let urls = if head.url.is_empty() || request.mode == RequestMode::Navigate {
            vec![own()]
        } else {
            match FetchUrl::parse(&head.url) {
                Ok(url) if head.redirected => vec![own(), url],
                Ok(url) => vec![url],
                Err(error) => return Some(Err(error)),
            }
        };
        let response_type = if head.response_type == "cors" {
            ResponseType::Cors
        } else {
            ResponseType::Basic
        };
        let mut body = AnswerBody {
            asked,
            chunk: Vec::new(),
            sent: 0,
            total: 0,
        };
        Some(Ok(StreamingFetchResponse::supplied(
            response_type,
            urls,
            head.status,
            headers,
            Some(Box::new(move || body.next())),
        )))
    }

    /// The worker answered with a redirect. A navigation's new address can have a worker too.
    fn redirect(
        &self,
        (status, location): (u16, &str),
        request: &FetchRequest,
        navigation: Option<(TabId, usize)>,
        signal: &FetchSignal,
        client: &HttpClient,
    ) -> Answer {
        match request.redirect {
            _ if navigation.is_some() => {}
            RedirectMode::Error => return Err(network("this request cannot be redirected")),
            RedirectMode::Manual => {
                return Ok(StreamingFetchResponse::supplied(
                    ResponseType::OpaqueRedirect,
                    vec![request.url.clone()],
                    0,
                    HeaderList::new(),
                    None,
                ));
            }
            RedirectMode::Follow => {}
        }
        let mut next = request.clone().with_signal(signal.clone());
        next.url = request.url.resolve(location)?;
        if status == 303 && next.method != "HEAD"
            || matches!(status, 301 | 302) && next.method == "POST"
        {
            next.method = "GET".into();
            next.body = None;
            next.headers.remove("content-type");
        }
        let answered = match navigation {
            Some((_, redirects)) if redirects >= MAX_NAVIGATION_REDIRECTS => {
                return Err(network("the service worker redirects too often"));
            }
            Some((tab, redirects)) => self.navigate_after(tab, &next, client, redirects + 1),
            None => None,
        };
        let mut response = match answered {
            Some(response) => response?,
            None => client.fetch_stream(next)?,
        };
        response.url_list.insert(0, request.url.clone());
        Ok(response)
    }
}

struct AnswerBody {
    asked: Asked,
    chunk: Vec<u8>,
    sent: usize,
    total: usize,
}

impl AnswerBody {
    fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        while self.sent == self.chunk.len() {
            if self.asked.finished {
                return Ok(None);
            }
            match self.asked.next()? {
                FetchReply::Chunk(chunk) => {
                    self.total += chunk.len();
                    if self.total > MAX_RESPONSE_BODY_BYTES {
                        return Err(FetchError::new(
                            FetchErrorKind::BodyTooLarge,
                            "the service worker's response is too large",
                        ));
                    }
                    (self.chunk, self.sent) = (chunk, 0);
                }
                FetchReply::End => return Ok(None),
                FetchReply::Failed(message) => return Err(network(&message)),
                FetchReply::Head(_) | FetchReply::Fallback => {
                    return Err(network("the service worker's response was interrupted"));
                }
            }
        }
        let end = (self.sent + MAX_FETCH_STREAM_CHUNK_BYTES).min(self.chunk.len());
        let part = self.chunk[self.sent..end].to_vec();
        self.sent = end;
        Ok(Some(part))
    }
}
