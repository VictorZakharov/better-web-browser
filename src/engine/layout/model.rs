mod controls;
mod resize;
mod text;
pub use controls::{CheckableState, ControlKind, ControlSpec, FormSpec, SelectOption};
pub use text::{FontSpec, PositionedGlyph, ShapedText, TextMeasurer};
pub(super) mod fragments;
use super::*;
pub use fragments::{FragmentGeometry, TextCluster, TextGeometry};
pub use resize::ResizeBox;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub fn inset(self, edges: ResolvedEdges) -> Self {
        Self {
            x: self.x + edges.left,
            y: self.y + edges.top,
            width: (self.width - edges.horizontal()).max(0.0),
            height: (self.height - edges.vertical()).max(0.0),
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// Renderer-local CSS paint-phase ownership; consumed by layout before presentation.
    PaintBoundary {
        kind: u8,
        entering: bool,
        level: i32,
        isolates: bool,
        node_id: Option<NodeId>,
    },
    /// Renderer-local anchors survive paint-group reordering and are stripped before IPC.
    NodeBoundary {
        node_id: NodeId,
        entering: bool,
    },
    BeginClip {
        bounds: RectF,
    },
    EndClip {
        bounds: RectF,
    },
    BeginOpacity {
        bounds: RectF,
        opacity: f32,
        /// Samples `opacity` over time while an effect runs.
        track: Option<std::sync::Arc<crate::engine::motion::OpacityTrack>>,
    },
    EndOpacity {
        bounds: RectF,
    },
    /// A retained 2D coordinate system. Bounds describe transformed ink, not normal flow.
    BeginTransform {
        bounds: RectF,
        matrix: crate::engine::affine::Affine2D,
        /// Samples `matrix` over time while an effect runs.
        motion: Option<Box<crate::engine::motion::TransformMotion>>,
    },
    EndTransform {
        bounds: RectF,
    },
    /// Renderer-local mask image layers, resolved before bounded IPC publication.
    BeginCssMask {
        bounds: RectF,
        layers: Vec<DisplayItem>,
        /// How each layer combines with the ones before it; missing entries use `add`.
        operators: Vec<crate::engine::css::MaskComposite>,
        /// A `clip-path` polygon. The mask is then its coverage alone and `layers` is empty.
        outline: Option<crate::engine::css::ClipOutline>,
    },
    BeginMask {
        bounds: RectF,
        url: String,
    },
    EndMask {
        bounds: RectF,
    },
    SolidRect {
        rect: RectF,
        color: Color,
        radius: f32,
    },
    BorderRect {
        rect: RectF,
        widths: [f32; 4],
        colors: [Color; 4],
        radius: f32,
    },
    /// Only `rect` changes once a run is laid out, so replaying or translating a retained text
    /// item shares its text, link and glyphs instead of copying them.
    Text {
        rect: RectF,
        text: std::sync::Arc<str>,
        font: FontSpec,
        color: Color,
        link: Option<std::sync::Arc<str>>,
        /// Stable renderer DOM target for hit-testable text such as anchor contents.
        node_id: Option<NodeId>,
        /// Renderer-local: the node whose computed `color` this run was painted with, so a
        /// color-only restyle can repaint it without layout (`try_refresh_text_color`). Not
        /// sent to the browser.
        color_owner: Option<NodeId>,
        raster_run_id: u64,
        glyphs: std::sync::Arc<[PositionedGlyph]>,
    },
    Image {
        rect: RectF,
        /// Replaced content may paint outside its element, but never outside its content box.
        clip: Option<RectF>,
        url: String,
        alt: String,
        tint: Option<Color>,
        /// Drawn at another size without mixing neighboring pixels (`image-rendering`).
        pixelated: bool,
    },
    /// Renderer-local replaced element. The child document is composed before IPC.
    EmbeddedFrame {
        rect: RectF,
        node_id: NodeId,
    },
    BackgroundImage {
        clip_rect: RectF,
        tile_rect: RectF,
        url: String,
        repeat_x: bool,
        repeat_y: bool,
        pixelated: bool,
    },
    /// Renderer-local generated CSS image; rasterized through the existing image pipeline.
    CssGradient {
        clip_rect: RectF,
        tile_rect: RectF,
        gradient: crate::engine::css::images::gradient::geometry::ResolvedGradient,
        radius: f32,
        repeat_x: bool,
        repeat_y: bool,
    },
    /// Renderer-local ink only. It never changes scrollable overflow or hit boxes.
    CssBoxShadow {
        bounds: RectF,
        edge: RectF,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
        radius: f32,
        color: Color,
        inset: bool,
    },
    Control(Box<ControlSpec>),
}

#[derive(Debug, Clone, Default)]
pub struct LayoutOutput {
    /// Bounded renderer-local ownership for independent viewport-fixed paint ranges.
    pub(crate) fixed_layers: super::engine::fixed_layers::FixedLayers,
    /// Exact local boxes and matrices for nested transformed geometry and hit tests.
    pub(crate) transformed: super::transforms::Geometry,
    /// Immutable when published to script; never serialized to the browser process.
    pub fragments: std::sync::Arc<FragmentGeometry>,
    pub(crate) sticky_offsets: crate::engine::dom::node::NodeMap<NodeId, (f32, f32)>,
    pub sticky_layers: Vec<super::StickyLayer>,
    /// Renderer-local scrollports; positions are unscrolled document coordinates.
    pub scroll_boxes: crate::engine::dom::node::NodeMap<NodeId, super::ScrollBox>,
    /// Native rectangular clip paths, retained for input hit testing.
    pub clip_paths: crate::engine::dom::node::NodeMap<NodeId, RectF>,
    /// Computed visibility and pointer-events eligibility for input hit testing.
    pub hit_excluded: HashSet<NodeId>,
    pub items: Vec<DisplayItem>,
    pub content_height: f32,
    pub background: Color,
    pub forms: HashMap<NodeId, FormSpec>,
    /// Renderer-local element border boxes used only by opt-in page diagnostics.
    /// Boxes laid out without their contents, which nothing shows. See `BoxTree`.
    pub(crate) omitted_contents: Vec<NodeId>,
    pub node_bounds: crate::engine::dom::node::NodeMap<NodeId, RectF>,
    /// Untransformed used boxes, retained in the renderer for ResizeObserver (never sent over IPC).
    pub resize_boxes: crate::engine::dom::node::NodeMap<NodeId, ResizeBox>,
    /// Renderer-local back-to-front element order used by fallback hit testing. This stays next
    /// to layout rather than the wire presentation so input and paint use one stacking result.
    pub node_paint_order: Vec<NodeId>,
}

#[derive(Debug, Clone)]
pub(super) enum InlineAtom {
    BlockBox {
        node: NodeRef,
        height_basis: Option<f32>,
    },
    Text {
        text: String,
        font: FontSpec,
        color: Color,
        link: Option<String>,
        node_id: Option<NodeId>,
        source_node: Option<NodeId>,
        /// The node whose computed style supplied `color`; see `DisplayItem::Text`.
        color_owner: Option<NodeId>,
        source_units: Vec<fragments::SourceUnit>,
        text_transform: TextTransform,
        small_caps: bool,
        visible: bool,
        preserve_space: bool,
        line_height: f32,
        normal_line_height: bool,
        no_wrap: bool,
        breaks: WordBreaks,
    },
    Image {
        resize_box: ResizeBox,
        url: String,
        alt: String,
        tint: Option<Color>,
        node_id: NodeId,
        visible: bool,
        width: f32,
        height: f32,
        inset_x: f32,
        inset_y: f32,
        image_width: f32,
        image_height: f32,
        relative_offset: (f32, f32),
        transform: super::transforms::UsedTransform,
        opacity: f32,
    },
    Control {
        spec: Box<ControlSpec>,
        width: f32,
        height: f32,
        inset_x: f32,
        inset_y: f32,
        control_width: f32,
        control_height: f32,
        opacity: f32,
    },
    InlineBox {
        children: Vec<InlineAtom>,
        style: Box<ComputedStyle>,
        node_id: Option<NodeId>,
    },
    Placeholder {
        resize_box: ResizeBox,
        width: f32,
        height: f32,
        node_id: Option<NodeId>,
    },
    /// A float between inline siblings, placed when line breaking reaches it.
    Float {
        node: NodeRef,
    },
    Break,
}

#[derive(Clone, Copy)]
pub(super) struct InlineContainingBlock {
    pub(super) width: f32,
    pub(super) height: Option<f32>,
}

#[derive(Clone, Copy)]
pub(super) struct MeasuredAtom<'a> {
    pub(super) atom: &'a InlineAtom,
    pub(super) text: Option<&'a str>,
    /// Where `text` starts in the atom's text: past a space that the line start removes, or
    /// where the previous line broke the word.
    pub(super) text_start: usize,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) content_height: f32,
    pub(super) no_wrap: bool,
    pub(super) break_before: bool,
}

