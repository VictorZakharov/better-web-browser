//! The permissive Set-Cookie consumer parser from RFC 6265bis section 5.6.

use super::date::parse_cookie_date;
use super::{SameSite, StoredCookie, domain_matches, is_secure_url, public_suffix};
use crate::navigation::ParsedUrl;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_COOKIE_PAIR_BYTES: usize = 4_096;
const MAX_ATTRIBUTE_VALUE_BYTES: usize = 1_024;
pub(super) const MAX_PERSISTENT_AGE: Duration = Duration::from_secs(400 * 24 * 60 * 60);

#[derive(Debug, Clone, Copy)]
enum MaxAge {
    Expired,
    Seconds(u64),
}

pub(super) fn parse_cookie(parsed: &ParsedUrl, assignment: &str) -> Option<(StoredCookie, bool)> {
    parse_cookie_internal(parsed, assignment, false, SystemTime::now())
}

pub(super) fn parse_cookie_internal(
    parsed: &ParsedUrl,
    assignment: &str,
    from_http: bool,
    now: SystemTime,
) -> Option<(StoredCookie, bool)> {
    if assignment.bytes().any(is_excluded_control) {
        return None;
    }

    let (pair, attributes) = assignment.split_once(';').unwrap_or((assignment, ""));
    let (name, value) = parse_pair(pair)?;

    let host = parsed.host.to_ascii_lowercase();
    let default_path = default_cookie_path(&parsed.path_and_query);
    let mut attributes = Attributes::parse(attributes, &default_path, now)?;
    let (domain, host_only) = apply_domain_attribute(&host, attributes.domain.take())?;
    let path_attribute_present = attributes.path.is_some();
    let path = attributes.path.take().unwrap_or(default_path);
    if !attributes.are_allowed(parsed, from_http) {
        return None;
    }
    let secure = attributes.secure;
    let is_host_cookie = secure && host_only && path_attribute_present && path == "/";
    if !satisfies_prefix(name, value, secure, is_host_cookie) {
        return None;
    }

    let expires_at = attributes.expiry(now);
    let expired = expires_at.is_some_and(|expires| expires <= now);
    Some((
        StoredCookie {
            name: name.to_string(),
            value: value.to_string(),
            domain,
            path,
            secure,
            host_only,
            http_only: attributes.http_only,
            same_site: attributes.same_site,
            expires_at,
            creation: 0,
        },
        expired,
    ))
}

fn parse_pair(pair: &str) -> Option<(&str, &str)> {
    let (name, value) = pair.split_once('=').unwrap_or(("", pair));
    let name = trim_whitespace(name);
    let value = trim_whitespace(value);
    if name.is_empty() && value.is_empty()
        || name.len().saturating_add(value.len()) > MAX_COOKIE_PAIR_BYTES
    {
        return None;
    }

    Some((name, value))
}

fn satisfies_prefix(name: &str, value: &str, secure: bool, is_host_cookie: bool) -> bool {
    if name.is_empty() {
        return !starts_with_ascii_case_insensitive(value, "__Secure-")
            && !starts_with_ascii_case_insensitive(value, "__Host-");
    }
    (secure || !starts_with_ascii_case_insensitive(name, "__Secure-"))
        && (is_host_cookie || !starts_with_ascii_case_insensitive(name, "__Host-"))
}

struct Attributes {
    domain: Option<String>,
    path: Option<String>,
    secure: bool,
    http_only: bool,
    same_site: SameSite,
    max_age: Option<MaxAge>,
    expires_at: Option<SystemTime>,
}

impl Attributes {
    /// Returns `None` when an attribute makes the whole cookie invalid.
    fn parse(attributes: &str, default_path: &str, now: SystemTime) -> Option<Self> {
        let mut parsed = Self {
            domain: None,
            path: None,
            secure: false,
            http_only: false,
            same_site: SameSite::Default,
            max_age: None,
            expires_at: None,
        };
        for attribute in attributes.split(';') {
            let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
            let value = trim_whitespace(value);
            if value.len() <= MAX_ATTRIBUTE_VALUE_BYTES {
                parsed.set(trim_whitespace(name), value, default_path, now)?;
            }
        }
        Some(parsed)
    }

