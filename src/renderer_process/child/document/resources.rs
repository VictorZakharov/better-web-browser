//! Renderer-side resource installation and script-network completions.

mod broadcast_channel;
mod clipboard;
mod credential;
mod device;
pub(super) mod events;
mod geolocation;
mod image_decodes;
mod installation;
mod lifecycle;
mod media_capture;
mod media_devices;
mod notifications;
mod peer_sockets;
mod permissions;
pub(super) mod preloads;
mod protocol_handlers;
mod sensors;
mod streaming;
mod stylesheets;
mod worker_service;

use super::DocumentRuntime;
use super::fetch::{into_fetch_result, page_resource_request, validate_script_response};
use crate::engine::{Page, PageResource, ScriptKind, ScriptOutcome, ScriptRuntime};
use crate::limits::bounded_utf8_prefix;
use crate::renderer_process::child::connection::{ChildConnection, PendingFetchBatch};
use crate::renderer_protocol::{BrowserFetchResponse, DocumentId};
use std::collections::{HashMap, HashSet};

pub(super) struct PendingResourceFetch {
    batch: PendingFetchBatch,
    by_request: HashMap<u64, PageResource>,
    integrity_by_request: HashMap<u64, Vec<String>>,
    load_blockers: HashSet<PageResource>,
    decodes: image_decodes::ImageDecodes,
}

pub(super) struct ResourceChanges {
    pub(super) render: bool,
    pub(super) style: bool,
    pub(super) non_style: bool,
}

impl PendingResourceFetch {
    fn contains(&self, resource: &PageResource) -> bool {
        self.by_request.values().any(|pending| pending == resource)
    }
}

pub(super) fn start_resource_preloads(
    connection: &mut ChildConnection,
    document: DocumentId,
    first_paint: Vec<PageResource>,
    deferred: Vec<PageResource>,
) -> Result<(Option<PendingResourceFetch>, Option<PendingResourceFetch>), String> {
    let (mut requests, first_by_request, first_integrity) =
        resource_requests(connection, document, first_paint, None);
    let first_ids = first_by_request.keys().copied().collect();
    let (deferred_requests, deferred_by_request, deferred_integrity) =
        resource_requests(connection, document, deferred, None);
    requests.extend(deferred_requests);
    let Some(batch) = connection.start_fetch_batch(document, requests)? else {
        return Ok((None, None));
    };
    let (first_batch, deferred_batch) = batch.split(first_ids)?;
    Ok((
        first_batch.map(|batch| PendingResourceFetch {
            batch,
            by_request: first_by_request,
            integrity_by_request: first_integrity,
            load_blockers: HashSet::new(),
            decodes: Default::default(),
        }),
        deferred_batch.map(|batch| PendingResourceFetch {
            batch,
            by_request: deferred_by_request,
            integrity_by_request: deferred_integrity,
            load_blockers: HashSet::new(),
            decodes: Default::default(),
        }),
    ))
}

pub(super) fn discard_resource_preloads(
    connection: &mut ChildConnection,
    pending: PendingResourceFetch,
) -> Result<(), String> {
    connection.finish_fetch_batch(pending.batch).map(|_| ())
}

