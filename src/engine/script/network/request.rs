//! Translation of the bootstrap's serialized Fetch request.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SerializedRequest {
    url: String,
    method: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body_base64: Option<String>,
    mode: String,
    credentials: String,
    cache: String,
    redirect: String,
    referrer: String,
    referrer_policy: String,
    #[serde(default)]
    keepalive: bool,
}

pub(in crate::engine::script) fn request_from_serialized(
    document_url: &str,
    serialized: &str,
) -> JsResult<FetchRequest> {
    let init: SerializedRequest = serde_json::from_str(serialized).map_err(|error| {
        JsNativeError::typ().with_message(format!("invalid Fetch request: {error}"))
    })?;
    let mut request = FetchRequest::script(&init.url, document_url).map_err(fetch_error)?;
    request.set_method(&init.method).map_err(fetch_error)?;
    request.mode = mode(&init.mode)?;
    request.credentials = credentials(&init.credentials)?;
    request.cache = cache(&init.cache)?;
    request.redirect = redirect(&init.redirect)?;
    request.referrer = match init.referrer.as_str() {
        "" => Referrer::NoReferrer,
        "about:client" => request.referrer.clone(),
        value => Referrer::Url(crate::fetch::FetchUrl::parse(value).map_err(fetch_error)?),
    };
    request.referrer_policy = referrer_policy(&init.referrer_policy)?;
    request.keepalive = init.keepalive;
    for (name, value) in init.headers {
        request
            .set_script_header(&name, &value)
            .map_err(fetch_error)?;
    }
    if let Some(encoded) = init.body_base64 {
        request.body = Some(body(&encoded)?);
    }
    request.validate().map_err(fetch_error)?;
    Ok(request)
}

fn unsupported(option: &str, value: &str) -> JsError {
    type_error(format!("unsupported {option} `{value}`"))
}

fn mode(value: &str) -> JsResult<RequestMode> {
    match value {
        "same-origin" => Ok(RequestMode::SameOrigin),
        "no-cors" => Ok(RequestMode::NoCors),
        "cors" => Ok(RequestMode::Cors),
        _ => Err(unsupported("request mode", value)),
    }
}

fn credentials(value: &str) -> JsResult<CredentialsMode> {
    match value {
        "omit" => Ok(CredentialsMode::Omit),
        "same-origin" => Ok(CredentialsMode::SameOrigin),
        "include" => Ok(CredentialsMode::Include),
        _ => Err(unsupported("credentials mode", value)),
    }
}

fn cache(value: &str) -> JsResult<RequestCache> {
    match value {
        "default" => Ok(RequestCache::Default),
        "no-store" => Ok(RequestCache::NoStore),
        "reload" => Ok(RequestCache::Reload),
        "no-cache" => Ok(RequestCache::NoCache),
        "force-cache" => Ok(RequestCache::ForceCache),
        "only-if-cached" => Ok(RequestCache::OnlyIfCached),
        _ => Err(unsupported("request cache mode", value)),
    }
}

fn redirect(value: &str) -> JsResult<RedirectMode> {
    match value {
        "follow" => Ok(RedirectMode::Follow),
        "error" => Ok(RedirectMode::Error),
        "manual" => Ok(RedirectMode::Manual),
        _ => Err(unsupported("redirect mode", value)),
    }
}

fn referrer_policy(value: &str) -> JsResult<ReferrerPolicy> {
    Ok(match value {
        "" | "strict-origin-when-cross-origin" => ReferrerPolicy::StrictOriginWhenCrossOrigin,
        "no-referrer" => ReferrerPolicy::NoReferrer,
        "no-referrer-when-downgrade" => ReferrerPolicy::NoReferrerWhenDowngrade,
        "same-origin" => ReferrerPolicy::SameOrigin,
        "origin" => ReferrerPolicy::Origin,
        "strict-origin" => ReferrerPolicy::StrictOrigin,
        "origin-when-cross-origin" => ReferrerPolicy::OriginWhenCrossOrigin,
        "unsafe-url" => ReferrerPolicy::UnsafeUrl,
        _ => return Err(unsupported("referrer policy", value)),
    })
}

fn body(encoded: &str) -> JsResult<Body> {
    let bytes = decode_base64(encoded).map_err(type_error)?;
    if bytes.len() > MAX_RESPONSE_BODY_BYTES {
        return Err(JsNativeError::range()
            .with_message(format!(
                "request body exceeds the {MAX_RESPONSE_BODY_BYTES}-byte limit"
            ))
            .into());
    }
    Ok(Body::from_bytes(bytes))
}
