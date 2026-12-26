//! Authoritative HTML input and parser-blocking script pause/resume ownership.
use super::*;
use crate::engine::dom::Node;
use crate::engine::dom::incremental::{HtmlParser, ParserStep};

pub(super) struct DocumentParser {
    pub(super) parser: HtmlParser,
    pub(super) next: Option<ParserStep>,
}

impl DocumentRuntime {
    pub(super) fn parser_runnable(&self) -> bool {
        self.parser
            .as_ref()
            .is_some_and(|parser| parser.next.is_some() || parser.parser.runnable())
            && (!self.parser_scripts.blocked()
                || (self.parser_scripts.blocking_ready() && !self.parser_stylesheets_pending()))
    }

    pub(super) fn advance_parser(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        let yielded = self.run_parser(connection, outcome)?;
        self.merge_parser_render_changes(outcome);
        if connection.reports_parser_yields() {
            if yielded && self.parser.is_some() {
                connection.report_parser_yield();
                self.rendering.parser_yielded = true;
            } else if std::mem::take(&mut self.rendering.parser_yielded) {
                // Presents where a parser that never paused would have. A document that is
                // still streaming in keeps its usual frame spacing.
                self.rendering.frame_requested |= self.navigation.is_none();
            }
        }
        Ok(())
    }

