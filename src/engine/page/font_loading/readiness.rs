//! CSS font loading identity is the original face source, not a fallback URL.
//! Ignore unused and disconnected rules; retain one loading period through
//! transport/decode fallback until a current candidate succeeds or exhausts.
use super::super::*;
use std::collections::HashSet;

impl Page {
    pub(crate) fn pending_css_font_sources(
        &self,
        completed: &HashSet<PageResource>,
    ) -> HashSet<crate::engine::font::loading_identity::FontLoadIdentity> {
        let candidates = self.resources.iter().filter(|resource| {
            matches!(resource, PageResource::Font { .. }) && !completed.contains(*resource)
        });
        if candidates.clone().next().is_none() {
            return HashSet::new();
        }
        self.with_document_font_faces(|faces| {
            candidates
                .filter_map(|resource| {
                    let face = faces.iter().find(|face| {
                        super::fallback::matches_face(resource, std::slice::from_ref(face))
                    })?;
                    if self
                        .fonts
                        .iter()
                        .any(|font| face.matches_loaded_css_font(font))
                    {
                        return None;
                    }
                    Some(face.loading_identity())
                })
                .collect()
        })
    }

    /// The document's `@font-face` rules. Building them reparses every stylesheet source
    /// (about 0.4 s on MDN), and both a pending font, which keeps the renderer clock active
    /// through many checkpoints, and each completed font response ask. The catalogue changes
    /// only with DOM rules, source installation or media.
    pub(super) fn with_document_font_faces<R>(
        &self,
        read: impl FnOnce(&[crate::engine::font::WebFontFace]) -> R,
    ) -> R {
        let key = (
            self.dom.mutation_version(),
            self.stylesheet_sources.len(),
            self.media_environment,
        );
        if self
            .font_faces_cache
            .borrow()
            .as_ref()
            .is_none_or(|cached| cached.key != key)
        {
            let styles = StyleSet::from_sources_for_media_environment(
                &self.dom,
                &self.base_url,
                &self.stylesheet_sources,
                self.media_environment,
            );
            *self.font_faces_cache.borrow_mut() = Some(FontFaceCatalog {
                key,
                faces: styles.document_font_faces(),
            });
        }
        let cache = self.font_faces_cache.borrow();
        read(&cache.as_ref().expect("font faces were cached").faces)
    }
}

#[cfg(test)]
mod tests;