impl<'a> MeasuredAtom<'a> {
    /// An atom without text that never starts a line by itself.
    pub(super) fn unbroken(atom: &'a InlineAtom, width: f32, height: f32) -> Self {
        Self {
            atom,
            text: None,
            text_start: 0,
            width,
            height,
            content_height: height,
            no_wrap: false,
            break_before: false,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct CachedAtomMeasurement {
    pub(super) text_start: Option<usize>,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) content_height: f32,
    pub(super) no_wrap: bool,
    pub(super) break_before: bool,
}

impl CachedAtomMeasurement {
    pub(super) fn for_atom<'a>(&self, atom: &'a InlineAtom) -> MeasuredAtom<'a> {
        let text = match (atom, self.text_start) {
            (InlineAtom::Text { text, .. }, Some(start)) => text.get(start..),
            _ => None,
        };
        MeasuredAtom {
            atom,
            text,
            text_start: self.text_start.unwrap_or(0),
            width: self.width,
            height: self.height,
            content_height: self.content_height,
            no_wrap: self.no_wrap,
            break_before: self.break_before,
        }
    }
}

impl From<&MeasuredAtom<'_>> for CachedAtomMeasurement {
    fn from(measured: &MeasuredAtom<'_>) -> Self {
        Self {
            text_start: measured.text.map(|_| measured.text_start),
            width: measured.width,
            height: measured.height,
            content_height: measured.content_height,
            no_wrap: measured.no_wrap,
            break_before: measured.break_before,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct InlineBoxMetrics {
    pub(super) margin: ResolvedEdges,
    pub(super) border: ResolvedEdges,
    pub(super) padding: ResolvedEdges,
    pub(super) border_box_width: f32,
    pub(super) border_box_height: f32,
    pub(super) children_width: f32,
}

pub(super) struct GridItemPlacement {
    pub(super) node: NodeRef,
    pub(super) column: usize,
    pub(super) column_end: usize,
    pub(super) row: usize,
    pub(super) row_end: usize,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct GridAreaBounds {
    pub(super) row: usize,
    pub(super) row_end: usize,
    pub(super) column: usize,
    pub(super) column_end: usize,
}

pub(super) struct GridTemplateAreas {
    pub(super) row_count: usize,
    pub(super) column_count: usize,
    pub(super) areas: HashMap<String, GridAreaBounds>,
}

#[derive(Clone)]
pub(super) struct FlexItem {
    pub(super) node: Option<NodeRef>,
    pub(super) anonymous_atoms: Vec<InlineAtom>,
    pub(super) basis: f32,
    /// The least main size of a row item. Zero where it is not measured.
    pub(super) minimum: f32,
    pub(super) grow: f32,
    pub(super) shrink: f32,
    pub(super) margin_start_auto: bool,
    pub(super) margin_end_auto: bool,
}

impl FlexItem {
    /// The size of the item before it grows or shrinks.
    pub(super) fn hypothetical(&self) -> f32 {
        self.basis.max(self.minimum)
    }
}
