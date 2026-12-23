//! Keeps the on-demand styles that another window size leaves alone.
use super::*;

impl StyleSet {
    /// Continues in another media environment, such as a resized window. The caller has already
    /// applied every DOM change, so only the environment can make a cached style stale.
    pub(crate) fn change_environment(
        &mut self,
        document: &NodeRef,
        document_base_url: &str,
        external_stylesheets: &[StylesheetSource],
        environment: MediaEnvironment,
    ) {
        let compiled = collect(
            document,
            document_base_url,
            external_stylesheets,
            environment,
        );
        let kept = self.document_base_url == document_base_url
            && self.resolution_dppx == environment.resolution_dppx;
        let resized = !self.is_for_viewport(environment);
        self.document_base_url = document_base_url.to_string();
        self.viewport_width = environment.viewport_width;
        self.viewport_height = environment.viewport_height;
        self.resolution_dppx = environment.resolution_dppx;
        let previous = std::mem::replace(&mut self.compiled, compiled);
        if !kept || !self.keep_styles(document, &previous, resized) {
            self.clear_computed_styles();
        }
    }

    /// Evicts what the new size or the rules it turns on and off can change, or returns `false`
    /// when that is not bounded.
    fn keep_styles(
        &mut self,
        document: &NodeRef,
        previous: &Rc<CompiledRules>,
        resized: bool,
    ) -> bool {
        self.detached_styles.clear();
        let dom = Dom::from_existing_document(
            document.clone(),
            html5ever::tree_builder::QuirksMode::NoQuirks,
        );
        let mut elements = if resized {
            self.viewport_users(&dom)
        } else {
            Vec::new()
        };
        if !Rc::ptr_eq(previous, &self.compiled) {
            let Some(diff) = rule_diff::changed_rule_subjects(previous, &self.compiled, document)
            else {
                return false;
            };
            for root in &diff.subtrees {
                self.discard_effect_styles(root);
            }
            if diff.relational {
                self.has_results.clear();
                elements.extend(diff.subjects);
            } else {
                elements.extend(self.subjects_matched_by(&diff.changed, diff.subjects));
            }
        }
        self.recheck_cached_elements(elements);
        true
    }
}
