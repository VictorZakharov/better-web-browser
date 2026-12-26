//! Image subresources for child documents share Fetch/CSP and bounded Page decoding.

use super::resources::queue_fetch;
use super::*;
use crate::engine::Page;
use crate::engine::dom::Node;
use crate::engine::page::PageResource;
use crate::fetch::{FetchError, FetchRequest, FetchResponse, RequestDestination};
use crate::limits::{MAX_IMAGE_SOURCE_BYTES, MAX_PAGE_IMAGES, MAX_STYLE_IMAGES, MAX_URL_BYTES};

#[derive(Default)]
pub(super) struct FrameImages {
    scanned: Option<(u64, usize)>,
    requested: HashSet<String>,
    pub decoded: HashMap<String, crate::engine::DecodedImage>,
    origins: HashMap<String, bool>,
    pub image_updates: HashSet<String>,
}

/// A page with the document's stylesheets and the images that it already has.
fn image_page(host: &HostState, images: Option<&FrameImages>) -> Page {
    let mut page = Page::from_frame_document(
        host.document.clone(),
        &host.script_base_url(),
        host.stylesheet_sources.clone(),
        host.quirks_mode,
        host.media_environment,
    );
    if let Some(state) = images {
        page.images.extend(state.decoded.clone());
        for (url, clean) in &state.origins {
            page.set_image_origin_clean(url, *clean);
        }
    }
    page
}

impl FrameImages {
    /// The URLs of network images that the document needs since its last change.
    fn scan(&mut self, child: &mut ScriptRuntime) -> Vec<String> {
        let host = child.host.borrow();
        let revision = (
            host.document.document_mutation_version(),
            host.stylesheet_sources.len(),
        );
        if self.scanned == Some(revision) {
            return Vec::new();
        }
        self.scanned = Some(revision);
        let environment = host.media_environment;
        let mut page = image_page(&host, Some(self));
        page.refresh_resources_for_viewport(
            environment.viewport_width,
            environment.viewport_height,
        );
        page.install_embedded_images();
        drop(host);
        page.synchronize_script_images(child);
        self.origins = page.image_origin_policy().clone();
        self.decoded.extend(page.images);
        let mut urls = Vec::new();
        for resource in page.resources {
            if let PageResource::Image { url } = resource
                && self.needs_fetch(&url)
                && self.requested.insert(url.clone())
            {
                urls.push(url);
            }
        }
        urls
    }

    fn needs_fetch(&self, url: &str) -> bool {
        // data: sources were decoded inside the renderer. A network URL must fit
        // the browser/renderer wire protocol before it can become a Fetch action.
        !url.starts_with("data:")
            && url.len() <= MAX_URL_BYTES
            && !self.decoded.contains_key(url)
            && self.requested.len() < MAX_PAGE_IMAGES + MAX_STYLE_IMAGES
    }
}

fn image_request(host: &HostState, url: &str) -> Result<FetchRequest, FetchError> {
    let mut request = FetchRequest::subresource(
        url,
        host.inherited_url.as_deref().unwrap_or(&host.document_url),
        RequestDestination::Image,
    )?;
    host.policy
        .check_request(RequestDestination::Image, url, 0)?;
    request.origin = Some(host.document_origin.clone());
    request.client = host.fetch_client;
    request.policy = host.policy.clone();
    request.response_body_limit = MAX_IMAGE_SOURCE_BYTES;
    Ok(request)
}

/// Adds a fetched image to the page and returns its size.
fn add_response(
    page: &mut Page,
    url: &str,
    response: Option<FetchResponse>,
    total_decoded: usize,
) -> Result<Option<(u32, u32)>, String> {
    let response = response.ok_or("image response failed")?;
    if total_decoded >= crate::renderer_budget::current().decoded_image_bytes() {
        return Err("child image memory budget exhausted".into());
    }
    if !response.is_success() {
        return Err(format!("image response returned HTTP {}", response.status));
    }
    let clean = matches!(
        response.response_type,
        crate::fetch::ResponseType::Basic | crate::fetch::ResponseType::Cors
    );
    page.add_image(url.to_string(), response.body.as_bytes())?;
    page.set_image_origin_clean(url, clean);
    let Some(image) = page.images.get(url) else {
        return Ok(None);
    };
    if total_decoded.saturating_add(image.bgra.len())
        > crate::renderer_budget::current().decoded_image_bytes()
    {
        return Err("child image memory budget exhausted".into());
    }
    Ok(Some((image.width, image.height)))
}

impl ScriptRuntime {
    pub(super) fn start_frame_images(&mut self) {
        let Some(frames) = &mut self.frames else {
            return;
        };
        let mut jobs = Vec::new();
        for (id, child) in &mut frames.children {
            let state = frames.images.entry(*id).or_default();
            jobs.extend(state.scan(child).into_iter().map(|url| (*id, url)));
        }
        for (document, url) in jobs {
            let host = &frames.children[&document].host;
            match queue_fetch(host, document, |host| image_request(host, &url)) {
                Ok(id) => {
                    frames.fetches.insert(id, FrameFetch::image(document, url));
                }
                Err(error) => host.borrow_mut().diagnose(format!("iframe image: {error}")),
            }
        }
    }

    pub(super) fn finish_frame_image(
        &mut self,
        document: NodeId,
        url: String,
        response: Option<FetchResponse>,
        outcome: &mut ScriptOutcome,
    ) {
        let Some(frames) = &mut self.frames else {
            return;
        };
        let Some(child) = frames.children.get_mut(&document) else {
            return;
        };
        let host = child.host.borrow();
        let mut page = image_page(&host, frames.images.get(&document));
        let total_decoded = frames
            .images
            .values()
            .flat_map(|images| images.decoded.values())
            .fold(0_usize, |total, image| {
                total.saturating_add(image.bgra.len())
            });
        let result = add_response(&mut page, &url, response, total_decoded);
        let targets: Vec<_> = Node::shadow_including_descendants(&host.document)
            .filter(|node| matches!(node.tag_name(), Some("img" | "image")))
            .filter(|node| page.image_url(node).as_deref() == Some(url.as_str()))
            .collect();
        drop(host);
        let dimensions = match result {
            Ok(dimensions) => {
                page.synchronize_script_images(child);
                let images = frames.images.entry(document).or_default();
                images.origins = page.image_origin_policy().clone();
                images.decoded = page.images;
                outcome.request_full_render();
                dimensions
            }
            Err(error) => {
                child
                    .host
                    .borrow_mut()
                    .diagnose(format!("iframe image: {error}"));
                None
            }
        };
        for target in targets {
            let (width, height) = dimensions.unwrap_or_default();
            let result = child.dispatch_user_input(UserInputEvent::ImageResource {
                target,
                event_type: if dimensions.is_some() {
                    "load"
                } else {
                    "error"
                },
                natural_width: width,
                natural_height: height,
            });
            documents::append(outcome, result.outcome);
        }
    }
}
