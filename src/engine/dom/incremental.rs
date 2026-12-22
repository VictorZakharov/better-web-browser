//! A resumable tree builder. Script end tags are execution boundaries, not discarded tokens.
//! https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-incdata
use super::{Dom, NodeRef, budget, document::chunk_end};
use crate::limits::{MAX_DOM_NODES, MAX_HTML_INPUT_BYTES, bounded_utf8_prefix};
use html5ever::TokenizerResult;
use html5ever::buffer_queue::BufferQueue;
pub(super) mod driver;
mod writes;

pub(crate) enum ParserStep {
    Script(NodeRef),
    CustomElement(NodeRef),
    CspMeta(NodeRef),
    Encoding(String),
    NeedInput,
    End,
}

pub(crate) struct HtmlParser {
    parser: driver::Driver,
    source: String,
    cursor: usize,
    ended: bool,
    eof: bool,
    waiting: bool,
    received: usize,
    write_inputs: Vec<BufferQueue>,
    write_prefix: BufferQueue,
    written_bytes: usize,
}

impl HtmlParser {
    pub(crate) fn new(source: &str) -> Self {
        let (source, truncated) = bounded_utf8_prefix(source, MAX_HTML_INPUT_BYTES);
        let dom = Dom {
            observable_parser: true,
            allow_declarative_shadow_roots: true,
            pending_shadowrootmode_spelling: Default::default(),
            document_registry_is_null: false,
            ..Default::default()
        };
        let parser = driver::Driver::new(dom, true);
        if truncated {
            parser
                .tokenizer
                .sink
                .builder
                .sink
                .errors
                .borrow_mut()
                .push(format!(
                    "safety limit: HTML input was truncated at {MAX_HTML_INPUT_BYTES} bytes"
                ));
        }
        Self {
            parser,
            source: source.to_owned(),
            cursor: 0,
            ended: false,
            eof: true,
            waiting: false,
            received: source.len(),
            write_inputs: Vec::new(),
            write_prefix: BufferQueue::default(),
            written_bytes: 0,
        }
    }

    pub(crate) fn streaming() -> Self {
        let mut parser = Self::new("");
        parser.eof = false;
        parser
    }

    /// Script-created input reuses the Document and its node allocator, not a fragment sink.
    pub(crate) fn for_document(document: NodeRef) -> Self {
        let mut parser = Self::streaming();
        let dom = Dom {
            identity: document.identity.clone(),
            document,
            errors: Default::default(),
            quirks_mode: std::cell::Cell::new(html5ever::tree_builder::QuirksMode::NoQuirks),
            observable_parser: true,
            allow_declarative_shadow_roots: true,
            pending_shadowrootmode_spelling: Default::default(),
            document_registry_is_null: false,
            parser_mutations: Default::default(),
            parser_render_changes: Default::default(),
            parser_elements: Default::default(),
            parser_csp_meta: Default::default(),
            parser_depth_check: std::cell::Cell::new(false),
            resolved_nodes: Default::default(),
        };
        parser.parser = driver::Driver::new(dom, true);
        parser
    }

    pub(crate) fn append(&mut self, source: &str, eof: bool) -> Result<(), String> {
        if self.eof || self.ended {
            return Err("HTML input arrived after EOF".into());
        }
        self.received = self.received.saturating_add(source.len());
        if self.received > MAX_HTML_INPUT_BYTES {
            return Err("HTML input exceeded the document byte limit".into());
        }
        self.source.push_str(source);
        self.eof = eof;
        self.waiting = false;
        Ok(())
    }

    pub(crate) fn runnable(&self) -> bool {
        !self.ended && !self.waiting
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended
    }

    pub(crate) fn dom(&self) -> &Dom {
        &self.parser.tokenizer.sink.builder.sink
    }

