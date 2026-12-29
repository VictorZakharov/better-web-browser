//! Trusted Types: which text a page that requires them may turn into markup and script.
//! https://w3c.github.io/trusted-types/dist/spec/
use super::*;
use crate::fetch::csp::PolicyContainer;

/// Runs `script` in a page with `policy` and returns the text it leaves in `<output>`.
fn run(policy: &str, script: &str) -> String {
    const URL: &str = "https://example.com/";
    let dom = dom::parse_with_scripting(
        "<!doctype html><body><output></output><div id=box></div><script></script></body>",
        true,
    );
    let code = format!(
        "const refused = action => {{ try {{ action(); return false; }} catch (error) {{ return error.name; }} }};
        const show = (...values) => document.querySelector('output').textContent = values.join('|');
        {script}"
    );
    let script = ScriptInput {
        source_url: URL.into(),
        code,
        node: dom.elements_named("script").next().unwrap(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: true,
    };
    let policy = PolicyContainer::from_serialized_policies(URL, &[policy.to_owned()]).unwrap();
    let mut runtime = ScriptRuntime::new(dom.document.clone(), URL);
    runtime.set_document_policy(std::sync::Arc::new(policy));
    let mut errors = runtime.execute_initial(&[script]).errors;
    errors.extend(
        runtime
            .advance_time(std::time::Duration::from_millis(10), 8)
            .errors,
    );
    assert!(errors.is_empty(), "{errors:?}");
    dom.elements_named("output").next().unwrap().text_content()
}

const REQUIRED: &str = "require-trusted-types-for 'script'";

#[test]
fn a_page_without_the_rule_can_use_strings_and_trusted_values() {
    let shown = run(
        "script-src 'unsafe-inline' 'unsafe-eval'",
        r#"const policy = trustedTypes.createPolicy('p', {
            createHTML: (text, extra) => `<b>${text}${extra}</b>`, createScript: text => text });
        box.innerHTML = '<i>plain</i>';
        const plain = box.innerHTML;
        const html = policy.createHTML('x', 1);
        box.innerHTML = html;
        show(plain, box.innerHTML, html, JSON.stringify(html), html instanceof TrustedHTML,
            eval('1 + 1'), eval(policy.createScript('2 + 2')), eval(html) === html,
            trustedTypes.isHTML(html), trustedTypes.isHTML('<b>'), trustedTypes.isScript(html),
            trustedTypes.isHTML(Object.create(TrustedHTML.prototype)),
            refused(() => policy.createScriptURL('/x')), refused(() => new TrustedHTML()));"#,
    );
    assert_eq!(
        shown,
        "<i>plain</i>|<b>x1</b>|<b>x1</b>|\"<b>x1</b>\"|true|2|4|true|true|false|false|false\
         |TypeError|TypeError"
    );
}

#[test]
fn every_script_sink_refuses_a_string_where_the_rule_applies() {
    for sink in [
        "box.innerHTML = '<b>'",
        "box.outerHTML = '<b>'",
        "box.insertAdjacentHTML('beforeend', '<b>')",
        "box.attachShadow({ mode: 'open' }).innerHTML = '<b>'",
        "document.createRange().createContextualFragment('<b>')",
        "document.write('<b>')",
        "document.writeln('<b>')",
        "document.execCommand('insertHTML', false, '<b>')",
        "new DOMParser().parseFromString('<b>', 'text/html')",
        "Document.parseHTMLUnsafe('<b>')",
        "document.createElement('iframe').srcdoc = '<b>'",
        "document.createElement('script').src = '/x.js'",
        "document.createElement('script').setAttribute('src', '/x.js')",
        "document.createElement('script').setAttributeNS(null, 'src', '/x.js')",
        "{ const a = document.createAttribute('src'); a.value = '/x.js';
           document.createElement('script').setAttributeNode(a); }",
        "document.createElement('script').text = 'x()'",
        "document.createElement('script').textContent = 'x()'",
        "document.createElement('script').innerText = 'x()'",
        "box.setAttribute('onclick', 'x()')",
        "setTimeout('x()', 0)",
        "setInterval('x()', 0)",
        "new Worker('/x.js')",
    ] {
        let shown = run(
            REQUIRED,
            &format!("show(refused(() => {{ {sink}; }}), document.querySelector('b') === null)"),
        );
        assert_eq!(shown, "TypeError|true", "{sink}");
    }
}

#[test]
fn other_attributes_and_text_stay_free_of_the_rule() {
    let shown = run(
        REQUIRED,
        r#"box.setAttribute('title', '<b>'); box.setAttribute('online', '1');
        const image = document.createElement('img'); image.setAttribute('src', 'data:,');
        const link = document.createElement('a'); link.href = '/y';
        box.textContent = '<b>'; box.innerHTML = trustedTypes.emptyHTML;
        show(box.title, image.getAttribute('src'), link.getAttribute('href'), box.childNodes.length);"#,
    );
    assert_eq!(shown, "<b>|data:,|/y|0");
}

