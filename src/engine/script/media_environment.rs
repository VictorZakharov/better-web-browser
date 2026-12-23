//! Shared CSS and JavaScript media state for a retained document realm.

use super::*;
use crate::engine::css::media::MediaEnvironment;

impl HostState {
    pub(super) fn change_media_environment(&mut self, environment: MediaEnvironment) {
        // The outgoing rules decide what earlier DOM changes reached.
        self.apply_script_style_changes();
        self.media_environment = environment;
        self.css_animation_revision = self.css_animation_revision.wrapping_add(1);
        let sets = [&mut self.computed_styles, &mut self.offset_parent_styles];
        for (_, styles) in sets.into_iter().flatten() {
            styles.change_environment(
                &self.document,
                &self.document_url,
                &self.stylesheet_sources,
                environment,
            );
        }
    }
}

impl ScriptRuntime {
    pub(crate) fn set_media_environment(&mut self, environment: MediaEnvironment) {
        self.host.borrow_mut().change_media_environment(environment);
    }

    pub(crate) fn set_layout_viewport(&mut self, width: f32, height: f32) {
        let mut host = self.host.borrow_mut();
        host.layout_viewport_width = width;
        host.layout_viewport_height = height;
    }

    pub(crate) fn set_quirks_mode(&mut self, quirks_mode: bool) {
        self.host.borrow_mut().quirks_mode = quirks_mode;
    }
}