impl DocumentRuntime {
    /// Initial resource admission precedes creation of the script realm. Publish those media
    /// selections once the realm exists, before parser scripts can read `currentSrc`.
    pub(super) fn dispatch_initial_media_selections(&mut self) -> Result<(), String> {
        let selections = self
            .pending_resource_preloads
            .iter()
            .flat_map(|pending| pending.by_request.values())
            .filter(|resource| self.page.is_current_media_resource(resource))
            .filter_map(|resource| match resource {
                PageResource::Media { node, url, .. } => Some((*node, url.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (node, url) in selections {
            self.dispatch_media_source(node, "selected", &url, "")?;
        }
        Ok(())
    }

    pub(super) fn start_presentational_preloads(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<(), String> {
        self.page.discover_stylesheet_dependencies();
        self.update_render_blockers();
        if self.dispatch_cached_resource_events()? {
            // Event handlers can enqueue nonvisual work. Receiving an event alone is
            // not a style/layout change (notably an inline sheet's initial load event).
            self.resource_event_pending = true;
        }
        // Resource load/error handlers can install a meta CSP before adding more resources.
        // Browser admission must see that policy before this method sends a new Fetch batch.
        connection.send_policy_updates(self.id, &mut self.pending_async_outcome)?;
        if let Some(runtime) = self.script_runtime.as_mut() {
            self.parser_scripts.prepare_modules(runtime);
        }
        let mut resources = self.unrequested_resources();
        // Hints are opportunistic and must not take a transport slot ahead of resources needed
        // to render this document. The broker still enforces its global concurrent-fetch cap.
        resources.sort_by_key(is_network_hint);
        let resources = self.admit_cached_preloads(connection, resources)?;
        let (requests, by_request, integrity_by_request) =
            resource_requests(connection, self.id, resources, Some(&self.page));
        if let Some(batch) = connection.start_fetch_batch(self.id, requests)? {
            self.track_resource_batch(batch, by_request, integrity_by_request)?;
        }
        self.register_document_load_resources();
        Ok(())
    }

    /// Presentational resources that are neither loaded nor on their way, within the hint limits.
    fn unrequested_resources(&self) -> Vec<PageResource> {
        let live_hints = std::cell::OnceCell::new();
        let mut available_hints = 2_usize.saturating_sub(
            self.requested_count(|resource| matches!(resource, PageResource::OriginHint { .. })),
        );
        let mut available_prefetches = 2_usize.saturating_sub(
            self.requested_count(|resource| matches!(resource, PageResource::Prefetch { .. })),
        );
        let mut seen = HashSet::new();
        self.page
            .resources
            .iter()
            .filter(|resource| is_presentational_resource(resource))
            // Checked before the copy: every frame passes here with everything loaded.
            .filter(|resource| !self.loaded_resources.contains(*resource))
            .cloned()
            .chain(
                self.parser_scripts
                    .resources()
                    .filter(|resource| !self.loaded_resources.contains(resource)),
            )
            .filter(|resource| {
                !self
                    .pending_resource_preloads
                    .iter()
                    .any(|pending| pending.contains(resource))
            })
            .filter(|resource| seen.insert(resource.clone()))
            .filter(|resource| {
                if !is_network_hint(resource) {
                    return true;
                }
                if !live_hints
                    .get_or_init(|| self.page.current_network_hints())
                    .contains(resource)
                {
                    return false;
                }
                match resource {
                    PageResource::OriginHint { .. } if available_hints > 0 => {
                        available_hints -= 1;
                        true
                    }
                    PageResource::Prefetch { .. } if available_prefetches > 0 => {
                        available_prefetches -= 1;
                        true
                    }
                    _ => false,
                }
            })
            .collect::<Vec<_>>()
    }

    fn requested_count(&self, is_kind: impl Fn(&PageResource) -> bool) -> usize {
        self.loaded_resources
            .iter()
            .filter(|resource| is_kind(resource))
            .count()
            + self
                .pending_resource_preloads
                .iter()
                .flat_map(|pending| pending.by_request.values())
                .filter(|resource| is_kind(resource))
                .count()
    }

    fn track_resource_batch(
        &mut self,
        batch: PendingFetchBatch,
        by_request: HashMap<u64, PageResource>,
        integrity_by_request: HashMap<u64, Vec<String>>,
    ) -> Result<(), String> {
        for resource in by_request.values() {
            if let PageResource::Media { url, node, .. } = resource {
                self.dispatch_media_source(*node, "selected", url, "")?;
            }
        }
        self.pending_resource_preloads.push(PendingResourceFetch {
            batch,
            by_request,
            integrity_by_request,
            load_blockers: HashSet::new(),
            decodes: Default::default(),
        });
        Ok(())
    }

    pub(in crate::renderer_process::child) fn finish_completed_resource_preloads(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<Option<crate::renderer_protocol::RendererRuntimeUpdate>, String> {
        self.finish_ready_dynamic_scripts(connection)?;
        let changes = self.finish_ready_resource_preloads(connection)?;
        self.start_presentational_preloads(connection)?;
        let render = changes.as_ref().is_some_and(|changes| changes.render)
            || (self.rendering.dirty && !self.rendering_is_blocked());
        let style = changes.as_ref().is_some_and(|changes| changes.style);
        let non_style = changes.as_ref().is_some_and(|changes| changes.non_style);
        let dynamic_ready = self
            .script_runtime
            .as_ref()
            .is_some_and(ScriptRuntime::has_runnable_dynamic_scripts);
        self.publish_document_load_readiness(render || self.pending_async_outcome.render_requested);
        let document_ready = self
            .script_runtime
            .as_ref()
            .is_some_and(ScriptRuntime::has_ready_document_task);
        if !render
            && !self.resource_event_pending
            && !self.pending_async_outcome.render_requested
            && !self
                .parser_scripts
                .has_ready_with_styles(!self.parser_stylesheets_pending())
            && !self.parser_runnable()
            && !dynamic_ready
            && !document_ready
        {
            return Ok(None);
        }
        // A network burst commonly completes several images at once. Rendering from this
        // response-end task serializes one complete style/layout/presentation pass per image and
        // prevents the renderer from reading the remaining response messages. Schedule an
        // immediate rendering checkpoint instead; messages already in the pipe are then handled
        // first and all completed resources share one layout.
        self.resource_render_pending |= render;
        self.resource_style_refresh_pending |= style;
        self.resource_non_style_render_pending |= non_style;
        Ok(Some(crate::renderer_protocol::RendererRuntimeUpdate {
            document: self.id,
            clock_advanced: false,
            runtime: super::runtime_report(
                ScriptOutcome::default(),
                self.script_runtime.is_some(),
                self.media_runtime_report(),
            ),
            load: crate::renderer_protocol::PageLoadReport::default(),
            next_timer_micros: Some(0),
        }))
    }

    pub(super) fn finish_ready_resource_preloads(
        &mut self,
        connection: &mut ChildConnection,
    ) -> Result<Option<ResourceChanges>, String> {
        let mut changed = None;
        for mut pending in std::mem::take(&mut self.pending_resource_preloads) {
            let responses = connection.take_ready_fetch_batch(&mut pending.batch)?;
            let (responses, pictures) = pending.decodes.exchange(responses, &pending.by_request);
            self.decoded_images.extend(pictures);
            if !responses.is_empty() {
                let (style, non_style) = resource_kinds(&responses, &pending.by_request);
                let render = self.install_resource_responses(
                    connection,
                    responses,
                    &mut pending.by_request,
                    &mut pending.integrity_by_request,
                    true,
                )?;
                let changes = changed.get_or_insert(ResourceChanges {
                    render: false,
                    style: false,
                    non_style: false,
                });
                changes.render |= render;
                changes.style |= render && style;
                changes.non_style |= render && non_style;
            }
            if !pending.batch.is_empty() || !pending.decodes.is_empty() {
                self.pending_resource_preloads.push(pending);
            }
        }
        Ok(changed)
    }
}

/// Whether the responses include a stylesheet, and whether they include other visible resources.
fn resource_kinds(
    responses: &[BrowserFetchResponse],
    by_request: &HashMap<u64, PageResource>,
) -> (bool, bool) {
    let answers = |is_kind: fn(&PageResource) -> bool| {
        responses.iter().any(|response| {
            by_request
                .get(&response.head.request_id)
                .is_some_and(is_kind)
        })
    };
    let style = answers(|resource| matches!(resource, PageResource::Stylesheet { .. }));
    let non_style = answers(|resource| {
        matches!(
            resource,
            PageResource::Image { .. } | PageResource::Media { .. } | PageResource::Font { .. }
        )
    });
    (style, non_style)
}

fn is_presentational_resource(resource: &PageResource) -> bool {
    matches!(
        resource,
        PageResource::Preload { .. }
            | PageResource::OriginHint { .. }
            | PageResource::Prefetch { .. }
            | PageResource::Stylesheet { .. }
            | PageResource::Image { .. }
            | PageResource::Media { .. }
            | PageResource::Font { .. }
    )
}

fn resource_label(resource: &PageResource) -> String {
    let (kind, url) = match resource {
        PageResource::OriginHint { origin } => ("origin hint", origin),
        PageResource::Prefetch { url, .. } => ("prefetch", url),
        PageResource::Preload { url, .. } => ("preload", url),
        PageResource::Stylesheet { url } => ("stylesheet", url),
        PageResource::Image { url } => ("image", url),
        PageResource::Media { url, .. } => ("media", url),
        PageResource::Script { url, .. } => ("script", url),
        PageResource::Font { url, .. } => ("font", url),
    };
    let url = bounded_utf8_prefix(url, 384).0;
    format!("{kind} {url}")
}

fn is_network_hint(resource: &PageResource) -> bool {
    matches!(
        resource,
        PageResource::OriginHint { .. } | PageResource::Prefetch { .. }
    )
}

type ResourceRequestBatch = (
    Vec<crate::renderer_protocol::RendererFetchRequest>,
    HashMap<u64, PageResource>,
    HashMap<u64, Vec<String>>,
);

fn resource_requests(
    connection: &mut ChildConnection,
    document: DocumentId,
    resources: Vec<PageResource>,
    page: Option<&Page>,
) -> ResourceRequestBatch {
    let mut by_request = HashMap::new();
    let mut integrity_by_request = HashMap::new();
    let requests = resources
        .into_iter()
        .map(|resource| {
            let id = connection.allocate_request_id();
            let mut request = page_resource_request(id, document, &resource);
            if let (Some(page), PageResource::Stylesheet { url }) = (page, &resource)
                && let Some(crossorigin) = page.stylesheet_crossorigin(url)
            {
                request.head.mode = crate::renderer_protocol::FetchMode::Cors;
                request.head.credentials = if crossorigin.eq_ignore_ascii_case("use-credentials") {
                    crate::renderer_protocol::FetchCredentials::Include
                } else {
                    crate::renderer_protocol::FetchCredentials::SameOrigin
                };
            }
            let metadata = page.map_or_else(
                || match &resource {
                    PageResource::Preload { integrity, .. } if !integrity.trim().is_empty() => {
                        vec![integrity.clone()]
                    }
                    _ => Vec::new(),
                },
                |page| page.resource_integrity(&resource),
            );
            if !metadata.is_empty() {
                integrity_by_request.insert(id, metadata);
            }
            by_request.insert(id, resource);
            request
        })
        .collect();
    (requests, by_request, integrity_by_request)
}

pub(super) fn decode_script_response(
    response: BrowserFetchResponse,
    kind: ScriptKind,
    metadata: &[String],
) -> Result<(String, String), String> {
    let response = into_fetch_result(response).map_err(|error| error.to_string())?;
    if !response.is_success() {
        return Err(format!("server returned HTTP {}", response.status));
    }
    for value in metadata {
        crate::fetch::integrity::verify(
            value,
            response.body.as_bytes(),
            matches!(
                response.response_type,
                crate::fetch::ResponseType::Basic | crate::fetch::ResponseType::Cors
            ),
        )
        .map_err(|error| error.to_string())?;
    }
    crate::engine::script::network::response::decode(response, kind)
}
