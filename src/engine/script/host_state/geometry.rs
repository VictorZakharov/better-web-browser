//! Synchronous layout checkpoints and opt-in phase timing.
use super::*;

#[derive(Default)]
pub struct LayoutFlushMetrics {
    pub(crate) hit_test_snapshot: Option<crate::engine::layout::HitTestSnapshot>,
    pub(crate) hit_test_requested: bool,
    /// A box to lay out with its unseen contents from now on.
    pub(crate) wanted_contents: Option<NodeId>,
    pub(crate) omitted_contents: Vec<NodeId>,
    /// The geometry of the previous flush, lent for the call when a part of it can be renewed.
    pub(crate) retained: Option<crate::engine::layout::engine::detached_box::RetainedGeometry>,
    pub(crate) fragments: Option<std::sync::Arc<crate::engine::layout::FragmentGeometry>>,
    pub(crate) sticky_offsets: Option<crate::engine::dom::node::NodeMap<NodeId, (f32, f32)>>,
    pub(crate) scroll_changed: bool,
    pub(crate) scroll_boxes:
        Option<crate::engine::dom::node::NodeMap<NodeId, crate::engine::layout::ScrollBox>>,
    pub(crate) resize_boxes:
        Option<crate::engine::dom::node::NodeMap<NodeId, crate::engine::layout::ResizeBox>>,
    pub(crate) content_height: Option<f32>,
    pub(crate) profile: bool,
    pub(crate) style: Duration,
    pub(crate) layout: Duration,
    pub(crate) text_measure: Duration,
    pub(crate) layout_style_changed: bool,
    pub(crate) rebuilt_rules: bool,
    pub(crate) elements: Duration,
    pub(crate) pseudos: Duration,
}

pub(crate) type LayoutFlushCallback = Box<
    dyn FnMut(
        &RenderInvalidation,
        &mut LayoutFlushMetrics,
    ) -> Option<crate::engine::dom::node::NodeMap<NodeId, RectF>>,
>;

impl HostState {
    pub(in crate::engine::script) fn flush_layout_if_needed(&mut self) {
        self.flush_layout(false, None);
    }

    /// Brings the geometry of `node` up to date, and of what it holds with `contents`. Layout
    /// leaves out contents nothing shows until a script asks where they are.
    pub(in crate::engine::script) fn flush_layout_for(
        &mut self,
        node: Option<NodeRef>,
        contents: bool,
    ) {
        self.flush_layout(false, None);
        if self.omitted_contents.is_empty() {
            return;
        }
        let Some(node) = node else {
            return;
        };
        let first = if contents {
            Some(node)
        } else {
            Node::composed_parent(&node)
        };
        // The outermost box first: those inside it are built with its contents.
        let around: Vec<_> = std::iter::successors(first, Node::composed_parent).collect();
        for node in around.iter().rev() {
            if self.omitted_contents.contains(&node.id()) {
                self.flush_layout(false, Some(node.id()));
            }
        }
    }

    pub(in crate::engine::script) fn flush_hit_test_if_needed(&mut self) {
        self.flush_layout(true, None);
    }

