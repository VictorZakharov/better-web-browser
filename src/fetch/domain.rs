//! Which domains a host may act for.

/// Whether `requested` is `host` itself or a parent domain of it that someone can register.
/// https://html.spec.whatwg.org/multipage/browsers.html#is-a-registrable-domain-suffix-of-or-is-equal-to
pub fn is_registrable_suffix_or_equal(requested: &str, host: &str) -> bool {
    if requested.is_empty() {
        return false;
    }
    if requested == host {
        return true;
    }
    let is_address = host
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .is_ok();
    let is_parent = host
        .strip_suffix(requested)
        .is_some_and(|rest| rest.ends_with('.'));
    !is_address
        && is_parent
        && psl2::lookup(requested).is_some_and(|domain| !domain.is_public_suffix())
}