    /// Returns whether the parser stopped only because its time slice ended.
    fn run_parser(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<bool, String> {
        let started = Instant::now();
        while self.parser_may_step(outcome) {
            if self.parser_scripts.blocked() && !self.run_blocking_script(connection, outcome)? {
                if started.elapsed() >= connection.parser_slice() {
                    return Ok(true);
                }
                continue;
            }
            if !self.step_parser(outcome)? {
                break;
            }
            connection.send_policy_updates(self.id, outcome)?;
            self.start_presentational_preloads(connection)?;
            self.sync_script_layout_page();
            if started.elapsed() >= connection.parser_slice() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn parser_may_step(&mut self, outcome: &ScriptOutcome) -> bool {
        if self.parser.is_none() {
            return false;
        }
        self.collect_document_stream_changes();
        if self.parser.is_none() {
            return false;
        }
        self.prepare_document_streams();
        self.parser_runnable() && outcome.navigation_url.is_none()
    }

    /// Runs the ready script that blocks the parser. Returns whether the parser may go on.
    fn run_blocking_script(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<bool, String> {
        self.execute_pending_parser_script(connection, outcome)?;
        connection.send_policy_updates(self.id, outcome)?;
        if self.parser_scripts.blocked() {
            self.start_presentational_preloads(connection)?;
            return Ok(false);
        }
        Ok(true)
    }

    /// Takes one parser step. Returns false when the document must navigate or restart instead.
    fn step_parser(&mut self, outcome: &mut ScriptOutcome) -> Result<bool, String> {
        self.update_render_blockers();
        let previous_links = self
            .stylesheet_nodes()
            .iter()
            .map(|node| (node.id(), node.subtree_mutation_version()))
            .collect::<Vec<_>>();
        let parser = self.parser.as_mut().expect("active parser");
        let pending_checkpoint = parser.next.is_some();
        let previous_version = parser.parser.dom().mutation_version();
        let previous_quirks = parser.parser.dom().quirks_mode.get();
        let step = parser
            .next
            .take()
            .unwrap_or_else(|| parser.parser.advance());
        let quirks_changed = previous_quirks != parser.parser.dom().quirks_mode.get();
        let dom_changed = pending_checkpoint
            || previous_version != parser.parser.dom().mutation_version()
            || quirks_changed;
        self.page
            .dom
            .quirks_mode
            .set(parser.parser.dom().quirks_mode.get());
        self.page
            .dom
            .errors
            .replace(parser.parser.dom().errors.borrow().clone());
        if dom_changed && !self.publish_parser_changes(&previous_links, quirks_changed, outcome) {
            return Ok(false);
        }
        self.apply_parser_step(step, outcome)
    }

    /// Returns false when a refresh pragma navigates away at once.
    fn publish_parser_changes(
        &mut self,
        previous_links: &[(crate::engine::dom::NodeId, u64)],
        quirks_changed: bool,
        outcome: &mut ScriptOutcome,
    ) -> bool {
        self.page.discover_parsed_resources();
        self.record_parser_stylesheets(previous_links);
        let registration_roots = self.page.dom.take_parser_registration_roots();
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_quirks_mode(
                self.page.dom.quirks_mode.get() != html5ever::tree_builder::QuirksMode::NoQuirks,
            );
            merge_outcome(
                outcome,
                runtime
                    .parser_dom_changed(self.page.dom.take_parser_mutations(), registration_roots),
                self.page.dom.document.id(),
            );
        }
        if let Some(url) = self.page.immediate_refresh_url() {
            outcome.navigation_url = Some(url);
            return false;
        }
        // Quirks mode changes how existing rules match. Structural edits are
        // scoped from the parser's own journal after this loop.
        if quirks_changed {
            outcome.request_full_render();
            outcome.invalidation =
                crate::engine::invalidation::RenderInvalidation::full(self.page.dom.document.id());
        }
        true
    }

    fn apply_parser_step(
        &mut self,
        step: ParserStep,
        outcome: &mut ScriptOutcome,
    ) -> Result<bool, String> {
        match step {
            ParserStep::CspMeta(node) => {
                if let Some(runtime) = self.script_runtime.as_mut() {
                    merge_outcome(
                        outcome,
                        runtime.process_parser_csp_meta(&node)?,
                        self.page.dom.document.id(),
                    );
                }
            }
            ParserStep::CustomElement(node) => self.construct_parser_element(node, outcome),
            ParserStep::Encoding(label) => {
                self.parser_encoding(&label);
                return Ok(!self.encoding_restart_pending());
            }
            ParserStep::NeedInput => {}
            ParserStep::Script(node) => self.prepare_parsed_script(node, outcome),
            ParserStep::End => self.finish_parsing(outcome),
        }
        Ok(true)
    }

    fn prepare_parsed_script(
        &mut self,
        node: crate::engine::dom::NodeRef,
        outcome: &mut ScriptOutcome,
    ) {
        let import_map = self
            .script_runtime
            .as_mut()
            .and_then(|runtime| runtime.process_parser_import_map(&node));
        if let Some(import_map) = import_map {
            merge_outcome(outcome, import_map, self.page.dom.document.id());
        } else if let Some(script) = self.page.prepare_parser_script(node) {
            if let Some(runtime) = self.script_runtime.as_mut() {
                runtime.mark_parser_script_prepared(&script.node);
            }
            self.parser_scripts.enqueue(script);
        }
    }

    fn finish_parsing(&mut self, outcome: &mut ScriptOutcome) {
        self.parser = None;
        if self
            .navigation
            .as_ref()
            .is_some_and(|input| input.decoder.ended())
        {
            self.navigation = None;
        }
        self.parser_scripts.set_parsing(false);
        if let Some(runtime) = self.script_runtime.as_mut() {
            runtime.set_deferred_scripts_pending(self.parser_scripts.deferred_pending());
            merge_outcome(
                outcome,
                runtime.finish_document_lifecycle(),
                self.page.dom.document.id(),
            );
        }
    }

    /// Scopes the next checkpoint to what the parser touched, including content inserted
    /// by `document.write` and custom-element construction since the last checkpoint.
    pub(super) fn merge_parser_render_changes(&mut self, outcome: &mut ScriptOutcome) {
        let changes = self.page.dom.take_parser_render_changes();
        if changes.is_empty() {
            return;
        }
        let invalidation = self.page.parser_render_invalidation(&changes);
        // Edits confined to inert or detached trees render nothing. An empty invalidation
        // with a render request would mean the whole document.
        if invalidation.is_empty() {
            return;
        }
        outcome.request_full_render();
        outcome
            .invalidation
            .merge_conservatively(invalidation, self.page.dom.document.id());
    }

    pub(super) fn written_script_preparation(
        &self,
    ) -> crate::engine::script::runtime::parser::PrepareWrittenScript {
        let page = Rc::clone(&self.script_layout_page);
        let loaded = self
            .loaded_resources
            .iter()
            .filter(|resource| matches!(resource, PageResource::Stylesheet { .. }))
            .cloned()
            .collect::<HashSet<_>>();
        let admitted = self
            .page
            .resources
            .iter()
            .filter(|resource| matches!(resource, PageResource::Stylesheet { .. }))
            .cloned()
            .collect::<Vec<_>>();
        Rc::new(RefCell::new(
            move |node, ordinal, stylesheets: &[crate::engine::dom::NodeRef]| {
                let mut page = page.borrow_mut();
                let script = page.prepare_parser_script_at(node, ordinal);
                let blocked = stylesheets
                    .iter()
                    .filter(|node| Node::tree_root(node).id() == page.dom.document.id())
                    .any(|node| {
                        super::rendering::stylesheet_pending(&page, node, &loaded, &admitted)
                    });
                (script, blocked)
            },
        ))
    }
}

impl DocumentRuntime {
    fn construct_parser_element(
        &mut self,
        node: crate::engine::dom::NodeRef,
        outcome: &mut ScriptOutcome,
    ) {
        let prepare = self.written_script_preparation();
        let Some(runtime) = self.script_runtime.as_mut() else {
            return;
        };
        let Some(mut parser) = self.parser.take() else {
            return;
        };
        let result =
            runtime.execute_parser_element(node, parser.parser, prepare, self.page.scripts.len());
        parser.parser = result.parser;
        self.parser = Some(parser);
        super::parser_scripts::admit_written_scripts(
            &mut self.page,
            &mut self.parser_scripts,
            result.prepared,
        );
        if result.mutated {
            self.page.discover_parsed_resources();
            self.record_written_stylesheets(result.stylesheets);
        }
        merge_outcome(outcome, result.outcome, self.page.dom.document.id());
        self.collect_document_stream_changes();
    }
}
