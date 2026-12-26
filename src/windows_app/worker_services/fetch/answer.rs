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
        if matches!(head.response_type.as_str(), "opaque" | "opaqueredirect") {
            return self.opaque_answer(&head, request);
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
        let urls = match answer_urls(&head, request) {
            Ok(urls) => urls,
            Err(error) => return Some(Err(error)),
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

    /// An answer whose content the worker cannot see. Without one, the network answers.
    fn opaque_answer(&self, head: &ResponseHead, request: &FetchRequest) -> Option<Answer> {
        match head.response_type.as_str() {
            "opaque" if request.mode != RequestMode::NoCors => Some(Err(network(
                "an opaque response cannot answer this request",
            ))),
            // Without its content, as after a stay in the cache, the page needs the original.
            "opaque" => {
                let kept = self.with(|state| state.opaque_responses.remove(head.opaque.as_ref()?));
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
                Some(Ok(response))
            }
            // Only the network knows where this leads. A navigation follows it from there.
            _ if request.redirect != RedirectMode::Error => None,
            _ => Some(Err(network("this request cannot be redirected"))),
        }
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
        let next = redirected_request(status, location, request, signal)?;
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

/// A page keeps the address that was opened, whatever address answered.
fn answer_urls(head: &ResponseHead, request: &FetchRequest) -> Result<Vec<FetchUrl>, FetchError> {
    let own = || request.url.clone();
    if head.url.is_empty() || request.mode == RequestMode::Navigate {
        return Ok(vec![own()]);
    }
    let url = FetchUrl::parse(&head.url)?;
    Ok(if head.redirected {
        vec![own(), url]
    } else {
        vec![url]
    })
}

fn redirected_request(
    status: u16,
    location: &str,
    request: &FetchRequest,
    signal: &FetchSignal,
) -> Result<FetchRequest, FetchError> {
    let mut next = request.clone().with_signal(signal.clone());
    next.url = request.url.resolve(location)?;
    if status == 303 && next.method != "HEAD"
        || matches!(status, 301 | 302) && next.method == "POST"
    {
        next.method = "GET".into();
        next.body = None;
        next.headers.remove("content-type");
    }
    Ok(next)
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
