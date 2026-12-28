//! `upgrade-insecure-requests`: a page asks for its `http:` resources over `https:`.
//! https://www.w3.org/TR/upgrade-insecure-requests/
//!
//! The upgrade comes before every other check, so a source list such as `img-src https:` and
//! the mixed-content rules see the secure URL. A failed secure request does not fall back.
use super::PolicyContainer;
use crate::fetch::{FetchError, FetchUrl, Origin};
use url::Url;

impl PolicyContainer {
    fn upgrades_insecure_requests(&self) -> bool {
        self.inherited_upgrade || self.policies.iter().any(|policy| policy.upgrade_insecure)
    }

    /// A nested document or worker upgrades its requests whenever its creator does, whatever
    /// its own response says.
    /// https://www.w3.org/TR/upgrade-insecure-requests/#nesting
    pub fn inherit_upgrade(&mut self, creator: &Self) {
        self.inherited_upgrade |= creator.upgrades_insecure_requests();
    }

    /// The URL that a request from this client goes to.
    pub fn upgraded_url(&self, url: &FetchUrl) -> Result<FetchUrl, FetchError> {
        if !self.upgrades_insecure_requests() || url.is_data() || url.is_secure() {
            return Ok(url.clone());
        }
        FetchUrl::parse(&self.upgraded_string(url.as_str()))
    }

    /// Like `upgraded_url` for URLs in text form, which may also be WebSocket URLs.
    pub fn upgraded_string(&self, url: &str) -> String {
        let Ok(mut parsed) = Url::parse(url) else {
            return url.to_owned();
        };
        if self.upgrade(&mut parsed) {
            parsed.into()
        } else {
            url.to_owned()
        }
    }

    /// The URL of a link or script navigation of a whole page. Links to other hosts stay as
    /// they are, because this page cannot promise that those hosts support `https:`.
    /// https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request
    pub fn upgraded_page_navigation(&self, document_url: &str, target: &str) -> String {
        let same_host = match (Url::parse(document_url), Url::parse(target)) {
            (Ok(document), Ok(target)) => {
                document.host_str() == target.host_str() && document.port() == target.port()
            }
            _ => false,
        };
        if same_host {
            self.upgraded_string(target)
        } else {
            target.to_owned()
        }
    }

    /// Parses the URL of a request and upgrades it.
    pub(super) fn request_url(&self, url: &str) -> Option<Url> {
        let mut url = Url::parse(url).ok()?;
        self.upgrade(&mut url);
        Some(url)
    }

    /// Reports whether the URL changed. An explicit port stays; port 80 is already implied.
    pub(super) fn upgrade(&self, url: &mut Url) -> bool {
        let secure = match url.scheme() {
            "http" => "https",
            "ws" => "wss",
            _ => return false,
        };
        self.upgrades_insecure_requests() && !is_loopback(url) && url.set_scheme(secure).is_ok()
    }
}