    fn flush_layout(&mut self, hit_test_requested: bool, wanted_contents: Option<NodeId>) {
        self.sync_embedded_viewport();
        let version = self.document.subtree_mutation_version();
        let scroll_changed = !self.sticky_offsets.is_empty()
            && (self.geometry_scroll_dirty
                || self.geometry_scroll_offset != self.document.scroll_offset.get());
        if self.has_current_layout(version, hit_test_requested)
            && !scroll_changed
            && wanted_contents.is_none()
        {
            return;
        }
        if self.layout_flush.is_none() {
            self.flush_frame_layout(hit_test_requested);
            return;
        }
        let invalidation = self.pending_layout_invalidation.take(self.mutation_count);
        let mut metrics = LayoutFlushMetrics {
            scroll_changed,
            hit_test_requested,
            wanted_contents,
            profile: self.host_call_profile.is_enabled(),
            ..LayoutFlushMetrics::default()
        };
        if self.layout_geometry_initialized
            && !hit_test_requested
            && wanted_contents.is_none()
            && self.sticky_offsets.is_empty()
        {
            metrics.retained = Some(self.lend_geometry());
        }
        let geometry = self
            .layout_flush
            .as_mut()
            .and_then(|flush| flush(&invalidation, &mut metrics));
        if let Some(retained) = metrics.retained.take() {
            self.layout_geometry = retained.node_bounds;
            self.resize_boxes = retained.resize_boxes;
            self.scroll_boxes = retained.scroll_boxes;
            self.layout_fragments = retained.fragments;
        }
        self.record_layout_profile(&metrics);
        self.install_layout(geometry, metrics, version);
    }

    #[inline]
    fn has_current_layout(&self, version: u64, hit_test_requested: bool) -> bool {
        self.layout_geometry_initialized
            && self.layout_geometry_version == version
            && (!hit_test_requested || self.hit_test_geometry_version == Some(version))
    }

    fn lend_geometry(&mut self) -> crate::engine::layout::engine::detached_box::RetainedGeometry {
        crate::engine::layout::engine::detached_box::RetainedGeometry {
            node_bounds: std::mem::take(&mut self.layout_geometry),
            resize_boxes: std::mem::take(&mut self.resize_boxes),
            scroll_boxes: std::mem::take(&mut self.scroll_boxes),
            fragments: std::mem::take(&mut self.layout_fragments),
        }
    }

    fn install_layout(
        &mut self,
        geometry: Option<crate::engine::dom::node::NodeMap<NodeId, RectF>>,
        mut metrics: LayoutFlushMetrics,
        version: u64,
    ) {
        if let Some(geometry) = geometry {
            self.layout_geometry = geometry;
            self.omitted_contents = std::mem::take(&mut metrics.omitted_contents);
            self.layout_fragments = metrics.fragments.take().unwrap_or_default();
        }
        if let Some(snapshot) = metrics.hit_test_snapshot.take() {
            self.hit_test_snapshot = snapshot;
            self.hit_test_geometry_version = Some(version);
        }
        if let Some(boxes) = metrics.resize_boxes {
            self.resize_boxes = boxes;
        }
        if let Some(boxes) = metrics.scroll_boxes {
            self.scroll_boxes = boxes;
        }
        if let Some(offsets) = metrics.sticky_offsets {
            self.sticky_offsets = offsets;
        }
        self.geometry_scroll_offset = self.document.scroll_offset.get();
        self.geometry_scroll_dirty = false;
        if let Some(height) = metrics.content_height {
            self.layout_content_height = height;
        }
        self.layout_geometry_version = version;
        self.layout_geometry_initialized = true;
        self.acknowledge_font_layout();
    }

    fn record_layout_profile(&mut self, metrics: &LayoutFlushMetrics) {
        self.host_call_profile
            .record_elapsed("layoutFlush::style", metrics.style);
        self.host_call_profile.record_elapsed(
            if metrics.rebuilt_rules {
                "layoutFlush::style-full"
            } else {
                "layoutFlush::style-incremental"
            },
            metrics.style,
        );
        self.host_call_profile
            .record_elapsed("layoutFlush::layout", metrics.layout);
        self.host_call_profile
            .record_elapsed("layoutFlush::text-measure", metrics.text_measure);
        self.host_call_profile.record_elapsed(
            if metrics.layout_style_changed {
                "layoutFlush::layout-style-change"
            } else {
                "layoutFlush::layout-intrinsic-or-initial"
            },
            metrics.layout,
        );
        self.host_call_profile
            .record_elapsed("layoutFlush::elements", metrics.elements);
        self.host_call_profile
            .record_elapsed("layoutFlush::pseudos", metrics.pseudos);
    }
}
