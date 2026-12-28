use super::*;
fn policy(values: &[&str]) -> PolicyContainer {
    let mut headers = HeaderList::new();
    for value in values {
        headers.append("content-security-policy", value).unwrap();
    }
    PolicyContainer::from_headers("https://example.test/doc", &headers).unwrap()
}
#[test]
fn directives_use_correct_fallback_and_intersect_multiple_policies() {
    let policies = policy(&[
        "default-src 'none'; script-src 'self' 'unsafe-inline'; child-src https://child.test; form-action https://submit.test",
        "script-src https://example.test/a/",
    ]);
    assert!(policies.allows_url("script-src-elem", "https://example.test/a/main.js", 0));
    assert!(!policies.allows_url("script-src-elem", "https://example.test/b/main.js", 0));
    assert!(!policies.allows_inline(false));
    assert!(!policies.allows_eval());
    assert!(policies.allows_url("frame-src", "https://child.test/frame", 0));
    assert!(!policies.allows_url("connect-src", "https://example.test/", 0));
    assert!(policies.allows_url("base-uri", "https://other.test/", 0));
    assert!(!policies.allows_url("form-action", "https://other.test/", 0));
}

#[test]
fn worker_src_uses_its_own_directive_then_child_script_and_default_fallbacks() {
    let destination = RequestDestination::Worker;
    let url = "https://workers.example.test/entry.js";
    for directive in ["worker-src", "child-src", "script-src", "default-src"] {
        let allowed = policy(&[&format!("{directive} https://workers.example.test")]);
        assert!(
            allowed.check_request(destination, url, 0).is_ok(),
            "{directive}"
        );
        assert!(
            allowed
                .check_request(destination, "https://other.example.test/entry.js", 0)
                .is_err(),
            "{directive}"
        );
    }
    let override_policy = policy(&[
        "worker-src 'none'; child-src https://workers.example.test; script-src https://workers.example.test",
    ]);
    assert!(override_policy.check_request(destination, url, 0).is_err());
    let no_worker_restriction = policy(&["connect-src 'none'"]);
    assert!(
        no_worker_restriction
            .check_request(destination, url, 0)
            .is_ok()
    );
}
#[test]
fn duplicate_directives_keep_first_and_comma_policies_intersect() {
    let policies =
        policy(&["script-src 'none'; script-src 'unsafe-inline', connect-src https://api.test"]);
    assert!(!policies.allows_inline(false));
    assert!(policies.allows_url("connect-src", "https://api.test/x", 0));
    assert!(!policies.allows_url("connect-src", "https://other.test/", 0));
}
#[test]
fn source_matching_preserves_scheme_host_port_path_and_redirect_rules() {
    let policies = policy(&[
        "connect-src https://*.example.test:8443/a/%62/ http://upgrade.test https://exact.test/file",
    ]);
    for allowed in [
        "https://sub.example.test:8443/a/b/c",
        "https://upgrade.test/",
        "https://exact.test/file",
    ] {
        assert!(policies.allows_url("connect-src", allowed, 0), "{allowed}");
    }
    for denied in [
        "http://sub.example.test:8443/a/b/c",
        "https://example.test:8443/a/b/c",
        "https://sub.example.test/a/b/c",
        "https://sub.example.test:8443/a%2fb/c",
        "https://exact.test/file2",
        "https://exact.test/file/more",
    ] {
        assert!(!policies.allows_url("connect-src", denied, 0), "{denied}");
    }
    assert!(policies.allows_url("connect-src", "https://exact.test/redirect", 1));
    assert!(!policies.allows_url("connect-src", "https://other.test/redirect", 1));
}
#[test]
fn connect_src_self_matches_secure_websocket_but_not_foreign_or_downgraded_hosts() {
    let secure = policy(&["connect-src 'self'"]);
    assert!(secure.allows_url("connect-src", "wss://example.test/socket", 0));
    assert!(!secure.allows_url("connect-src", "ws://example.test/socket", 0));
    assert!(!secure.allows_url("connect-src", "wss://other.test/socket", 0));
    assert!(!secure.allows_url("connect-src", "wss://example.test:8443/socket", 0));

    let mut headers = HeaderList::new();
    headers
        .append("content-security-policy", "connect-src 'self'")
        .unwrap();
    let insecure = PolicyContainer::from_headers("http://example.test/", &headers).unwrap();
    assert!(insecure.allows_url("connect-src", "ws://example.test/socket", 0));
    assert!(insecure.allows_url("connect-src", "wss://example.test/socket", 0));
}
#[test]
fn known_unsupported_enforcement_directives_refuse_policy_instead_of_bypassing_it() {
    for value in [
        "require-trusted-types-for 'script'",
        "sandbox allow-scripts",
    ] {
        let mut headers = HeaderList::new();
        headers.append("content-security-policy", value).unwrap();
        assert!(
            PolicyContainer::from_headers("https://example.test/", &headers).is_err(),
            "{value}"
        );
    }
}

