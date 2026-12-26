//! Response validation, resource installation, and terminal completion events.
use super::*;
use crate::fetch::{FetchError, FetchResponse};
const MAX_RESOURCE_DIAGNOSTICS: usize = 32;
const MAX_RESOURCE_DIAGNOSTIC_BYTES: usize = 512;

impl DocumentRuntime {
    pub(super) fn install_resource_responses(
        &mut self,
        connection: &mut ChildConnection,
        responses: Vec<BrowserFetchResponse>,
        by_request: &mut HashMap<u64, PageResource>,
        integrity_by_request: &mut HashMap<u64, Vec<String>>,
        require_authoritative_match: bool,
    ) -> Result<bool, String> {
        let mut retained = false;
        for response in responses {
            let Some(resource) = by_request.remove(&response.head.request_id) else {
                return Err("browser returned an unknown resource request".into());
            };
            let integrity = integrity_by_request
                .remove(&response.head.request_id)
                .unwrap_or_default();
            let picture = self.decoded_images.remove(&response.head.request_id);
            if self.awaits_resource(&resource, require_authoritative_match) {
                self.loaded_resources.insert(resource.clone());
                retained |= self.settle_resource(
                    connection,
                    resource,
                    into_fetch_result(response),
                    &integrity,
                    picture,
                )?;
            }
        }
        Ok(retained)
    }

    fn awaits_resource(&self, resource: &PageResource, require_authoritative_match: bool) -> bool {
        // A speculative source may finish before its element has been parsed. Retain the
        // validated, budgeted bytes; only enqueueing the actual element permits execution.
        let admitted = self.page.resources.contains(resource)
            || self.parser_scripts.contains(resource)
            || (self.parser.is_some() && matches!(resource, PageResource::Script { .. }));
        let current_media = !matches!(resource, PageResource::Media { .. })
            || self.page.is_current_media_resource(resource);
        current_media
            && self.page.is_current_font_resource(resource)
            && (!require_authoritative_match || admitted)
    }

    /// Checks and installs one response and dispatches the element's event. Returns whether
    /// the page has to be rendered again.
    fn settle_resource(
        &mut self,
        connection: &mut ChildConnection,
        resource: PageResource,
        response: Result<FetchResponse, FetchError>,
        integrity: &[String],
        picture: Option<Result<crate::engine::DecodedImage, String>>,
    ) -> Result<bool, String> {
        let response = match response {
            Ok(response) => response,
            Err(error) => return self.fail_resource(&resource, &error.to_string()),
        };
        if matches!(resource, PageResource::Prefetch { .. }) {
            // HTML prefetch fires load for any completed HTTP response, including 404.
            // Only a network error (handled above) fires error.
            return self.dispatch_resource_event(&resource, "load");
        }
        if !response.is_success() {
            let error = format!("server returned HTTP {}", response.status);
            return self.fail_resource(&resource, &error);
        }
        if matches!(resource, PageResource::OriginHint { .. }) {
            // DNS has no response body and never mutates the active document.
            return Ok(false);
        }
        let eligible = matches!(
            response.response_type,
            crate::fetch::ResponseType::Basic | crate::fetch::ResponseType::Cors
        );
        if matches!(resource, PageResource::Font { .. }) && !eligible {
            return self.fail_resource(&resource, "font response is not origin-clean");
        }
        if let Err(error) = verify_integrity(integrity, &response, eligible) {
            return self.reject_resource(&resource, &error);
        }
        if matches!(resource, PageResource::Preload { .. }) {
            return self.settle_preload(&resource, response);
        }
        if let Err(error) = self.check_content(&resource, &response) {
            return self.reject_resource(&resource, &error);
        }
        let size = response.body.len() as u64;
        match self.install_content(connection, &resource, response, picture, eligible)? {
            Ok(()) => self.finish_installation(&resource, size, eligible),
            Err(error) => self.fail_installation(&resource, &error),
        }
    }

    /// Reports a failed download, unless another source of the same font can be tried.
    fn fail_resource(&mut self, resource: &PageResource, error: &str) -> Result<bool, String> {
        self.record_resource_diagnostic(format!("{}: {error}", resource_label(resource)));
        if self.page.retry_font_resource(resource) {
            return Ok(false);
        }
        self.dispatch_resource_event(resource, "error")
    }

    fn reject_resource(&mut self, resource: &PageResource, error: &str) -> Result<bool, String> {
        self.record_resource_diagnostic(format!("{}: {error}", resource_label(resource)));
        self.dispatch_resource_event(resource, "error")
    }

    fn settle_preload(
        &mut self,
        resource: &PageResource,
        response: FetchResponse,
    ) -> Result<bool, String> {
        if matches!(
            resource,
            PageResource::Preload {
                as_type: crate::engine::page::PreloadAs::ModuleScript,
                ..
            }
        ) && let Err(error) = validate_script_response(&response, ScriptKind::Module)
        {
            return self.reject_resource(resource, &error.to_string());
        }
        if self.store_preload(resource, response) {
            self.dispatch_resource_event(resource, "load")
        } else {
            self.reject_resource(resource, "document preload cache limit reached")
        }
    }

    fn check_content(
        &self,
        resource: &PageResource,
        response: &FetchResponse,
    ) -> Result<(), String> {
        if matches!(resource, PageResource::Stylesheet { .. })
            && !super::stylesheets::valid_response(&self.page, response)
        {
            return Err("response is not a CSS stylesheet (Content-Type mismatch)".into());
        }
        if let PageResource::Script { kind, .. } = resource {
            validate_script_response(response, *kind).map_err(|error| error.to_string())?;
        }
        let size = response.body.len() as u64;
        if size > self.resource_budget {
            return Err(format!(
                "skipped {size} bytes because only {} page-resource bytes remain",
                self.resource_budget
            ));
        }
        Ok(())
    }

