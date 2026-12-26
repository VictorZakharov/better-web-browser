//! A request in the form that a service worker's script receives it.

use base64::Engine as _;
use better_web_browser::fetch::{
    CredentialsMode, FetchRequest, RedirectMode, Referrer, ReferrerPolicy, RequestCache,
    RequestDestination, RequestMode,
};
use serde_json::json;

/// The request as `FetchEvent.request` shows it.
pub(super) fn describe(request: &FetchRequest, top_level: bool) -> serde_json::Value {
    let navigation = request.mode == RequestMode::Navigate;
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|header| (header.name().to_ascii_lowercase(), header.value().into()))
        .collect();
    if !request.headers.contains("accept") {
        let accept = default_accept(request.destination, navigation);
        headers.push(("accept".into(), accept.into()));
    }
    json!({
        "url": request.url.as_str(),
        "method": request.method,
        "headers": headers,
        "body": request.body.as_ref()
            .map(|body| base64::engine::general_purpose::STANDARD.encode(body.as_bytes())),
        "mode": mode(request.mode),
        "credentials": credentials(request.credentials),
        // A navigation's redirects are followed by the browser, not by the worker.
        "redirect": if navigation { "manual" } else { redirect(request.redirect) },
        "cache": cache(request.cache),
        "referrer": referrer(request, navigation),
        "referrerPolicy": referrer_policy(request.referrer_policy),
        "integrity": "",
        "keepalive": request.keepalive,
        "destination": destination(request.destination, top_level),
        "reload": false,
    })
}

fn destination(destination: RequestDestination, top_level: bool) -> &'static str {
    match destination {
        RequestDestination::Document if top_level => "document",
        RequestDestination::Document => "iframe",
        RequestDestination::Object => "object",
        RequestDestination::Style => "style",
        RequestDestination::Image => "image",
        RequestDestination::Script => "script",
        RequestDestination::Worker => "worker",
        RequestDestination::Font => "font",
        RequestDestination::Fetch => "",
        RequestDestination::Video => "video",
        RequestDestination::Audio => "audio",
    }
}

fn default_accept(destination: RequestDestination, navigation: bool) -> &'static str {
    if navigation {
        return "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
    }
    match destination {
        RequestDestination::Image => "image/avif,image/webp,image/png,image/svg+xml,*/*;q=0.8",
        RequestDestination::Style => "text/css,*/*;q=0.1",
        _ => "*/*",
    }
}

fn referrer(request: &FetchRequest, navigation: bool) -> String {
    match &request.referrer {
        Referrer::NoReferrer => String::new(),
        Referrer::Url(url) if url.origin().is_same_origin(&request.url.origin()) || !navigation => {
            url.as_str().into()
        }
        // The worker could not send it on: a script may only name its own origin.
        Referrer::Url(_) => "about:client".into(),
    }
}

fn mode(mode: RequestMode) -> &'static str {
    match mode {
        RequestMode::Navigate => "navigate",
        RequestMode::SameOrigin => "same-origin",
        RequestMode::NoCors => "no-cors",
        RequestMode::Cors => "cors",
    }
}

fn credentials(mode: CredentialsMode) -> &'static str {
    match mode {
        CredentialsMode::Omit => "omit",
        CredentialsMode::SameOrigin => "same-origin",
        CredentialsMode::Include => "include",
    }
}

fn redirect(mode: RedirectMode) -> &'static str {
    match mode {
        RedirectMode::Follow => "follow",
        RedirectMode::Error => "error",
        RedirectMode::Manual => "manual",
    }
}

fn cache(cache: RequestCache) -> &'static str {
    match cache {
        RequestCache::Default => "default",
        RequestCache::NoStore => "no-store",
        RequestCache::Reload => "reload",
        RequestCache::NoCache => "no-cache",
        RequestCache::ForceCache => "force-cache",
        RequestCache::OnlyIfCached => "only-if-cached",
    }
}

fn referrer_policy(policy: ReferrerPolicy) -> &'static str {
    match policy {
        ReferrerPolicy::NoReferrer => "no-referrer",
        ReferrerPolicy::NoReferrerWhenDowngrade => "no-referrer-when-downgrade",
        ReferrerPolicy::SameOrigin => "same-origin",
        ReferrerPolicy::Origin => "origin",
        ReferrerPolicy::StrictOrigin => "strict-origin",
        ReferrerPolicy::OriginWhenCrossOrigin => "origin-when-cross-origin",
        ReferrerPolicy::StrictOriginWhenCrossOrigin => "strict-origin-when-cross-origin",
        ReferrerPolicy::UnsafeUrl => "unsafe-url",
    }
}