#[test]
fn valid_source_siblings_survive_unsupported_tokens_and_hash_sources() {
    let url = "https://example.test/page";
    let mut policies =
        policy(&["script-src 'self' 'sha256-aGVsbG8=' invalid?source; future-directive ignored"]);
    assert!(policies.allows_url("script-src-elem", "https://example.test/app.js", 0));
    assert!(!policies.allows_url("script-src-elem", "https://other.test/app.js", 0));
    assert!(!policies.allows_inline(false));
    policies
        .append_meta(url, "img-src 'self' invalid?source; future-directive x")
        .unwrap();
    assert!(policies.allows_url("img-src", "https://example.test/image.png", 0));
    assert!(!policies.allows_url("img-src", "https://other.test/image.png", 0));
    policies
        .append_meta(url, "connect-src invalid?source")
        .unwrap();
    assert!(!policies.allows_url("connect-src", "https://example.test/api", 0));
}

#[test]
fn parses_nonce_strict_dynamic_and_reporting_without_relaxing_enforcement() {
    let policy = policy(&[
        "script-src 'report-sample' 'nonce-AbC123=' 'unsafe-inline' 'strict-dynamic' https: 'unsafe-eval'; object-src 'none'; base-uri 'self'; report-uri https://reports.example.test/csp",
    ]);
    assert!(!policy.allows_inline(false));
    assert!(policy.allows_inline_with_nonce(false, Some("AbC123=")));
    assert!(!policy.allows_url("script-src-elem", "https://cdn.example.test/app.js", 0));
    assert!(policy.allows_script_url(
        "script-src-elem",
        "https://cdn.example.test/app.js",
        0,
        &ScriptSource {
            nonce: Some("AbC123=".into()),
            parser_inserted: true,
        },
    ));
    assert!(policy.allows_eval());
    assert!(!policy.allows_url("object-src", "https://example.test/plugin", 0));
    assert!(policy.allows_url("base-uri", "https://example.test/path", 0));
}

fn strict_policy() -> PolicyContainer {
    PolicyContainer {
        inherited_upgrade: false,
        policies: vec![Policy {
            upgrade_insecure: false,
            origin: url::Url::parse("https://example.test/").unwrap(),
            serialized:
                "script-src 'report-sample' 'nonce-AbC123=' 'unsafe-inline' 'strict-dynamic' https:"
                    .into(),
            directives: HashMap::from([(
                "script-src".into(),
                vec![
                    "'report-sample'".into(),
                    "'nonce-AbC123='".into(),
                    "'unsafe-inline'".into(),
                    "'strict-dynamic'".into(),
                    "https:".into(),
                ],
            )]),
            mixed_content: false,
        }],
    }
}

#[test]
fn inline_violations_preserve_each_enforcing_policy_and_sample_permission() {
    let container = policy(&[
        "script-src 'unsafe-inline'",
        "script-src 'report-sample' 'nonce-allowed'",
        "default-src 'none'",
    ]);
    let blocked = container.inline_script_violations(None);
    assert_eq!(blocked.len(), 2);
    assert_eq!(
        blocked[0].original_policy,
        "script-src 'report-sample' 'nonce-allowed'"
    );
    assert!(blocked[0].report_sample);
    assert_eq!(blocked[1].original_policy, "default-src 'none'");
    assert!(!blocked[1].report_sample);
    assert_eq!(container.inline_script_violations(Some("allowed")).len(), 1);
}

#[test]
fn external_script_violations_share_exact_admission_rules() {
    let container = policy(&[
        "script-src https://cdn.example.test",
        "script-src 'nonce-permitted'",
        "default-src 'none'",
    ]);
    let url = "https://cdn.example.test/app.js";
    let source = ScriptSource::default();
    let violations = container.script_url_violations("script-src-elem", url, 0, &source);
    assert_eq!(violations.len(), 2);
    assert_eq!(
        violations[0].original_policy,
        "script-src 'nonce-permitted'"
    );
    assert_eq!(violations[1].original_policy, "default-src 'none'");
    assert!(!container.allows_script_url("script-src-elem", url, 0, &source));

    let allowed = policy(&["script-src 'nonce-permitted'"]);
    let nonce_source = ScriptSource {
        nonce: Some("permitted".into()),
        parser_inserted: true,
    };
    assert!(
        allowed
            .script_url_violations("script-src-elem", url, 0, &nonce_source)
            .is_empty()
    );
    assert!(allowed.allows_script_url("script-src-elem", url, 0, &nonce_source));
}

