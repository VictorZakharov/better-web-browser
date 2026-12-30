//! Nodes that left the document and that script cannot reach give their registry slot back.
use super::*;

struct Page {
    runtime: ScriptRuntime,
}

impl Page {
    fn new() -> Self {
        let dom = crate::engine::dom::parse_with_scripting(
            "<body><div id=panel></div><script>0</script></body>",
            true,
        );
        let script = dom.elements_named("script").next().unwrap();
        let mut runtime = ScriptRuntime::new(dom.document.clone(), "https://example.com/");
        let outcome = runtime.execute_initial(&[ScriptInput {
            source_url: "https://example.com/#inline".into(),
            code: script.text_content(),
            node: script,
            kind: ScriptKind::Classic,
            fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
            finish_lifecycle: true,
        }]);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        let mut page = Self { runtime };
        page.run("globalThis.panel = document.getElementById('panel')");
        page
    }

    fn run(&mut self, code: &str) {
        let context = self.runtime.context.as_mut().unwrap();
        context.eval(Source::from_bytes(code)).unwrap();
        context.run_jobs().unwrap();
    }

    fn holds(&mut self, condition: &str) {
        self.run(&format!("if (!({condition})) throw new Error('not so')"));
    }

    fn collect(&mut self) {
        let context = self.runtime.context.as_mut().unwrap();
        context.collect_detached_nodes_now().unwrap();
    }

    fn nodes(&self) -> usize {
        self.runtime.host.borrow().nodes.len()
    }
}

#[test]
fn a_panel_can_be_rebuilt_more_often_than_the_node_limit_allows() {
    let mut page = Page::new();
    let mut most = 0;
    // 110,000 nodes, over the limit of 100,000.
    for _ in 0..58 {
        page.runtime.host.borrow_mut().begin_task();
        page.run(
            "for (let i = 0; i < 100; i++) panel.innerHTML = '<p><b>x</b> <i>y</i></p>'.repeat(3) + '<br>'",
        );
        page.runtime
            .context
            .as_mut()
            .unwrap()
            .complete_task()
            .unwrap();
        most = most.max(page.nodes());
    }
    page.holds("panel.childNodes.length === 4");
    assert!(most < 90_000, "{most} nodes");
}

#[test]
fn every_wrapper_of_a_removed_tree_lives_while_script_holds_one() {
    let mut page = Page::new();
    page.run(
        "panel.innerHTML = '<ul><li>one</li><li>two</li></ul>';
         globalThis.clicks = 0;
         (() => {
             const [first, second] = panel.querySelectorAll('li');
             second.note = 'kept';
             second.parentNode.addEventListener('ping', () => clicks++);
             globalThis.held = first;
         })();
         panel.innerHTML = '';",
    );
    // Twice, because the first round of a held tree must not undo anything for the next.
    page.collect();
    page.collect();
    page.holds("held.textContent === 'one' && held.nextSibling.note === 'kept'");
    page.collect();
    page.run(
        "panel.append(held.parentNode); held.dispatchEvent(new Event('ping', {bubbles: true}))",
    );
    page.holds("clicks === 1 && panel.firstChild.lastChild.note === 'kept' && held.isConnected");
}

#[test]
fn a_released_tree_can_join_another_one() {
    let mut page = Page::new();
    page.run(
        "globalThis.left = document.createElement('div');
         globalThis.right = document.createElement('section');
         right.note = 'right';",
    );
    page.collect();
    page.run("left.append(right); right = null");
    page.collect();
    page.holds("left.firstChild.note === 'right'");
}

#[test]
fn a_node_first_seen_after_the_release_keeps_the_tree() {
    let mut page = Page::new();
    page.run(
        "globalThis.held = document.createElement('p');
         held.note = 'parent';
         held.innerHTML = 'text';",
    );
    page.collect();
    // Now only the text is held, and it did not have to exist when the tree was released.
    page.run("held = held.firstChild; held.note = 'text'");
    page.collect();
    page.holds("held.note === 'text' && held.parentNode.note === 'parent'");
}

#[test]
fn shadow_trees_and_template_contents_live_with_their_element() {
    let mut page = Page::new();
    page.run(
        "globalThis.held = document.createElement('div');
         held.attachShadow({mode: 'open'}).innerHTML = '<b></b>';
         held.shadowRoot.firstChild.note = 'shadow';
         held.append(document.createElement('template'));
         held.firstChild.innerHTML = '<i></i>';
         held.firstChild.content.firstChild.note = 'contents';",
    );
    page.collect();
    page.holds("held.shadowRoot.firstChild.note === 'shadow'");
    page.holds("held.firstChild.content.firstChild.note === 'contents'");
    page.run("held = held.shadowRoot.firstChild");
    page.collect();
    page.holds("held.getRootNode().host.firstChild.content.firstChild.note === 'contents'");
}

#[test]
fn unreachable_trees_are_dropped_and_active_elements_are_not() {
    let mut page = Page::new();
    page.collect();
    let before = page.nodes();
    page.run(
        "for (let i = 0; i < 50; i++) {
             const node = document.createElement('div');
             node.innerHTML = '<p>text</p>';
             node.self = node;
             node.onclick = () => node;
         }",
    );
    assert!(page.nodes() >= before + 150);
    page.collect();
    assert_eq!(page.nodes(), before);
    // An image that is still loading reports to its listeners without any other reference.
    page.run("new Image().onload = () => {}");
    page.collect();
    assert_eq!(page.nodes(), before + 1);
}