    pub(crate) fn advance(&mut self) -> ParserStep {
        if self.ended {
            return ParserStep::End;
        }
        self.restore_write_prefix();
        loop {
            if self.dom().identity.allocated_nodes() >= MAX_DOM_NODES {
                self.dom().errors.borrow_mut().push(format!(
                    "safety limit: HTML parsing stopped at {MAX_DOM_NODES} allocated nodes"
                ));
                self.parser.input_buffer.replace_with(Default::default());
                self.cursor = self.source.len();
                self.eof = true;
                break;
            }
            let (token, more) = self.feed_bounded(&self.parser.input_buffer);
            match token {
                TokenizerResult::Script(step) => {
                    if self.enforce_limits() {
                        self.parser.input_buffer.replace_with(Default::default());
                        self.cursor = self.source.len();
                        self.eof = true;
                    }
                    return step;
                }
                TokenizerResult::Done => {}
                TokenizerResult::EncodingIndicator(label) => {
                    return ParserStep::Encoding(label.to_string());
                }
            }
            // Ancestor-walking mutations must not build an adversarially deep chain until EOF.
            if self.enforce_limits() {
                self.parser.input_buffer.replace_with(Default::default());
                self.cursor = self.source.len();
                self.eof = true;
                break;
            }
            if more {
                continue;
            }
            if self.cursor == self.source.len() {
                self.source.clear();
                self.cursor = 0;
                if !self.eof {
                    // Exhausting a network chunk is not HTML EOF: retain tokenizer state,
                    // open elements, and incomplete character references until more input.
                    self.waiting = true;
                    return ParserStep::NeedInput;
                }
                break;
            }
            let end = chunk_end(&self.source, self.cursor);
            self.parser
                .input_buffer
                .push_back(self.source[self.cursor..end].into());
            self.cursor = end;
        }
        self.parser.tokenizer.end();
        self.enforce_limits();
        self.source.clear();
        self.ended = true;
        ParserStep::End
    }

    /// Enforces the node and depth budgets on the whole tree. Walking a large document after
    /// every chunk made parsing quadratic in its size, so the walk runs only when an insertion
    /// may have exceeded the depth budget (`Dom::parser_insert`) or once the allocator has
    /// reached the node budget, which the tree cannot exceed before then.
    fn enforce_limits(&self) -> bool {
        if !self.dom().parser_depth_check.replace(false)
            && self.dom().identity.allocated_nodes() < MAX_DOM_NODES
        {
            return false;
        }
        let report = budget::enforce(self.dom());
        if report.removed_nodes > 0 || report.depth_limited {
            let message = format!(
                "safety limit: DOM was truncated to {MAX_DOM_NODES} nodes and depth {}",
                crate::limits::MAX_DOM_DEPTH
            );
            let mut errors = self.dom().errors.borrow_mut();
            if !errors.contains(&message) {
                errors.push(message);
            }
        }
        report.removed_nodes > 0 || report.depth_limited
    }
}