/// Loopback traffic never leaves the machine, and local servers rarely have certificates.
/// Chrome does not upgrade it either.
fn is_loopback(url: &Url) -> bool {
    let mut url = url.clone();
    url.set_scheme("http").is_ok()
        && Origin::parse(url.as_str()).is_ok_and(|origin| origin.is_potentially_trustworthy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::{FetchRequest, HeaderList, RequestDestination};

    fn policy(value: &str) -> PolicyContainer {
        let mut headers = HeaderList::new();
        headers.append("content-security-policy", value).unwrap();
        PolicyContainer::from_headers("https://example.test/page", &headers).unwrap()
    }

    #[test]
    fn upgrades_http_and_websocket_urls_and_keeps_explicit_ports() {
        let upgrading = policy("default-src 'none'; upgrade-insecure-requests");
        for (from, to) in [
            ("http://cdn.test/a.js?b#c", "https://cdn.test/a.js?b#c"),
            ("http://cdn.test:80/a", "https://cdn.test/a"),
            ("http://cdn.test:8080/a", "https://cdn.test:8080/a"),
            ("ws://cdn.test/socket", "wss://cdn.test/socket"),
            ("https://cdn.test/a", "https://cdn.test/a"),
            (
                "data:text/plain,http://a.test/",
                "data:text/plain,http://a.test/",
            ),
            ("about:blank", "about:blank"),
            ("http://localhost:3000/a", "http://localhost:3000/a"),
            ("http://127.0.0.1/a", "http://127.0.0.1/a"),
            ("ws://[::1]:9000/a", "ws://[::1]:9000/a"),
        ] {
            assert_eq!(upgrading.upgraded_string(from), to);
        }
        let plain = policy("default-src 'none'");
        assert_eq!(
            plain.upgraded_string("http://cdn.test/"),
            "http://cdn.test/"
        );
    }

    #[test]
    fn source_lists_and_mixed_content_rules_see_the_upgraded_url() {
        let lists = "img-src https:; script-src https://cdn.test; connect-src wss:";
        let strict = policy(&format!("{lists}; block-all-mixed-content"));
        let upgrading = policy(&format!(
            "{lists}; block-all-mixed-content; upgrade-insecure-requests"
        ));
        let script = Default::default();
        for (container, allowed) in [(&strict, false), (&upgrading, true)] {
            let image =
                container.check_request(RequestDestination::Image, "http://images.test/a.png", 0);
            assert_eq!(image.is_ok(), allowed);
            assert_eq!(
                container.allows_script_url("script-src-elem", "http://cdn.test/a.js", 0, &script),
                allowed
            );
            assert_eq!(
                container.allows_url("connect-src", "ws://live.test/", 0),
                allowed
            );
        }
        assert!(!upgrading.allows_script_url(
            "script-src-elem",
            "http://other.test/a.js",
            0,
            &script
        ));
    }

    #[test]
    fn ancestors_and_base_urls_are_not_requests() {
        let upgrading = policy(
            "frame-ancestors https://parent.test; base-uri https://example.test; \
             upgrade-insecure-requests",
        );
        assert!(!upgrading.allows_url("frame-ancestors", "http://parent.test/", 0));
        assert!(!upgrading.allows_url("base-uri", "http://example.test/", 0));
    }

    #[test]
    fn a_request_goes_to_the_upgraded_url() {
        let mut request = FetchRequest::subresource(
            "http://images.test/a.png",
            "https://example.test/page",
            RequestDestination::Image,
        )
        .unwrap();
        request.policy = std::sync::Arc::new(policy("upgrade-insecure-requests"));
        request.upgrade_insecure_url().unwrap();
        assert_eq!(request.url.as_str(), "https://images.test/a.png");
        assert!(request.url.is_secure());
    }

    #[test]
    fn page_navigations_upgrade_only_the_same_host() {
        let upgrading = policy("upgrade-insecure-requests");
        let from_page =
            |target| upgrading.upgraded_page_navigation("https://example.test/", target);
        assert_eq!(from_page("http://example.test/b"), "https://example.test/b");
        assert_eq!(from_page("http://other.test/b"), "http://other.test/b");
        assert_eq!(
            from_page("http://example.test:8080/b"),
            "http://example.test:8080/b"
        );
    }

    #[test]
    fn a_meta_policy_upgrades_and_a_nested_client_inherits_it() {
        let mut page = PolicyContainer::default();
        assert_eq!(page.upgraded_string("http://a.test/"), "http://a.test/");
        page.append_meta("https://example.test/", "upgrade-insecure-requests")
            .unwrap();
        assert_eq!(page.upgraded_string("http://a.test/"), "https://a.test/");

        let mut frame = policy("img-src 'self'");
        frame.inherit_upgrade(&page);
        let mut nested = PolicyContainer::default();
        nested.inherit_upgrade(&frame);
        assert_eq!(nested.upgraded_string("http://a.test/"), "https://a.test/");
    }
}