    /// The inner error is the resource's; the outer one ends the document.
    fn install_content(
        &mut self,
        connection: &mut ChildConnection,
        resource: &PageResource,
        response: FetchResponse,
        picture: Option<Result<crate::engine::DecodedImage, String>>,
        eligible: bool,
    ) -> Result<Result<(), String>, String> {
        let content_type = response.content_type().map(str::to_string);
        let final_url = response.final_url().as_str().to_string();
        let bytes = response.body.into_bytes();
        Ok(match resource {
            PageResource::Preload { .. }
            | PageResource::OriginHint { .. }
            | PageResource::Prefetch { .. } => {
                unreachable!("preloads and network hints are handled before installation")
            }
            PageResource::Stylesheet { url } => self
                .page
                .add_linked_stylesheet_response(
                    url,
                    &final_url,
                    crate::winhttp::decode_text(&bytes, content_type.as_deref()),
                )
                .then_some(())
                .ok_or_else(|| "stylesheet was not installed".to_string()),
            PageResource::Image { url } => match picture {
                Some(picture) => self.page.install_image(url.clone(), picture),
                None => self.page.add_image(url.clone(), &bytes),
            },
            PageResource::Media { node, kind, .. } => {
                let mime_type = content_type.unwrap_or_else(|| default_media_type(*kind).into());
                let result = connection.decode_media(&bytes).and_then(|decode| {
                    self.install_media_decode(*node, decode, mime_type, eligible)
                });
                if let Err(error) = &result {
                    self.record_media_failure(error.clone());
                }
                result
            }
            PageResource::Script { .. } => {
                let code = crate::winhttp::decode_text(&bytes, content_type.as_deref());
                self.install_script(resource, code)
            }
            PageResource::Font { .. } => {
                let face = web_font_face(resource)?;
                self.page.add_font_face(face, &bytes)
            }
        })
    }

    fn install_script(&mut self, resource: &PageResource, code: String) -> Result<(), String> {
        let PageResource::Script {
            url,
            kind,
            fetch_options,
            ..
        } = resource
        else {
            unreachable!("only script resources are installed as scripts");
        };
        if code.len() > crate::limits::MAX_SCRIPT_BYTES {
            return Err("script exceeds the per-script byte limit".into());
        }
        let prepared = self.parser.is_some() || self.parser_scripts.contains(resource);
        self.parser_scripts.complete(resource, Some(&code));
        (self.page.add_script(url, *kind, *fetch_options, code) || prepared)
            .then_some(())
            .ok_or_else(|| "script was not installed".to_string())
    }

    fn finish_installation(
        &mut self,
        resource: &PageResource,
        size: u64,
        eligible: bool,
    ) -> Result<bool, String> {
        if let PageResource::Image { url } = resource {
            self.page.set_image_origin_clean(url, eligible);
            if let Some(runtime) = self.script_runtime.as_mut() {
                self.page.synchronize_script_images(runtime);
            }
        }
        if matches!(resource, PageResource::Font { .. })
            && let Some(runtime) = self.script_runtime.as_mut()
        {
            runtime.set_loaded_font_urls(&self.page.fonts);
        }
        self.resource_budget = self.resource_budget.saturating_sub(size);
        let requested = self.dispatch_resource_event(resource, "load")?;
        // Fetching source alone does not change the rendered document. Its later
        // script task and load handlers carry their own DOM invalidation.
        Ok(requested || !matches!(resource, PageResource::Script { .. }))
    }

    fn fail_installation(&mut self, resource: &PageResource, error: &str) -> Result<bool, String> {
        if !matches!(resource, PageResource::Media { .. }) {
            return self.fail_resource(resource, error);
        }
        self.record_resource_diagnostic(format!("{}: {error}", resource_label(resource)));
        self.dispatch_media_failure(resource, "decode")
    }

    fn record_resource_diagnostic(&mut self, message: String) {
        if self.page.diagnostics.len() >= MAX_RESOURCE_DIAGNOSTICS {
            return;
        }
        self.page.diagnostics.push(
            bounded_utf8_prefix(&message, MAX_RESOURCE_DIAGNOSTIC_BYTES)
                .0
                .to_string(),
        );
    }
}

fn verify_integrity(
    integrity: &[String],
    response: &FetchResponse,
    eligible: bool,
) -> Result<(), String> {
    for metadata in integrity {
        crate::fetch::integrity::verify(metadata, response.body.as_bytes(), eligible)
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn default_media_type(kind: crate::engine::page::MediaElementKind) -> &'static str {
    match kind {
        crate::engine::page::MediaElementKind::Audio => "audio/mpeg",
        crate::engine::page::MediaElementKind::Video => "video/mp4",
    }
}

fn web_font_face(resource: &PageResource) -> Result<crate::engine::font::WebFontFace, String> {
    let PageResource::Font {
        url: _,
        source_url,
        fallback_urls: _,
        family,
        weight,
        italic,
        unicode_range,
        font_feature_settings,
    } = resource
    else {
        unreachable!("only font resources describe a font face");
    };
    Ok(crate::engine::font::WebFontFace {
        url: source_url.clone(),
        fallback_urls: Vec::new(),
        family: family.clone(),
        weight: *weight,
        weight_min: f32::from(*weight),
        weight_max: f32::from(*weight),
        italic: *italic,
        unicode_range: unicode_range.clone(),
        features: crate::engine::css::FontFeatures::parse(font_feature_settings)
            .ok_or_else(|| "invalid font feature settings".to_owned())?,
    })
}
