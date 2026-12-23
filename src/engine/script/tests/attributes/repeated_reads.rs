//! Script keeps attribute texts until the document changes; no change may go unseen.
use super::*;

fn input(dom: &crate::engine::dom::Dom, code: &str) -> ScriptInput {
    ScriptInput {
        source_url: "https://example.com/#inline".into(),
        code: code.into(),
        node: dom.elements_named("script").next().unwrap(),
        kind: ScriptKind::Classic,
        fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
        finish_lifecycle: false,
    }
}

#[test]
fn repeated_attribute_reads_see_every_kind_of_change() {
    let dom = crate::engine::dom::parse_with_scripting(
        "<body><p id=a class=one data-x-y=1 style='color:red'></p><script></script></body>",
        true,
    );
    let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
    let outcome = runtime.execute_initial(&[input(
        &dom,
        r#"
        globalThis.p=document.getElementById('a');
        const said=[];
        globalThis.read=()=>[p.getAttribute('class'),p.classList.contains('two'),p.hasAttribute('title'),
            p.dataset.xY,p.style.color,[...p.attributes].map(a=>a.name+'='+a.value.replace(/;$/,'')).join(' ')].join('|');
        const step=change=>{change();const first=read();said.push(first);if(read()!==first)throw Error('unstable')};
        step(()=>{});
        step(()=>p.className='two');
        step(()=>p.title='t');
        step(()=>p.removeAttribute('title'));
        step(()=>p.attributes[0].value='b');
        step(()=>p.style.color='blue');
        step(()=>p.dataset.xY='2');
        const kept=p.getAttributeNode('class');
        step(()=>p.removeAttributeNode(kept));
        kept.value='three';
        said.push(kept.value);
        step(()=>p.setAttributeNode(kept));
        const other=document.createElement('i');
        other.setAttribute('CLASS','x');said.push(other.getAttribute('class'));
        other.outerHTML;const host=document.createElement('div');host.innerHTML='<b class=y></b>';
        said.push(host.firstChild.getAttribute('class'));
        document.body.dataset.result=said.join('\n');
        "#,
    )]);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    let body = dom.elements_named("body").next().unwrap();
    let expected = [
        "one|false|false|1|red|id=a class=one data-x-y=1 style=color:red",
        "two|true|false|1|red|id=a class=two data-x-y=1 style=color:red",
        "two|true|true|1|red|id=a class=two data-x-y=1 style=color:red title=t",
        "two|true|false|1|red|id=a class=two data-x-y=1 style=color:red",
        "two|true|false|1|red|id=b class=two data-x-y=1 style=color:red",
        "two|true|false|1|blue|id=b class=two data-x-y=1 style=color: blue",
        "two|true|false|2|blue|id=b class=two data-x-y=2 style=color: blue",
        "|false|false|2|blue|id=b data-x-y=2 style=color: blue",
        "three",
        "three|false|false|2|blue|id=b data-x-y=2 style=color: blue class=three",
        "x",
        "y",
    ];
    assert_eq!(
        body.attr("data-result")
            .unwrap()
            .split('\n')
            .collect::<Vec<_>>(),
        expected
    );
    // The browser changes attributes too, between two script tasks.
    dom.elements_named("p")
        .next()
        .unwrap()
        .set_attr("class", "native");
    let outcome = runtime.execute_initial(&[input(
        &dom,
        "document.body.dataset.result=read().split('|')[0]+p.attributes.class.value",
    )]);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(body.attr("data-result").as_deref(), Some("nativenative"));
}