    fn set(&mut self, name: &str, value: &str, default_path: &str, now: SystemTime) -> Option<()> {
        if name.eq_ignore_ascii_case("domain") {
            self.domain = Some(parse_domain(value)?);
        } else if name.eq_ignore_ascii_case("path") {
            let absolute = value.starts_with('/');
            self.path = Some(if absolute { value } else { default_path }.to_string());
        } else if name.eq_ignore_ascii_case("secure") {
            self.secure = true;
        } else if name.eq_ignore_ascii_case("httponly") {
            self.http_only = true;
        } else if name.eq_ignore_ascii_case("max-age") {
            self.max_age = parse_max_age(value).or(self.max_age);
        } else if name.eq_ignore_ascii_case("expires") {
            let expiry = parse_cookie_date(value).map(|parsed| clamp_expiry(parsed, now));
            self.expires_at = expiry.or(self.expires_at);
        } else if name.eq_ignore_ascii_case("samesite") {
            self.same_site = parse_same_site(value);
        }
        Some(())
    }

    fn are_allowed(&self, parsed: &ParsedUrl, from_http: bool) -> bool {
        (!self.secure || is_secure_url(parsed))
            && (!self.http_only || from_http)
            && (self.same_site != SameSite::None || self.secure)
    }

    /// Max-Age takes precedence over Expires.
    fn expiry(&self, now: SystemTime) -> Option<SystemTime> {
        match self.max_age {
            Some(MaxAge::Expired) => Some(UNIX_EPOCH),
            Some(MaxAge::Seconds(seconds)) => Some(
                now.checked_add(Duration::from_secs(seconds).min(MAX_PERSISTENT_AGE))
                    .unwrap_or(now),
            ),
            None => self.expires_at,
        }
    }
}

fn parse_domain(value: &str) -> Option<String> {
    if !value.bytes().all(|byte| (0x01..=0x7f).contains(&byte)) {
        return None;
    }
    Some(
        value
            .strip_prefix('.')
            .unwrap_or(value)
            .to_ascii_lowercase(),
    )
}

fn parse_same_site(value: &str) -> SameSite {
    if value.eq_ignore_ascii_case("strict") {
        SameSite::Strict
    } else if value.eq_ignore_ascii_case("lax") {
        SameSite::Lax
    } else if value.eq_ignore_ascii_case("none") {
        SameSite::None
    } else {
        SameSite::Default
    }
}

fn apply_domain_attribute(host: &str, domain_attribute: Option<String>) -> Option<(String, bool)> {
    let Some(mut domain) = domain_attribute else {
        return Some((host.to_string(), true));
    };
    if public_suffix(&domain) {
        if domain != host {
            return None;
        }
        domain.clear();
    }
    if domain.is_empty() {
        return Some((host.to_string(), true));
    }
    domain_matches(host, &domain).then_some((domain, false))
}

fn parse_max_age(value: &str) -> Option<MaxAge> {
    if let Some(digits) = value.strip_prefix('-') {
        return (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
            .then_some(MaxAge::Expired);
    }
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(MaxAge::Seconds(value.parse().unwrap_or(u64::MAX)))
}

fn clamp_expiry(expiry: SystemTime, now: SystemTime) -> SystemTime {
    let limit = now.checked_add(MAX_PERSISTENT_AGE).unwrap_or(now);
    expiry.min(limit)
}

fn default_cookie_path(path_and_query: &str) -> String {
    let path = path_and_query.split('?').next().unwrap_or("/");
    if !path.starts_with('/') || path == "/" {
        return "/".into();
    }
    match path.rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((directory, _)) => directory.to_string(),
    }
}

fn trim_whitespace(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}

fn is_excluded_control(byte: u8) -> bool {
    matches!(byte, 0x00..=0x08 | 0x0a..=0x1f | 0x7f)
}

fn starts_with_ascii_case_insensitive(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_age_parser_accepts_large_values_and_rejects_non_decimal_forms() {
        assert!(matches!(parse_max_age("0"), Some(MaxAge::Seconds(0))));
        assert!(matches!(
            parse_max_age("-999999999999999999999999"),
            Some(MaxAge::Expired)
        ));
        assert!(matches!(
            parse_max_age("999999999999999999999999"),
            Some(MaxAge::Seconds(u64::MAX))
        ));
        assert!(parse_max_age("+10").is_none());
        assert!(parse_max_age("1.5").is_none());
    }
}
