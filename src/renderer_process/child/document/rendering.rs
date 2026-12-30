//! Render blocking is not parser or event-loop blocking. Only runtime updates cross IPC until
//! the document's initial matching head stylesheets settle (including errors/removal).
//! https://html.spec.whatwg.org/multipage/dom.html#render-blocking-mechanism
use super::*;
use crate::engine::dom::{Node, NodeId, NodeRef};

mod frame_waits;
mod image_arrivals;
mod unseen_layout;
pub(super) use frame_waits::FrameArrivals;
use frame_waits::LoadPhase;

/// How long after an append a page still counts as feeding a player.
const MEDIA_FEEDING: Duration = Duration::from_secs(5);

pub(super) struct RenderBlocking {
    links: HashMap<NodeId, NodeRef>,
    scripts: HashMap<NodeId, NodeRef>,
    started: Instant,
    pub(super) dirty: bool,
    /// A checkpoint skipped its style refresh while rendering was blocked.
    pub(super) styles_deferred: bool,
    /// When the last frame was presented, and its style and layout time.
    pub(super) last_frame: Option<(Instant, Duration)>,
    /// A background checkpoint skipped its frame; see `background_frame_waits`.
    pub(super) frame_delayed: bool,
    /// The skipped frame has script work to show, not only arrived resources.
    pub(super) script_frame_delayed: bool,
    /// The browser asked for the next frame now, as for an assistive technology's first tree.
    pub(super) frame_requested: bool,
    /// Test mode only: the parser stopped because its time was up, and has not gone on yet.
    pub(super) parser_yielded: bool,
    /// Since when layout waits for changes nobody can see; see `unseen_layout`.
    pub(super) unseen_since: Option<Instant>,
    /// When the parser last received streamed document input, while more is expected.
    pub(super) parser_input: Option<Instant>,
    /// When script last finished appending to a media source.
    pub(super) media_fed: Option<Instant>,
}
impl Default for RenderBlocking {
    fn default() -> Self {
        Self {
            links: HashMap::new(),
            scripts: HashMap::new(),
            started: Instant::now(),
            dirty: false,
            styles_deferred: false,
            last_frame: None,
            frame_delayed: false,
            script_frame_delayed: false,
            frame_requested: false,
            parser_yielded: false,
            unseen_since: None,
            parser_input: None,
            media_fed: None,
        }
    }
}

