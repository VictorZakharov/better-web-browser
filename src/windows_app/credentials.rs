//! Browser-owned Web Authentication: which site asked, and one system prompt at a time.
//!
//! The private keys stay with Windows Hello, a phone or a security key. The browser vouches for
//! the site: it takes the origin from its own record of the document, never from the renderer.
//! https://www.w3.org/TR/webauthn-3/#sctn-createCredential

mod dispatch;
mod native;

use super::tabs::TabId;
use better_web_browser::fetch::{FetchUrl, Origin};
use better_web_browser::renderer_protocol::{Base64Bytes, CredentialError, DocumentId};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

type RequestKey = (TabId, DocumentId, u64);

#[derive(Default)]
pub(super) struct CredentialService {
    active: Arc<Mutex<HashMap<RequestKey, native::Cancellation>>>,
    /// Documents that have shown a prompt. A further one needs the user to act on the page first,
    /// so a page cannot answer every dismissal with another prompt.
    prompted: HashSet<(TabId, DocumentId)>,
}

impl CredentialService {
    fn active(&self) -> MutexGuard<'_, HashMap<RequestKey, native::Cancellation>> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn cancel(&self, wanted: impl Fn(&RequestKey) -> bool) {
        for (key, cancellation) in self.active().iter() {
            if wanted(key) {
                cancellation.cancel();
            }
        }
    }

    fn retire_tab(&mut self, tab: TabId) {
        self.cancel(|key| key.0 == tab);
        self.prompted.retain(|(owner, _)| *owner != tab);
    }
}

/// The relying party ID for a request from this origin: the page's own host, or a parent domain
/// it names that someone can register.
/// https://html.spec.whatwg.org/multipage/browsers.html#is-a-registrable-domain-suffix-of-or-is-equal-to
fn relying_party(origin: &Origin, requested: Option<&str>) -> Result<String, CredentialError> {
    let url = FetchUrl::parse(&origin.serialize()).map_err(|_| CredentialError::Security)?;
    let host = url
        .parsed()
        .map(|parsed| parsed.host.to_ascii_lowercase())
        .filter(|host| {
            !host.is_empty()
                && host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_err()
        })
        .ok_or(CredentialError::Security)?;
    let Some(requested) = requested.filter(|requested| *requested != host) else {
        return Ok(host);
    };
    let is_parent = host
        .strip_suffix(requested)
        .is_some_and(|rest| rest.ends_with('.'));
    let can_be_registered =
        psl2::lookup(requested).is_some_and(|domain| !domain.is_public_suffix());
    (is_parent && can_be_registered)
        .then(|| requested.to_owned())
        .ok_or(CredentialError::Security)
}

/// The client data that the authenticator signs, in the exact form the specification fixes.
/// https://www.w3.org/TR/webauthn-3/#clientdatajson-serialization
fn client_data(kind: &str, challenge: &Base64Bytes, origin: &Origin) -> Vec<u8> {
    let json = |value: &str| serde_json::to_string(value).unwrap_or_default();
    let challenge = serde_json::to_string(challenge).unwrap_or_default();
    let origin = json(&origin.serialize());
    format!(r#"{{"type":"{kind}","challenge":{challenge},"origin":{origin},"crossOrigin":false}}"#)
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party(origin: &str, requested: Option<&str>) -> Result<String, CredentialError> {
        relying_party(&Origin::parse(origin).unwrap(), requested)
    }

    #[test]
    fn a_site_can_only_name_itself_or_a_registrable_parent() {
        let login = "https://login.example.co.uk/";
        assert_eq!(party(login, None).as_deref(), Ok("login.example.co.uk"));
        for allowed in ["login.example.co.uk", "example.co.uk"] {
            assert_eq!(party(login, Some(allowed)).as_deref(), Ok(allowed));
        }
        for refused in [
            "co.uk",
            "uk",
            "",
            "ample.co.uk",
            "other.example.co.uk",
            "www.login.example.co.uk",
            "example.com",
            ".example.co.uk",
        ] {
            assert_eq!(
                party(login, Some(refused)),
                Err(CredentialError::Security),
                "{refused}"
            );
        }
        // Hosting domains whose customers do not trust each other are public suffixes too.
        assert!(party("https://me.github.io/", Some("github.io")).is_err());
        assert_eq!(
            party("http://localhost:8080/", None).as_deref(),
            Ok("localhost")
        );
        assert!(party("http://127.0.0.1:8080/", None).is_err());
        assert!(party("http://[::1]:8080/", None).is_err());
    }

    #[test]
    fn client_data_has_the_specified_bytes() {
        let origin = Origin::parse("https://example.com:8443/path").unwrap();
        let data = client_data("webauthn.get", &Base64Bytes(vec![0xfb, 0xff, 0]), &origin);
        assert_eq!(
            String::from_utf8(data).unwrap(),
            r#"{"type":"webauthn.get","challenge":"-_8A","origin":"https://example.com:8443","crossOrigin":false}"#
        );
    }

    #[test]
    fn leaving_a_page_allows_its_next_document_a_first_prompt() {
        let mut service = CredentialService::default();
        let (tab, document) = (TabId::first(), DocumentId::new(1).unwrap());
        assert!(service.prompted.insert((tab, document)));
        service.retire_tab(tab);
        assert!(service.prompted.is_empty());
    }
}
