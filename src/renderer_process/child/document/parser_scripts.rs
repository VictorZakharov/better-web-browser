//! Renderer dispatch of the shared parser-script queue.
use super::*;
use crate::engine::script::ScriptInput;
pub(super) use crate::engine::script::runtime::parser_queue::ParserScripts;

impl DocumentRuntime {
    pub(super) fn execute_pending_parser_script(
        &mut self,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        let script = if self.parser_stylesheets_pending() {
            self.parser_scripts.pop_nonblocking_ready(false)
        } else {
            self.parser_scripts.pop_ready()
        };
        let Some(script) = script else {
            return Ok(());
        };
        let parser_blocking = script.blocks_first_paint;
        if !self
            .script_runtime
            .as_ref()
            .is_some_and(|runtime| runtime.owns_prepared_script(&script.node))
        {
            return Ok(());
        }
        // Retain the preparation-time element even if a script detached it or retargeted src.
        // Fresh DOM discovery must not drop pending owners or restart completed elements.
        let graph_error = self
            .parser_scripts
            .modules
            .error(&script)
            .map(str::to_owned);
        let script_error = self.parser_scripts.modules.is_script_error(&script);
        let Some(code) = script.code.filter(|_| graph_error.is_none()) else {
            let message = graph_error.map(|error| format!("{}: {error}", script.source_url));
            return self.fail_parser_script(
                script.node,
                parser_blocking,
                message,
                script_error,
                outcome,
            );
        };
        let input = ScriptInput {
            node: script.node,
            source_url: script.source_url,
            code,
            kind: script.kind,
            fetch_options: script.fetch_options,
            finish_lifecycle: false,
        };
        self.run_parser_script(input, parser_blocking, connection, outcome)
    }

    fn fail_parser_script(
        &mut self,
        node: crate::engine::dom::NodeRef,
        parser_blocking: bool,
        message: Option<String>,
        script_error: bool,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        if script_error {
            outcome.errors.extend(message);
        } else {
            outcome.diagnostics.extend(message);
        }
        // A fetched module with a parse/link error is still a script result. HTML reports
        // that exception and fires external load; only a failed fetch has a null result.
        if script_error
            && !self
                .script_runtime
                .as_ref()
                .is_some_and(|runtime| runtime.prepared_script_is_external(&node))
        {
            return Ok(());
        }
        let response = self.dispatch_user_input(crate::engine::UserInputEvent::Simple {
            target: node,
            event_type: if script_error { "load" } else { "error" },
            bubbles: false,
            cancelable: false,
        })?;
        merge_outcome(outcome, response.outcome, self.page.dom.document.id());
        if parser_blocking && self.parser.is_none() {
            self.resume_document_stream(outcome);
            self.collect_document_stream_changes();
        }
        Ok(())
    }

    fn resume_document_stream(&mut self, outcome: &mut ScriptOutcome) {
        if let Some(runtime) = self.script_runtime.as_mut() {
            merge_outcome(
                outcome,
                runtime.resume_document_stream(),
                self.page.dom.document.id(),
            );
        }
    }

    fn run_parser_script(
        &mut self,
        input: ScriptInput,
        parser_blocking: bool,
        connection: &mut ChildConnection,
        outcome: &mut ScriptOutcome,
    ) -> Result<(), String> {
        let prepare =
            (parser_blocking && self.parser.is_some()).then(|| self.written_script_preparation());
        let mut written_stylesheets = None;
        if let Some(runtime) = self.script_runtime.as_mut() {
            connection.report_renderer_task_stage(format!(
                "executing prepared script {}",
                input.source_url
            ))?;
            // One element per invocation; promise jobs are drained before parser resumption.
            // Dependencies are ready before invocation. Never perform network I/O in this task.
            let result = if parser_blocking && let Some(mut parser) = self.parser.take() {
                let result = runtime.execute_parser_script(
                    input,
                    parser.parser,
                    prepare.expect("active parser preparation"),
                    self.page.scripts.len(),
                );
                parser.parser = result.parser;
                if parser.parser.ended() {
                    parser.next = Some(crate::engine::dom::incremental::ParserStep::End);
                }
                self.parser = Some(parser);
                written_stylesheets = result.mutated.then_some(result.stylesheets);
                admit_written_scripts(&mut self.page, &mut self.parser_scripts, result.prepared);
                result.outcome
            } else {
                runtime.execute_additional_with_loader(&[input], None)
            };
            merge_outcome(outcome, result, self.page.dom.document.id());
            if parser_blocking && self.parser.is_none() {
                self.resume_document_stream(outcome);
            }
        }
        if let Some(stylesheets) = written_stylesheets {
            self.page.discover_parsed_resources();
            self.record_written_stylesheets(stylesheets);
            self.merge_parser_render_changes(outcome);
        }
        self.collect_document_stream_changes();
        Ok(())
    }
}

pub(super) fn admit_written_scripts(
    page: &mut Page,
    parser_scripts: &mut ParserScripts,
    prepared: Vec<(crate::engine::page::PageScript, bool)>,
) {
    for (script, executed) in prepared {
        page.scripts.push(script.clone());
        if !executed {
            parser_scripts.enqueue(script);
        }
    }
}