impl DocumentRuntime {
    pub(super) fn head_links(&self) -> Vec<NodeRef> {
        self.page
            .dom
            .elements_named("head")
            .next()
            .map_or_else(Vec::new, |head| {
                Node::descendants(&head)
                    .filter(crate::engine::page::is_stylesheet)
                    .collect()
            })
    }
    pub(super) fn stylesheet_nodes(&self) -> Vec<NodeRef> {
        let document = self.page.dom.document.id();
        self.page
            .resource_elements()
            .iter()
            .filter_map(|element| element.node())
            .filter(crate::engine::page::is_stylesheet)
            .filter(|node| Node::tree_root(node).id() == document)
            .collect()
    }
    pub(super) fn record_parser_stylesheets(&mut self, previous: &[(NodeId, u64)]) {
        let written = self
            .stylesheet_nodes()
            .into_iter()
            .filter(|node| !previous.contains(&(node.id(), node.subtree_mutation_version())))
            .collect();
        self.record_written_stylesheets(written);
    }
    pub(super) fn record_written_stylesheets(&mut self, nodes: Vec<NodeRef>) {
        let head = self.head_links();
        for node in nodes {
            if Node::tree_root(&node).id() == self.page.dom.document.id()
                && self.stylesheet_pending(&node)
            {
                // HTML's script-blocking set includes parser-created body links and style
                // imports, unlike implicit head-only first-presentation blocking.
                self.rendering.scripts.insert(node.id(), node.clone());
                if head.iter().any(|candidate| candidate.id() == node.id()) {
                    self.rendering.links.insert(node.id(), node);
                }
            }
        }
    }
    pub(super) fn update_render_blockers(&mut self) {
        // Admission and release are lifecycle operations. A link that has finished, been
        // disabled, or disconnected must not become a blocker again after body insertion.
        if self.rendering.links.is_empty()
            && self.rendering.scripts.is_empty()
            && self.page.dom.elements_named("body").next().is_some()
        {
            return;
        }
        let head_links = self.head_links();
        let scripts = std::mem::take(&mut self.rendering.scripts);
        self.rendering.scripts = scripts
            .into_iter()
            .filter(|(_, node)| {
                Node::tree_root(node).id() == self.page.dom.document.id()
                    && self.stylesheet_pending(node)
            })
            .collect();
        let previous = std::mem::take(&mut self.rendering.links);
        self.rendering.links = previous
            .into_iter()
            .filter(|(id, node)| {
                head_links.iter().any(|connected| connected.id() == *id)
                    && self.stylesheet_pending(node)
            })
            .collect();
        if self.page.dom.elements_named("body").next().is_none() {
            for node in head_links {
                if node
                    .attr("blocking")
                    .is_some_and(|value| value.split_ascii_whitespace().any(|v| v == "render"))
                    && self.stylesheet_pending(&node)
                {
                    self.rendering.links.insert(node.id(), node);
                }
            }
        }
    }
    pub(super) fn rendering_is_blocked(&self) -> bool {
        if self.rendering.started.elapsed() >= Duration::from_secs(30) {
            return false;
        }
        let no_body = self.page.dom.elements_named("body").next().is_none();
        if no_body && self.parser.is_some() {
            return true;
        }
        // Asked several times per frame, long after the last blocking sheet settled.
        if self.rendering.links.is_empty() {
            return false;
        }
        self.head_links().iter().any(|node| {
            self.rendering.links.contains_key(&node.id()) && self.stylesheet_pending(node)
        })
    }
    fn stylesheet_pending(&self, node: &NodeRef) -> bool {
        stylesheet_pending(
            &self.page,
            node,
            &self.loaded_resources,
            &self.page.resources,
        )
    }
    pub(super) fn parser_stylesheets_pending(&self) -> bool {
        self.rendering.scripts.values().any(|node| {
            Node::tree_root(node).id() == self.page.dom.document.id()
                && self.stylesheet_pending(node)
        })
    }
    /// Whether a checkpoint must refresh styles although nothing invalidated them since.
    pub(super) fn styles_deferred(&self) -> bool {
        self.rendering.styles_deferred && !self.rendering_is_blocked()
    }
    /// Refreshes styles at a rendering checkpoint, after `invalidation` or throughout. While
    /// rendering is blocked no frame is presented and layout waits (see
    /// `rebuild_layout_for_invalidation`), so the cascade waits as well: recomputing it for each
    /// parsed chunk of a long document before its stylesheets arrive is wasted work. Resources
    /// are still discovered; the first unblocked checkpoint restyles the whole document.
    pub(super) fn refresh_checkpoint_styles(
        &mut self,
        invalidation: Option<&crate::engine::invalidation::RenderInvalidation>,
    ) -> StyleRefreshStats {
        let (width, height) = (self.viewport.style_width, self.viewport.height);
        if self.rendering_is_blocked() {
            self.page.refresh_resources_deferring_styles(width, height);
            self.rendering.styles_deferred = true;
            self.rendering.dirty = true;
            return StyleRefreshStats::default();
        }
        let deferred = std::mem::take(&mut self.rendering.styles_deferred);
        match invalidation {
            Some(invalidation) if !deferred => self
                .page
                .refresh_resources_after_invalidation_for_viewport(width, height, invalidation),
            _ => self.page.refresh_resources_for_viewport(width, height),
        }
    }
    pub(super) fn rendering_deadline(&self) -> Option<u64> {
        if self.rendering_is_blocked() {
            return Some(micros(
                Duration::from_secs(30).saturating_sub(self.rendering.started.elapsed()),
            ));
        }
        // Wake when the wait ends; that checkpoint decides again.
        let delayed = self.rendering.frame_delayed.then(|| {
            micros(
                self.background_frame_remaining(FrameArrivals {
                    resources: self.resource_render_pending,
                    only: !self.rendering.script_frame_delayed,
                    tasks_ready: false,
                })
                .unwrap_or_default(),
            )
        });
        let unseen = self.unseen_layout_remaining().map(micros);
        delayed.into_iter().chain(unseen).min()
    }
    /// Whether a scheduled rendering checkpoint skips its frame; see `frame_waits`.
    pub(super) fn background_frame_waits(&self, arrivals: FrameArrivals) -> bool {
        self.background_frame_remaining(arrivals).is_some()
    }
    fn background_frame_remaining(&self, arrivals: FrameArrivals) -> Option<Duration> {
        if self.rendering_is_blocked() || self.rendering.frame_requested {
            return None;
        }
        let streaming = self
            .rendering
            .parser_input
            .filter(|_| self.parser.is_some() && !self.parser_scripts.blocked());
        let load = match streaming {
            Some(input) => LoadPhase::Streaming(input),
            None if self.parser.is_some()
                || self
                    .script_runtime
                    .as_ref()
                    .is_some_and(|runtime| !runtime.document_load_finished()) =>
            {
                LoadPhase::Loading
            }
            None if self.is_feeding_media() => LoadPhase::FeedingMedia,
            None => LoadPhase::Loaded,
        };
        frame_waits::remaining(Instant::now(), self.rendering.last_frame?, load, arrivals)
    }
    /// Whether script appended media lately. Live streams append at least every few seconds.
    fn is_feeding_media(&self) -> bool {
        self.rendering
            .media_fed
            .is_some_and(|fed| fed.elapsed() < MEDIA_FEEDING)
    }
    /// Skips this checkpoint's frame (see `background_frame_waits`). Arrived resources and the
    /// style invalidation carry over to whichever path presents the next frame.
    pub(super) fn delay_background_frame(
        &mut self,
        outcome: ScriptOutcome,
        resources: [bool; 3],
        load: PageLoadReport,
    ) -> AdvanceResult {
        self.defer_background_frame(&outcome, resources);
        let mut update = self.blocked_render_update(outcome, load, None);
        if let AdvanceResult::Runtime(update) = &mut update {
            update.clock_advanced = true;
        }
        update
    }
    /// Carries a skipped frame's style invalidation and arrived resources to the next frame.
    fn defer_background_frame(&mut self, outcome: &ScriptOutcome, resources: [bool; 3]) {
        self.rendering.script_frame_delayed |= outcome.render_requested;
        if outcome.render_requested || !outcome.invalidation.is_empty() {
            let (width, height) = (self.viewport.style_width, self.viewport.height);
            let invalidation = if outcome.invalidation.is_empty() {
                crate::engine::invalidation::RenderInvalidation::full(self.page.dom.document.id())
            } else {
                outcome.invalidation.clone()
            };
            self.page
                .defer_style_invalidation(width, height, &invalidation);
            self.rendering.dirty = true;
        }
        let [render, style, non_style] = resources;
        self.resource_render_pending |= render;
        self.resource_style_refresh_pending |= style;
        self.resource_non_style_render_pending |= non_style;
        self.rendering.frame_delayed = true;
    }
    pub(super) fn blocked_render_update(
        &mut self,
        outcome: ScriptOutcome,
        load: PageLoadReport,
        wheel: Option<WheelAcknowledgement>,
    ) -> AdvanceResult {
        self.rendering.dirty = true;
        let next_timer_micros = self.next_timer_micros();
        AdvanceResult::Runtime(Box::new(RendererRuntimeUpdate {
            document: self.id,
            clock_advanced: false,
            load,
            next_timer_micros,
            runtime: runtime_report_with_wheel(
                outcome,
                self.script_runtime.is_some(),
                self.media_runtime_report(),
                wheel,
            ),
        }))
    }
}

// Both normal parser checkpoints and synchronous written scripts use the same stylesheet
// applicability, response, and admission policy. Unadmitted resources cannot block forever.
pub(super) fn stylesheet_pending(
    page: &Page,
    node: &NodeRef,
    loaded: &HashSet<PageResource>,
    admitted: &[PageResource],
) -> bool {
    page.stylesheet_applies(node)
        && page.stylesheet_dependencies(node).urls.iter().any(|url| {
            let resource = PageResource::Stylesheet { url: url.clone() };
            !loaded.contains(&resource)
                && (admitted.contains(&resource)
                    || admitted
                        .iter()
                        .filter(|r| matches!(r, PageResource::Stylesheet { .. }))
                        .count()
                        < crate::limits::MAX_STYLESHEETS)
        })
}
