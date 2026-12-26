//! Service worker registrations: which pages they cover, and how they are kept between runs.
//! The browser process owns them; `windows_app::worker_services` runs the workers.
//! https://w3c.github.io/ServiceWorker/

mod store;

pub use store::{RegistrationStore, StoredRegistration, StoredScript, StoredWorker};

use url::Url;

/// The scripts of one worker, with everything it imports.
pub const MAX_WORKER_SCRIPT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_REGISTRATIONS_PER_ORIGIN: usize = 64;

/// Why a script or a scope cannot be registered, as the name and text of a DOM exception.
pub type RegistrationError = (&'static str, String);

/// Checks a script URL and returns the scope, which defaults to the script's directory.
/// https://w3c.github.io/ServiceWorker/#start-register
pub fn registration_scope(
    client: &str,
    script: &str,
    scope: Option<&str>,
) -> Result<String, RegistrationError> {
    let parse = |value: &str| {
        Url::parse(value).map_err(|error| ("TypeError", format!("Invalid URL: {error}")))
    };
    let (client, script) = (parse(client)?, parse(script)?);
    let mut scope = match scope {
        Some(scope) => parse(scope)?,
        None => script
            .join("./")
            .map_err(|error| ("TypeError", error.to_string()))?,
    };
    scope.set_fragment(None);
    for url in [&script, &scope] {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(("TypeError", "A service worker needs an HTTP URL".into()));
        }
        let path = url.path().to_ascii_lowercase();
        if path.contains("%2f") || path.contains("%5c") {
            return Err((
                "TypeError",
                "The URL has an escaped slash in its path".into(),
            ));
        }
        if url.origin() != client.origin() {
            return Err((
                "SecurityError",
                "A service worker's script and scope must be same-origin".into(),
            ));
        }
    }
    Ok(scope.into())
}

/// Whether a script may control this scope: its own directory, or the path its server allows.
/// https://w3c.github.io/ServiceWorker/#update-algorithm (the "scope match" steps)
pub fn scope_is_allowed(script: &str, scope: &str, allowed_header: Option<&str>) -> bool {
    let (Ok(script), Ok(scope)) = (Url::parse(script), Url::parse(scope)) else {
        return false;
    };
    let Ok(widest) = script.join(allowed_header.unwrap_or("./")) else {
        return false;
    };
    widest.origin() == scope.origin() && scope.path().starts_with(widest.path())
}

/// The longest scope that covers a URL.
/// https://w3c.github.io/ServiceWorker/#scope-match-algorithm
pub fn longest_match<'a>(scopes: impl Iterator<Item = &'a str>, url: &str) -> Option<&'a str> {
    let url = url.split('#').next().unwrap_or(url);
    scopes
        .filter(|scope| url.starts_with(scope))
        .max_by_key(|scope| scope.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.test/app/page";

    #[test]
    fn the_default_scope_is_the_scripts_directory() {
        let scope = |script, scope| registration_scope(PAGE, script, scope);
        assert_eq!(
            scope("https://example.test/app/sw.js?v=1", None).unwrap(),
            "https://example.test/app/"
        );
        assert_eq!(
            scope(
                "https://example.test/sw.js",
                Some("https://example.test/a#b")
            )
            .unwrap(),
            "https://example.test/a"
        );
    }

    #[test]
    fn unsafe_scripts_and_scopes_are_refused() {
        let name = |script, scope| registration_scope(PAGE, script, scope).unwrap_err().0;
        assert_eq!(name("https://other.test/sw.js", None), "SecurityError");
        assert_eq!(
            name("https://example.test/sw.js", Some("https://other.test/")),
            "SecurityError"
        );
        assert_eq!(name("https://example.test/a%2Fsw.js", None), "TypeError");
        assert_eq!(name("https://example.test/a%5csw.js", None), "TypeError");
        assert_eq!(name("data:text/javascript,1", None), "TypeError");
    }

    #[test]
    fn a_script_controls_its_own_directory_unless_its_server_says_more() {
        let script = "https://example.test/app/sw.js";
        let allowed = |scope, header| scope_is_allowed(script, scope, header);
        assert!(allowed("https://example.test/app/", None));
        assert!(allowed("https://example.test/app/deep/", None));
        assert!(!allowed("https://example.test/", None));
        assert!(allowed("https://example.test/", Some("/")));
        assert!(!allowed(
            "https://example.test/",
            Some("https://other.test/")
        ));
    }

    #[test]
    fn the_longest_scope_wins_and_fragments_do_not_count() {
        let scopes = ["https://a.test/", "https://a.test/app/", "https://b.test/"];
        let matched = |url| longest_match(scopes.into_iter(), url);
        assert_eq!(
            matched("https://a.test/app/x#y"),
            Some("https://a.test/app/")
        );
        assert_eq!(matched("https://a.test/app"), Some("https://a.test/"));
        assert_eq!(matched("https://c.test/"), None);
    }
}