#[test]
fn strict_dynamic_requires_a_nonce_for_parser_scripts_and_ignores_hosts() {
    let policy = strict_policy();
    let url = "https://cdn.example.test/app.js";
    assert!(!policy.allows_script_url("script-src-elem", url, 0, &ScriptSource::default()));
    assert!(!policy.allows_url("script-src-elem", url, 0));
    assert!(policy.allows_script_url(
        "script-src-elem",
        url,
        0,
        &ScriptSource {
            nonce: Some("AbC123=".into()),
            parser_inserted: true,
        },
    ));
    assert!(!policy.allows_script_url(
        "script-src-elem",
        url,
        0,
        &ScriptSource {
            nonce: Some("abc123=".into()),
            parser_inserted: true,
        },
    ));
    assert!(policy.allows_script_url(
        "script-src-elem",
        url,
        0,
        &ScriptSource {
            nonce: None,
            parser_inserted: false,
        },
    ));
    assert!(!policy.allows_script_url(
        "script-src-elem",
        "http://cdn.example.test/app.js",
        0,
        &ScriptSource {
            nonce: None,
            parser_inserted: true,
        },
    ));
}

#[test]
fn nonce_disables_unsafe_inline_but_authorizes_matching_script_element() {
    let policy = strict_policy();
    assert!(!policy.allows_inline(false));
    assert!(!policy.allows_inline(true));
    assert!(policy.allows_inline_with_nonce(false, Some("AbC123=")));
    assert!(!policy.allows_inline_with_nonce(false, Some("abc123=")));
    assert!(!policy.allows_inline_with_nonce(true, Some("AbC123=")));
}

#[test]
fn style_hash_source_does_not_reenable_unsafe_inline_without_style_admission() {
    let hashed = policy(&["style-src 'unsafe-inline' 'sha256-aGVsbG8='"]);
    assert!(!hashed.allows_style_inline());
    let plain = policy(&["style-src 'unsafe-inline'"]);
    assert!(plain.allows_style_inline());
}

#[test]
fn meta_policy_only_tightens_response_policy_and_ignores_forbidden_directives() {
    let mut policies = policy(&["img-src https://images.example.test"]);
    policies
        .append_meta(
            "https://example.test/page",
            "script-src 'none'; img-src 'self'; frame-ancestors 'none'; sandbox; report-uri /report",
        )
        .unwrap();
    assert!(!policies.allows_inline(false));
    assert!(!policies.allows_url("img-src", "https://images.example.test/a.png", 0));
    assert!(!policies.allows_url("img-src", "https://example.test/a.png", 0));
    assert!(!policies.checks_ancestors());
    assert_eq!(policies.serialized_policies().count(), 2);
}

#[test]
fn invalid_meta_policy_does_not_replace_previous_policy() {
    let mut policies = policy(&["script-src 'none'"]);
    assert!(
        policies
            .append_meta("invalid URL", "img-src 'self'")
            .is_err()
    );
    assert_eq!(policies.serialized_policies().count(), 1);
    assert!(!policies.allows_inline(false));
}

#[test]
fn resource_hints_use_each_policys_explicit_fetch_source_union() {
    let cdn = "https://cdn.test/";
    let mut policies = policy(&["default-src 'none'; img-src https://cdn.test"]);
    assert!(policies.allows_resource_hint(cdn));
    assert!(!policies.allows_resource_hint("https://elsewhere.test/"));
    policies
        .append_meta(
            "https://example.test/page",
            "default-src 'none'; font-src https://cdn.test",
        )
        .unwrap();
    assert!(policies.allows_resource_hint(cdn));
    policies
        .append_meta("https://example.test/page", "default-src 'none'")
        .unwrap();
    assert!(!policies.allows_resource_hint(cdn));
}

#[test]
fn resource_hints_without_default_src_are_unrestricted_by_other_fetch_lists() {
    let policies = policy(&["connect-src 'none'"]);
    assert!(policies.allows_resource_hint("https://cdn.test/"));
    let policies = policy(&["default-src 'self'"]);
    assert!(!policies.allows_resource_hint("https://example.test/"));
}