#[cfg(test)]
mod budget_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::dom::Node;

    #[test]
    fn network_boundaries_preserve_tags_entities_crlf_and_script_pauses() {
        let source = "<!doctype html><p id=x>A&amp;B\r\nC</p><script>one</script><div>tail</div>";
        let mut parser = HtmlParser::streaming();
        let mut scripts = Vec::new();
        for character in source.chars() {
            parser.append(&character.to_string(), false).unwrap();
            loop {
                match parser.advance() {
                    ParserStep::Script(node) => scripts.push(node.text_content()),
                    ParserStep::NeedInput => break,
                    ParserStep::Encoding(_) => {}
                    ParserStep::CustomElement(_) => panic!("test has no custom element registry"),
                    ParserStep::CspMeta(_) => panic!("test has no CSP meta element"),
                    ParserStep::End => panic!("chunk exhaustion finalized HTML"),
                }
            }
            assert!(!parser.runnable());
        }
        assert_eq!(scripts, ["one"]);
        assert_eq!(
            parser
                .dom()
                .elements_named("p")
                .next()
                .unwrap()
                .text_content(),
            "A&B\nC"
        );
        parser.append("", true).unwrap();
        assert!(matches!(parser.advance(), ParserStep::End));
        assert!(parser.append("late", false).is_err());
    }

    #[test]
    fn incomplete_script_waits_for_network_eof_before_becoming_inert() {
        let mut parser = HtmlParser::streaming();
        parser.append("<script>unfinished", false).unwrap();
        assert!(matches!(parser.advance(), ParserStep::NeedInput));
        assert!(
            !parser
                .dom()
                .elements_named("script")
                .next()
                .unwrap()
                .element()
                .unwrap()
                .script_started
                .get()
        );
        parser.append("", true).unwrap();
        assert!(matches!(parser.advance(), ParserStep::End));
        assert!(
            parser
                .dom()
                .elements_named("script")
                .next()
                .unwrap()
                .element()
                .unwrap()
                .script_started
                .get()
        );
    }

    #[test]
    fn script_boundary_preserves_tokenizer_state_and_node_identity() {
        let mut parser = HtmlParser::new(
            "<!doctype html><div id=parent><!-- <script>not code</script> --><script>first</script><b id=tail>tail</b></div>",
        );
        let ParserStep::Script(script) = parser.advance() else {
            panic!("missing script pause")
        };
        assert_eq!(script.text_content(), "first");
        let parent = script.parent().unwrap();
        assert!(parser.dom().elements_named("b").next().is_none());
        parser
            .begin_write("<i id=written>inserted</i>".into())
            .unwrap();
        parser.end_write();
        assert!(matches!(parser.advance(), ParserStep::End));
        let children = parent.children.borrow();
        assert!(children.iter().any(|child| child.id() == script.id()));
        let written = children
            .iter()
            .position(|child| child.attr("id").as_deref() == Some("written"))
            .unwrap();
        let tail = children
            .iter()
            .position(|child| child.attr("id").as_deref() == Some("tail"))
            .unwrap();
        assert!(written < tail);
        assert!(matches!(parser.advance(), ParserStep::End));
    }

    #[test]
    fn meta_csp_checkpoint_precedes_following_hint_and_script() {
        let mut parser = HtmlParser::new(
            "<head><script>before()</script><meta http-equiv='Content-Security-Policy' \
             content=\"default-src 'none'\"><link rel=preconnect href='https://cdn.test'>\
             <script>after()</script></head>",
        );
        let ParserStep::Script(first) = parser.advance() else {
            panic!("missing script before CSP meta");
        };
        assert_eq!(first.text_content(), "before()");
        let ParserStep::CspMeta(meta) = parser.advance() else {
            panic!("meta CSP did not establish a parser checkpoint");
        };
        assert_eq!(meta.attr("content").as_deref(), Some("default-src 'none'"));
        assert!(parser.dom().elements_named("link").next().is_none());
        let ParserStep::Script(second) = parser.advance() else {
            panic!("missing script after CSP meta");
        };
        assert_eq!(second.text_content(), "after()");
    }

    #[test]
    fn incomplete_script_at_eof_is_inert_and_quirks_mode_survives_pauses() {
        let mut parser = HtmlParser::new("<script>first</script><script>unfinished");
        assert!(matches!(parser.advance(), ParserStep::Script(_)));
        assert_eq!(
            parser.dom().quirks_mode.get(),
            html5ever::tree_builder::QuirksMode::Quirks
        );
        assert!(matches!(parser.advance(), ParserStep::End));
        let scripts = parser.dom().elements_named("script").collect::<Vec<_>>();
        assert!(scripts[1].element().unwrap().script_started.get());
    }

    #[test]
    fn parser_keeps_existing_node_and_depth_safety_limits() {
        let mut parser = HtmlParser::new(&format!(
            "{}end{}",
            "<div>".repeat(MAX_DOM_NODES),
            "</div>".repeat(MAX_DOM_NODES)
        ));
        assert!(matches!(parser.advance(), ParserStep::End));
        assert!(Node::descendants(&parser.dom().document).count() <= MAX_DOM_NODES);
        assert!(
            parser
                .dom()
                .errors
                .borrow()
                .iter()
                .any(|error| error.starts_with("safety limit:"))
        );
    }
}