#[test]
fn trusted_values_reach_the_sinks_of_a_page_with_the_rule() {
    let shown = run(
        REQUIRED,
        r#"const policy = trustedTypes.createPolicy('p', {
            createHTML: text => text, createScript: text => text, createScriptURL: text => text });
        box.innerHTML = policy.createHTML('<b>1</b>');
        box.insertAdjacentHTML('beforeend', policy.createHTML('<i>2</i>'));
        const script = document.createElement('script');
        script.text = policy.createScript('window.ran = 3');
        document.body.append(script);
        const remote = document.createElement('script');
        remote.src = policy.createScriptURL('/x.js');
        box.setAttribute('onclick', policy.createScript('window.clicked = 4'));
        box.click();
        show(box.innerHTML, window.ran, remote.getAttribute('src'), window.clicked,
            eval(policy.createScript('2 + 3')), refused(() => eval('1')),
            refused(() => new Function('return 1')),
            refused(() => box.innerHTML = policy.createScript('<b>')));"#,
    );
    assert_eq!(
        shown,
        "<b>1</b><i>2</i>|3|/x.js|4|5|EvalError|EvalError|TypeError"
    );
}

#[test]
fn script_text_that_got_in_through_child_nodes_does_not_run() {
    for insert in [
        "script.append('window.ran = true'); document.body.append(script);",
        "document.body.append(script); script.append('window.ran = true');",
        "script.append('window.ran = true'); document.body.append(script.cloneNode(true));",
        "script.append('window.ran = true'); const div = document.createElement('div');
         div.append(script); document.body.append(div.cloneNode(true));",
        "script.append(''); document.body.append(script);
         script.firstChild.data = 'window.ran = true';",
    ] {
        let shown = run(
            REQUIRED,
            &format!("const script = document.createElement('script'); {insert} show(window.ran);"),
        );
        assert_eq!(shown, "", "{insert}");
    }
}

#[test]
fn the_default_policy_decides_on_strings() {
    let shown = run(
        REQUIRED,
        r#"const seen = [];
        trustedTypes.createPolicy('default', {
            createHTML: (text, kind, sink) => { seen.push(kind, sink); return text === 'no' ? null : `<b>${text}</b>`; },
            createScript: text => text.replace('one', '1') });
        box.innerHTML = 'yes';
        const no = refused(() => box.innerHTML = 'no');
        const script = document.createElement('script');
        script.append('window.ran = one'); document.body.append(script);
        show(box.innerHTML, no, seen.join(), eval('one'), window.ran,
            trustedTypes.defaultPolicy.name, refused(() => trustedTypes.createPolicy('default', {})));"#,
    );
    assert_eq!(
        shown,
        "<b>yes</b>|TypeError|TrustedHTML,Element innerHTML,TrustedHTML,Element innerHTML|\
         1|1|default|TypeError"
    );
}

#[test]
fn the_page_can_limit_policy_names_and_hears_about_refusals() {
    let shown = run(
        "trusted-types good; require-trusted-types-for 'script'",
        r#"document.addEventListener('securitypolicyviolation', event => {
            const output = document.querySelector('output');
            output.textContent += `${event.effectiveDirective},${event.blockedURI},${event.sample};`;
        });
        const good = trustedTypes.createPolicy('good', {}).name;
        const results = [good, refused(() => trustedTypes.createPolicy('bad', {})),
            refused(() => trustedTypes.createPolicy('good', {}))];
        refused(() => box.innerHTML = '<b>');
        show(results.join() + ';');"#,
    );
    assert_eq!(
        shown,
        "good,TypeError,TypeError;trusted-types,trusted-types-policy,bad;\
         trusted-types,trusted-types-policy,good;\
         require-trusted-types-for,trusted-types-sink,Element innerHTML|<b>;"
    );
}

#[test]
fn pages_can_ask_which_type_a_member_takes() {
    let shown = run(
        REQUIRED,
        r#"const svg = 'http://www.w3.org/2000/svg';
        show(trustedTypes.getAttributeType('SCRIPT', 'SRC'), trustedTypes.getAttributeType('iframe', 'srcdoc'),
            trustedTypes.getAttributeType('div', 'onclick'), trustedTypes.getAttributeType('div', 'onfoo'),
            trustedTypes.getAttributeType('script', 'href', svg), trustedTypes.getAttributeType('img', 'src'),
            trustedTypes.getPropertyType('div', 'innerHTML'), trustedTypes.getPropertyType('script', 'text'),
            trustedTypes.getPropertyType('div', 'title'));"#,
    );
    assert_eq!(
        shown,
        "TrustedScriptURL|TrustedHTML|TrustedScript||TrustedScriptURL||TrustedHTML|TrustedScript|"
    );
}
