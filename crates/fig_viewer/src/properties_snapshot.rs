//! Read-only "snapshot" model of the Fanta properties panel: the field
//! metadata, per-section value structs, and the free functions that build them
//! from the current document each frame. Rendering and mutation live in
//! `properties_panel` / `properties_ops`.

use std::collections::HashMap;

use fanta_canvas::transform_angle;
use fanta_doc::{
    Action, AxisSizing, BlendMode, Blur, BlurKind, BoundProp, Bounds, CanvasNode,
    Color as FantaColor, ComponentDef, ComponentId, ComponentLibrary, ComponentPropId,
    ComponentPropKind, CounterAlign, Doc, Fill, Gradient, ImageFitMode, InstanceNode, LayoutMode,
    NodeData, NodeFlags, NodeId, PrimaryAlign, Reaction, Shadow, ShadowKind, StrokeAlign,
    TextAlign, TextAutoResize, Transform2D, Trigger, UnitInterval, VAlign as TextVAlign, VarValue,
};
use glam::DVec2;
use smallvec::SmallVec;
use ui::prelude::*;

use crate::color_picker::GradientKind;
use crate::component_properties::{
    can_create_variant_property, component_binding_candidates, component_property_accepts_binding,
};
use crate::document::FigDocument;
use crate::inspector_widgets::AlignGlyph;
use crate::properties_ops::format_number;

pub(crate) const MIXED_VALUE: &str = "–";

/// Above this many selected nodes the multi-select snapshot degrades to a
/// count summary (Figma-style): the per-node geometry reads and the
/// selection-colors scan are skipped, every field reads as mixed, and the
/// properties panel stops re-rendering on transient drag frames. Without the
/// cap, a select-all on a large page re-derived O(selection) geometry on
/// every event and every render.
pub(crate) const MULTI_SELECTION_DETAIL_LIMIT: usize = 1_000;

/// One editable value in the inspector; identifies which node property the
/// shared inline editor (or an in-flight scrub / color-picker session) is
/// currently bound to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum InspectorField {
    Name(NodeId),
    X(NodeId),
    Y(NodeId),
    Width(NodeId),
    Height(NodeId),
    Rotation(NodeId),
    CornerRadius(NodeId),
    /// One entry of the per-corner radii, indexed [TL, TR, BR, BL].
    CornerRadiusCorner {
        id: NodeId,
        corner: usize,
    },
    /// Squircle corner smoothing, edited as a whole percent (0–100 ⇒ 0.0–1.0).
    CornerSmoothing(NodeId),
    Opacity(NodeId),
    FillColor {
        id: NodeId,
        index: usize,
    },
    /// One paint's own opacity, as a whole percent: a solid's alpha channel, an
    /// image fill's `opacity`. Gradients carry their alpha per stop and have no
    /// paint-level opacity, so they never bind this field.
    PaintOpacity {
        id: NodeId,
        index: usize,
        is_stroke: bool,
    },
    /// A gradient fill/stroke bound to the gradient editor popover. Distinct
    /// from [`InspectorField::FillColor`] so the panel routes gradient edits to
    /// the gradient editor rather than the solid HSV picker. `is_stroke`
    /// selects the paint list.
    Gradient {
        id: NodeId,
        index: usize,
        is_stroke: bool,
    },
    StrokeColor {
        id: NodeId,
        index: usize,
    },
    StrokeWidth {
        id: NodeId,
        index: usize,
    },
    /// Text content of a virtual clone inside a component instance, edited
    /// from the panel as a [`SetInstanceOverride`] — Figma's "Content" field
    /// for instance text.
    ///
    /// [`SetInstanceOverride`]: fanta_doc::Operation::SetInstanceOverride
    InstanceText {
        id: NodeId,
        path: fanta_doc::OverridePath,
    },
    /// One canvas comment's text, addressed by the page node and comment id.
    CommentText {
        page: NodeId,
        id: String,
    },
    FontFamily(NodeId),
    FontSize(NodeId),
    LineHeight(NodeId),
    LetterSpacing(NodeId),
    LayoutGapH(NodeId),
    LayoutGapV(NodeId),
    LayoutPadH(NodeId),
    LayoutPadV(NodeId),
    LayoutMinWidth(NodeId),
    LayoutMaxWidth(NodeId),
    LayoutMinHeight(NodeId),
    LayoutMaxHeight(NodeId),
    EffectOffsetX {
        id: NodeId,
        index: usize,
    },
    EffectOffsetY {
        id: NodeId,
        index: usize,
    },
    EffectBlur {
        id: NodeId,
        index: usize,
    },
    EffectSpread {
        id: NodeId,
        index: usize,
    },
    EffectColor {
        id: NodeId,
        index: usize,
    },
    /// Radius of one entry of the node's blur stack (layer / background).
    BlurRadius {
        id: NodeId,
        index: usize,
    },
    /// A text node's glyph color: its Fill section is one color row, not a
    /// paint stack.
    TextColor(NodeId),
    InstanceTextProp {
        id: NodeId,
        prop: ComponentPropId,
    },
    InstanceNumberProp {
        id: NodeId,
        prop: ComponentPropId,
    },
    InstanceColorProp {
        id: NodeId,
        prop: ComponentPropId,
    },
    /// A distinct solid color across a multi-node selection. Editing it
    /// replaces that color everywhere in the selection, so the field binds a
    /// color rather than a node.
    SelectionColor {
        from: FantaColor,
    },
    PageBackground(NodeId),
}

/// The node a field belongs to, for snapshotting before a scrub / picker
/// session. `None` for fields that address the whole selection rather than one
/// node — those commit directly and never stage a per-node preview.
pub(crate) fn field_node(field: &InspectorField) -> Option<NodeId> {
    Some(match field {
        InspectorField::Name(id)
        | InspectorField::X(id)
        | InspectorField::Y(id)
        | InspectorField::Width(id)
        | InspectorField::Height(id)
        | InspectorField::Rotation(id)
        | InspectorField::CornerRadius(id)
        | InspectorField::CornerSmoothing(id)
        | InspectorField::Opacity(id)
        | InspectorField::TextColor(id)
        | InspectorField::FontFamily(id)
        | InspectorField::FontSize(id)
        | InspectorField::LineHeight(id)
        | InspectorField::LetterSpacing(id)
        | InspectorField::LayoutGapH(id)
        | InspectorField::LayoutGapV(id)
        | InspectorField::LayoutPadH(id)
        | InspectorField::LayoutPadV(id)
        | InspectorField::LayoutMinWidth(id)
        | InspectorField::LayoutMaxWidth(id)
        | InspectorField::LayoutMinHeight(id)
        | InspectorField::LayoutMaxHeight(id)
        | InspectorField::PageBackground(id)
        | InspectorField::CornerRadiusCorner { id, .. }
        | InspectorField::FillColor { id, .. }
        | InspectorField::PaintOpacity { id, .. }
        | InspectorField::Gradient { id, .. }
        | InspectorField::StrokeColor { id, .. }
        | InspectorField::StrokeWidth { id, .. }
        | InspectorField::EffectOffsetX { id, .. }
        | InspectorField::EffectOffsetY { id, .. }
        | InspectorField::EffectBlur { id, .. }
        | InspectorField::EffectSpread { id, .. }
        | InspectorField::EffectColor { id, .. }
        | InspectorField::BlurRadius { id, .. }
        | InspectorField::InstanceTextProp { id, .. }
        | InspectorField::InstanceNumberProp { id, .. }
        | InspectorField::InstanceColorProp { id, .. }
        | InspectorField::InstanceText { id, .. } => *id,
        InspectorField::CommentText { page, .. } => *page,
        InspectorField::SelectionColor { .. } => return None,
    })
}

/// The field Tab jumps to from `field` — its 2-up partner (X↔Y, W↔H, R↔
/// smoothing, LH↔LS, gaps, pads, effect pairs), or the next corner of the
/// per-corner radius grid.
pub(crate) fn paired_field(field: &InspectorField) -> Option<InspectorField> {
    Some(match field {
        InspectorField::X(id) => InspectorField::Y(*id),
        InspectorField::Y(id) => InspectorField::X(*id),
        InspectorField::Width(id) => InspectorField::Height(*id),
        InspectorField::Height(id) => InspectorField::Width(*id),
        InspectorField::CornerRadius(id) => InspectorField::CornerSmoothing(*id),
        InspectorField::CornerSmoothing(id) => InspectorField::CornerRadius(*id),
        InspectorField::CornerRadiusCorner { id, corner } => InspectorField::CornerRadiusCorner {
            id: *id,
            corner: (corner + 1) % 4,
        },
        InspectorField::LineHeight(id) => InspectorField::LetterSpacing(*id),
        InspectorField::LetterSpacing(id) => InspectorField::LineHeight(*id),
        InspectorField::LayoutGapH(id) => InspectorField::LayoutGapV(*id),
        InspectorField::LayoutGapV(id) => InspectorField::LayoutGapH(*id),
        InspectorField::LayoutPadV(id) => InspectorField::LayoutPadH(*id),
        InspectorField::LayoutPadH(id) => InspectorField::LayoutPadV(*id),
        InspectorField::LayoutMinWidth(id) => InspectorField::LayoutMaxWidth(*id),
        InspectorField::LayoutMaxWidth(id) => InspectorField::LayoutMinWidth(*id),
        InspectorField::LayoutMinHeight(id) => InspectorField::LayoutMaxHeight(*id),
        InspectorField::LayoutMaxHeight(id) => InspectorField::LayoutMinHeight(*id),
        InspectorField::EffectOffsetX { id, index } => InspectorField::EffectOffsetY {
            id: *id,
            index: *index,
        },
        InspectorField::EffectOffsetY { id, index } => InspectorField::EffectOffsetX {
            id: *id,
            index: *index,
        },
        InspectorField::EffectBlur { id, index } => InspectorField::EffectSpread {
            id: *id,
            index: *index,
        },
        InspectorField::EffectSpread { id, index } => InspectorField::EffectBlur {
            id: *id,
            index: *index,
        },
        _ => return None,
    })
}

/// Clamp a scrubbed value to the field's legal range so dragging can't produce
/// values the commit path would reject.
pub(crate) fn clamp_field_value(field: &InspectorField, value: f64) -> f64 {
    match field {
        InspectorField::Opacity(_)
        | InspectorField::CornerSmoothing(_)
        | InspectorField::PaintOpacity { .. } => value.clamp(0.0, 100.0),
        InspectorField::Width(_) | InspectorField::Height(_) | InspectorField::FontSize(_) => {
            value.max(1.0)
        }
        InspectorField::LineHeight(_) => value.max(0.1),
        InspectorField::CornerRadius(_)
        | InspectorField::CornerRadiusCorner { .. }
        | InspectorField::StrokeWidth { .. }
        | InspectorField::EffectBlur { .. }
        | InspectorField::BlurRadius { .. }
        | InspectorField::LayoutGapH(_)
        | InspectorField::LayoutGapV(_)
        | InspectorField::LayoutPadH(_)
        | InspectorField::LayoutPadV(_)
        | InspectorField::LayoutMinWidth(_)
        | InspectorField::LayoutMaxWidth(_)
        | InspectorField::LayoutMinHeight(_)
        | InspectorField::LayoutMaxHeight(_) => value.max(0.0),
        _ => value,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlignCommand {
    Left,
    CenterHorizontal,
    Right,
    Top,
    MiddleVertical,
    Bottom,
    DistributeHorizontal,
    DistributeVertical,
}

pub(crate) const HORIZONTAL_ALIGN_BUTTONS: [(AlignGlyph, &str, AlignCommand); 3] = [
    (AlignGlyph::Left, "Align Left", AlignCommand::Left),
    (
        AlignGlyph::CenterH,
        "Align Horizontal Centers",
        AlignCommand::CenterHorizontal,
    ),
    (AlignGlyph::Right, "Align Right", AlignCommand::Right),
];

pub(crate) const VERTICAL_ALIGN_BUTTONS: [(AlignGlyph, &str, AlignCommand); 3] = [
    (AlignGlyph::Top, "Align Top", AlignCommand::Top),
    (
        AlignGlyph::CenterV,
        "Align Vertical Centers",
        AlignCommand::MiddleVertical,
    ),
    (AlignGlyph::Bottom, "Align Bottom", AlignCommand::Bottom),
];

pub(crate) const DISTRIBUTE_BUTTONS: [(AlignGlyph, &str, AlignCommand); 2] = [
    (
        AlignGlyph::DistributeH,
        "Distribute Horizontally",
        AlignCommand::DistributeHorizontal,
    ),
    (
        AlignGlyph::DistributeV,
        "Distribute Vertically",
        AlignCommand::DistributeVertical,
    ),
];

pub(crate) const PRIMARY_ALIGNS: [(PrimaryAlign, &str); 5] = [
    (PrimaryAlign::Start, "Start"),
    (PrimaryAlign::Center, "Center"),
    (PrimaryAlign::End, "End"),
    (PrimaryAlign::SpaceBetween, "Space Between"),
    (PrimaryAlign::SpaceEvenly, "Space Evenly"),
];

pub(crate) const COUNTER_ALIGNS: [(CounterAlign, &str); 5] = [
    (CounterAlign::Start, "Start"),
    (CounterAlign::Center, "Center"),
    (CounterAlign::End, "End"),
    (CounterAlign::Stretch, "Stretch"),
    (CounterAlign::Baseline, "Baseline"),
];

pub(crate) const IMAGE_FIT_MODES: [(ImageFitMode, &str); 4] = [
    (ImageFitMode::Fill, "Fill"),
    (ImageFitMode::Fit, "Fit"),
    (ImageFitMode::Stretch, "Stretch"),
    (ImageFitMode::Tile, "Tile"),
];

pub(crate) const STROKE_ALIGNS: [(StrokeAlign, &str); 3] = [
    (StrokeAlign::Inside, "Inside"),
    (StrokeAlign::Center, "Center"),
    (StrokeAlign::Outside, "Outside"),
];

pub(crate) const LAYOUT_MODES: [(LayoutMode, &str); 3] = [
    (LayoutMode::Horizontal, "Horizontal"),
    (LayoutMode::Vertical, "Vertical"),
    (LayoutMode::Grid, "Grid"),
];

pub(crate) const AXIS_SIZINGS: [(AxisSizing, &str); 2] = [
    (AxisSizing::Fixed, "Fixed"),
    (AxisSizing::Hug, "Hug contents"),
];

pub(crate) const LAYOUT_CHILD_RESIZES: [(bool, &str); 2] =
    [(false, "Fixed width"), (true, "Fill container")];

pub(crate) const STACKING_ORDERS: [(bool, &str); 2] =
    [(false, "Last on top"), (true, "First on top")];

pub(crate) const TEXT_RESIZE_MODES: [(TextAutoResize, &str); 3] = [
    (TextAutoResize::None, "Fixed"),
    (TextAutoResize::WidthAndHeight, "Auto width"),
    (TextAutoResize::Height, "Auto height"),
];

pub(crate) const SHADOW_KINDS: [(ShadowKind, &str); 2] = [
    (ShadowKind::Drop, "Drop shadow"),
    (ShadowKind::Inner, "Inner shadow"),
];

pub(crate) const BLUR_KINDS: [(BlurKind, &str); 2] = [
    (BlurKind::Layer, "Layer blur"),
    (BlurKind::Background, "Background blur"),
];

pub(crate) const BLEND_MODES: [(BlendMode, &str); 26] = [
    (BlendMode::Normal, "Normal"),
    (BlendMode::Multiply, "Multiply"),
    (BlendMode::Screen, "Screen"),
    (BlendMode::Overlay, "Overlay"),
    (BlendMode::Darken, "Darken"),
    (BlendMode::DarkerColor, "Darker Color"),
    (BlendMode::Lighten, "Lighten"),
    (BlendMode::LighterColor, "Lighter Color"),
    (BlendMode::ColorDodge, "Color Dodge"),
    (BlendMode::LinearDodge, "Linear Dodge"),
    (BlendMode::ColorBurn, "Color Burn"),
    (BlendMode::LinearBurn, "Linear Burn"),
    (BlendMode::HardLight, "Hard Light"),
    (BlendMode::SoftLight, "Soft Light"),
    (BlendMode::VividLight, "Vivid Light"),
    (BlendMode::LinearLight, "Linear Light"),
    (BlendMode::PinLight, "Pin Light"),
    (BlendMode::HardMix, "Hard Mix"),
    (BlendMode::Difference, "Difference"),
    (BlendMode::Exclusion, "Exclusion"),
    (BlendMode::Subtract, "Subtract"),
    (BlendMode::Divide, "Divide"),
    (BlendMode::Hue, "Hue"),
    (BlendMode::Saturation, "Saturation"),
    (BlendMode::Color, "Color"),
    (BlendMode::Luminosity, "Luminosity"),
];

/// The OpenType weights the typography dropdown offers. The model stores the
/// numeric weight (100–900), so an intermediate value round-trips untouched and
/// is labeled with its exact number instead of snapping onto the nearest stop.
pub(crate) const FONT_WEIGHTS: [(u16, &str); 9] = [
    (100, "Thin"),
    (200, "Extra Light"),
    (300, "Light"),
    (400, "Regular"),
    (500, "Medium"),
    (600, "Semi Bold"),
    (700, "Bold"),
    (800, "Extra Bold"),
    (900, "Black"),
];

/// The paint types the fill/stroke type selector offers, in cycle order.
pub(crate) const PAINT_KINDS: [PaintKind; 5] = [
    PaintKind::Solid,
    PaintKind::Gradient(GradientKind::Linear),
    PaintKind::Gradient(GradientKind::Radial),
    PaintKind::Gradient(GradientKind::Angular),
    PaintKind::Gradient(GradientKind::Diamond),
];

pub(crate) fn paint_kind_label(kind: PaintKind) -> &'static str {
    match kind {
        PaintKind::Solid => "Solid",
        PaintKind::Gradient(gradient_kind) => gradient_kind.label(),
    }
}

pub(crate) enum InspectorSnapshot {
    Message(SharedString),
    Ready {
        editable: bool,
        selection_len: usize,
        body: InspectorBody,
    },
}

pub(crate) enum InspectorBody {
    Page(PageSection),
    Node(Box<NodeSection>),
    Multi(MultiSection),
}

pub(crate) struct PageSection {
    pub(crate) id: Option<NodeId>,
    pub(crate) name: String,
    pub(crate) background: Option<PageBackgroundValue>,
    /// The page's comment pins, in pin-number order.
    pub(crate) comments: Vec<CommentSnapshot>,
}

pub(crate) struct CommentSnapshot {
    pub(crate) id: String,
    /// 1-based pin number shown on the canvas.
    pub(crate) number: usize,
    pub(crate) text: SharedString,
    pub(crate) author: SharedString,
    pub(crate) replies: usize,
    pub(crate) attachments: usize,
    pub(crate) mentions: usize,
    pub(crate) skill: Option<SharedString>,
    pub(crate) resolved: bool,
    pub(crate) motion_label: Option<SharedString>,
}

pub(crate) enum PageBackgroundValue {
    None,
    Solid(FantaColor),
    Other(SharedString),
}

/// What the inspector treats the selected node as. Computed once per snapshot
/// build; every section's visibility keys off it (see the section matrix in
/// [`FantaPropertiesPanel::render`]). Deliberately coarser than [`NodeData`]:
/// the original Fanta inspector has no per-shape subtype — rect, ellipse, star,
/// line and boolean-op results all read as one "Shape".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    /// A `Group` that paints a surface (`is_frame_surface`).
    Frame,
    /// A plain `Group` with no surface of its own.
    Group,
    Shape,
    Text,
    Image,
    Instance,
    /// The root of a `ComponentDef` — overrides the underlying data variant.
    Component,
    /// `NodeGraph` / `AiArtifact` / `Embed` (and the out-of-scope media kinds):
    /// generic wrapper sections only.
    Other,
}

impl NodeKind {
    /// Corner radius, corner smoothing and the frame/group paint stack all key
    /// off "does this node carry a corner-capable surface".
    pub(crate) fn is_corner_capable(self) -> bool {
        matches!(
            self,
            Self::Frame | Self::Group | Self::Shape | Self::Component
        )
    }
}

pub(crate) struct NodeSection {
    pub(crate) id: NodeId,
    pub(crate) kind: NodeKind,
    pub(crate) type_name: SharedString,
    pub(crate) type_icon: IconName,
    pub(crate) name: String,
    /// The node's world box, or `None` for a node that has none at all — a
    /// group with neither a stored box nor bounded content. `x`/`y`/`width`/
    /// `height` below flatten that to zero because the panel fields need a
    /// number; a surface that can say "no value" should read this instead, so
    /// it does not present a boxless layer as one sitting at the origin.
    pub(crate) geometry: Option<NodeGeometry>,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) rotation_degrees: f64,
    pub(crate) corner_radius: CornerRadiusValue,
    /// Squircle smoothing as a whole percent. `Some` only for corner-capable
    /// nodes (Vector / Group data).
    pub(crate) corner_smoothing: Option<f64>,
    pub(crate) opacity_percent: f64,
    pub(crate) blend_mode: BlendMode,
    pub(crate) fills: Option<Vec<PaintSnapshot>>,
    pub(crate) strokes: Option<Vec<PaintSnapshot>>,
    pub(crate) stroke_align: Option<StrokeAlign>,
    pub(crate) visible: bool,
    pub(crate) locked: bool,
    pub(crate) typography: Option<TypographySnapshot>,
    /// `Some` for every `Group`-backed node (frame, plain group, component
    /// master with a group root): clip content, plus auto-layout when enabled.
    pub(crate) layout: Option<LayoutSnapshot>,
    pub(crate) layout_child: Option<LayoutChildSnapshot>,
    pub(crate) image_fit: Option<ImageFitMode>,
    pub(crate) instance: Option<InstanceSection>,
    pub(crate) master: Option<MasterSection>,
    /// Component-property bindings offered when this node is a descendant of a
    /// component master. Root selection uses `master` for schema authoring.
    pub(crate) component_binding: Option<ComponentBindingSection>,
    pub(crate) effects: Vec<EffectSnapshot>,
    pub(crate) blurs: Vec<BlurSnapshot>,
    pub(crate) reactions: Vec<SharedString>,
    pub(crate) bindings: Vec<BindingSnapshot>,
}

pub(crate) enum CornerRadiusValue {
    NotApplicable,
    Uniform(f64),
    PerCorner([f64; 4]),
}

pub(crate) struct LayoutSnapshot {
    pub(crate) clip: bool,
    pub(crate) auto_layout: Option<AutoLayoutSnapshot>,
}

pub(crate) struct AutoLayoutSnapshot {
    pub(crate) mode: LayoutMode,
    pub(crate) gap_h: f64,
    pub(crate) gap_v: f64,
    /// `None` when left and right padding differ (shown as mixed).
    pub(crate) pad_h: Option<f64>,
    /// `None` when top and bottom padding differ (shown as mixed).
    pub(crate) pad_v: Option<f64>,
    pub(crate) primary_align: PrimaryAlign,
    pub(crate) counter_align: CounterAlign,
    pub(crate) primary_sizing: AxisSizing,
    pub(crate) counter_sizing: AxisSizing,
    pub(crate) min_width: Option<f64>,
    pub(crate) max_width: Option<f64>,
    pub(crate) min_height: Option<f64>,
    pub(crate) max_height: Option<f64>,
    pub(crate) wrap: bool,
    pub(crate) reverse_z: bool,
}

pub(crate) struct LayoutChildSnapshot {
    pub(crate) fills_container: bool,
    pub(crate) absolute: bool,
}

/// The instance-side component info: which master it renders, its variant axes,
/// and its exposed props.
pub(crate) struct InstanceSection {
    pub(crate) component_name: SharedString,
    /// The resolved master's root node, for "go to main component". `None` when
    /// the master is dangling.
    pub(crate) main_root: Option<NodeId>,
    pub(crate) variants: Vec<VariantAxisSnapshot>,
    pub(crate) props: Vec<ComponentPropSnapshot>,
    /// The instance's painted text clones — one editable Content row each,
    /// committing a text override (Figma's per-instance text editing from the
    /// panel).
    pub(crate) texts: Vec<InstanceTextSnapshot>,
}

pub(crate) struct InstanceTextSnapshot {
    pub(crate) edit_error: Option<SharedString>,
    pub(crate) path: fanta_doc::OverridePath,
    /// The master text layer's name, the row label.
    pub(crate) label: SharedString,
    /// Resolved content (overrides applied) shown in the field.
    pub(crate) content: SharedString,
}

/// The master-side component info, shown when the selected node is the root of
/// a [`ComponentDef`].
pub(crate) struct MasterSection {
    pub(crate) id: ComponentId,
    pub(crate) name: SharedString,
    /// `Some` when the master belongs to a component set: the set's name, axes,
    /// and this member's value on each axis.
    pub(crate) variant_set: Option<VariantSetSnapshot>,
    pub(crate) props: Vec<PropSchemaSnapshot>,
    pub(crate) can_create_variant: bool,
}

pub(crate) struct VariantSetSnapshot {
    pub(crate) set_name: SharedString,
    /// One entry per axis: the axis name, its allowed values, and this member's
    /// selection.
    pub(crate) axes: Vec<VariantSetAxisSnapshot>,
    pub(crate) is_default_variant: bool,
}

pub(crate) struct VariantSetAxisSnapshot {
    pub(crate) name: SharedString,
    pub(crate) values: SharedString,
    pub(crate) selected: SharedString,
}

pub(crate) struct PropSchemaSnapshot {
    pub(crate) name: SharedString,
    pub(crate) kind: SharedString,
    pub(crate) default: SharedString,
    pub(crate) bindings: usize,
}

pub(crate) struct ComponentBindingSection {
    pub(crate) component: ComponentId,
    pub(crate) fields: Vec<ComponentBindingFieldSnapshot>,
}

pub(crate) struct ComponentBindingFieldSnapshot {
    pub(crate) prop: BoundProp,
    pub(crate) label: SharedString,
    pub(crate) current: Option<ComponentBindingPropertySnapshot>,
    pub(crate) choices: Vec<ComponentBindingPropertySnapshot>,
}

#[derive(Clone)]
pub(crate) struct ComponentBindingPropertySnapshot {
    pub(crate) id: ComponentPropId,
    pub(crate) name: SharedString,
}

pub(crate) struct VariantAxisSnapshot {
    pub(crate) axis: SharedString,
    pub(crate) value: SharedString,
    pub(crate) options: Vec<SharedString>,
}

pub(crate) struct ComponentPropSnapshot {
    pub(crate) id: ComponentPropId,
    pub(crate) name: SharedString,
    pub(crate) value: PropValueSnapshot,
}

pub(crate) enum PropValueSnapshot {
    Bool(bool),
    Text(String),
    Number(f64),
    Color(FantaColor),
    /// Read-only display for prop kinds without an editor (instance swap, alias
    /// defaults, text styles).
    Display(SharedString),
}

pub(crate) struct EffectSnapshot {
    pub(crate) kind: ShadowKind,
    pub(crate) color: FantaColor,
    pub(crate) offset: [f64; 2],
    pub(crate) blur: f64,
    pub(crate) spread: f64,
}

pub(crate) struct BlurSnapshot {
    pub(crate) kind: BlurKind,
    pub(crate) radius: f64,
}

/// One distinct solid color across a multi-node selection, with how many paints
/// use it.
pub(crate) struct SelectionColorSnapshot {
    pub(crate) color: FantaColor,
    pub(crate) uses: usize,
}

pub(crate) struct BindingSnapshot {
    pub(crate) property: SharedString,
    pub(crate) variable: SharedString,
}

pub(crate) struct PaintSnapshot {
    pub(crate) color: Option<FantaColor>,
    pub(crate) label: SharedString,
    pub(crate) stroke_width: Option<f64>,
    /// The gradient this paint carries, cloned so the swatch can preview it and
    /// the gradient editor can open on it. `None` for solid / image paints.
    pub(crate) gradient: Option<Gradient>,
    /// The paint's kind, driving the Solid/Linear/Radial/Angular/Diamond type
    /// selector. `None` for image paints (no type control offered).
    pub(crate) kind: Option<PaintKind>,
    /// The paint's own opacity as a whole percent — a solid's alpha, an image
    /// fill's `opacity`. `None` for gradients, whose alpha lives per stop.
    pub(crate) opacity_percent: Option<f64>,
    /// The per-paint blend mode (Figma's paint-level `blendMode`).
    pub(crate) blend: Option<BlendMode>,
    /// Whether the paint currently contributes any coverage. Drives the eye.
    pub(crate) visible: bool,
}

/// Which paint of which node a hidden-alpha memory belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PaintKey {
    pub(crate) id: NodeId,
    pub(crate) index: usize,
    pub(crate) is_stroke: bool,
}

/// The alpha a paint carried before the eye hid it. The data model has no
/// per-paint visible flag, so hiding zeroes the paint's alpha — remembering the
/// prior value here is what keeps a hide → show round-trip non-destructive
/// (the pre-fix code forced alpha back to 255 and only handled solids).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HiddenPaintAlpha {
    Solid(u8),
    /// One alpha per gradient stop, in stop order.
    Gradient(Vec<u8>),
    Image(f32),
    Pattern(f32),
    Video(f32),
    Shader(f32),
}

/// The paint-type choices the fill/stroke type selector cycles through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaintKind {
    Solid,
    Gradient(GradientKind),
}

pub(crate) struct TypographySnapshot {
    pub(crate) font_family: String,
    pub(crate) size_px: f64,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strikethrough: bool,
    pub(crate) line_height: f64,
    pub(crate) letter_spacing: f64,
    pub(crate) align: TextAlign,
    pub(crate) vertical_align: TextVAlign,
    pub(crate) auto_resize: TextAutoResize,
    /// The glyph color, which stands in for a Text node's fill stack.
    pub(crate) color: FantaColor,
    /// A live sub-selection spans runs whose colors disagree — the Fill row
    /// shows a mixed marker instead of a lying single swatch.
    pub(crate) color_mixed: bool,
}

pub(crate) struct MultiSection {
    pub(crate) count: usize,
    /// The first selected node, used only as a placeholder identity for the
    /// read-only multi-select field cells.
    pub(crate) first_id: NodeId,
    pub(crate) x: Option<f64>,
    pub(crate) y: Option<f64>,
    pub(crate) width: Option<f64>,
    pub(crate) height: Option<f64>,
    pub(crate) rotation_degrees: Option<f64>,
    /// Distinct solid colors used anywhere in the selection, first-seen order.
    pub(crate) colors: Vec<SelectionColorSnapshot>,
    /// How many of the selected nodes are component masters, gating "Combine as
    /// variants".
    pub(crate) master_count: usize,
}

// =============================================================================
// Scrub / preview session state
// =============================================================================

/// The pre-gesture state of the node a scrub (or color-picker session)
/// mutates. Restored right before commit so the committed operation records
/// `old` = gesture-start — one undo step per gesture, exactly like the canvas
/// tools' transient-then-commit staging.
#[derive(Clone)]
pub(crate) struct NodeSnapshot {
    pub(crate) id: NodeId,
    pub(crate) transform: Transform2D,
    pub(crate) opacity: UnitInterval,
    pub(crate) data: Box<NodeData>,
    pub(crate) effects: SmallVec<[Shadow; 0]>,
    pub(crate) blurs: SmallVec<[Blur; 0]>,
    /// A frame resize also moves the frame's constrained children.
    pub(crate) children: Vec<(NodeId, Transform2D)>,
}

// =============================================================================
// Snapshot construction
// =============================================================================

pub(crate) fn page_section(
    document: &FigDocument,
    selected_page_index: Option<usize>,
) -> PageSection {
    let page = document.page(selected_page_index);
    let root = page.and_then(|page| page.root);
    let doc = &document.doc;
    let root_node = root.and_then(|root| doc.scene.get(root));
    let name = root_node
        .map(|node| node.name.clone())
        .filter(|name| !name.is_empty())
        .or_else(|| page.map(|page| page.name.to_string()))
        .unwrap_or_else(|| "Document".to_string());
    let background = root_node.and_then(|node| match &node.data {
        NodeData::Group(group) => Some(match &group.background {
            None => PageBackgroundValue::None,
            Some(Fill::Solid { color, .. }) => PageBackgroundValue::Solid(*color),
            Some(Fill::Gradient { .. }) => PageBackgroundValue::Other("Gradient".into()),
            Some(Fill::Image { .. }) => PageBackgroundValue::Other("Image".into()),
            Some(Fill::Pattern { .. }) => PageBackgroundValue::Other("Pattern".into()),
            Some(Fill::Video { .. }) => PageBackgroundValue::Other("Video".into()),
            Some(Fill::Shader { .. }) => PageBackgroundValue::Other("Shader".into()),
        }),
        _ => None,
    });
    let comments = root
        .map(|root| {
            crate::comments::read_comments(doc, root)
                .into_iter()
                .enumerate()
                .map(|(index, comment)| CommentSnapshot {
                    id: comment.id,
                    number: index + 1,
                    text: comment.text.into(),
                    author: if comment.author.trim().is_empty() {
                        "Unknown".into()
                    } else {
                        comment.author.into()
                    },
                    replies: comment.replies.len(),
                    attachments: comment.attachments.len()
                        + comment
                            .replies
                            .iter()
                            .map(|reply| reply.attachments.len())
                            .sum::<usize>(),
                    mentions: comment.mentions.len()
                        + comment
                            .replies
                            .iter()
                            .map(|reply| reply.mentions.len())
                            .sum::<usize>(),
                    skill: comment
                        .skill
                        .or_else(|| comment.replies.iter().rev().find_map(|reply| reply.skill))
                        .map(|skill| skill.label().into()),
                    resolved: comment.resolved,
                    motion_label: comment
                        .motion_anchor
                        .map(|anchor| crate::comments::motion_comment_label(doc, anchor).into()),
                })
                .collect()
        })
        .unwrap_or_default();
    PageSection {
        id: root,
        name,
        background,
        comments,
    }
}

/// Every component master's root node → its component id. One pass over the
/// library per snapshot build; the alternative (asking "is this node a master"
/// per row) would be an O(library) scan per row.
pub(crate) fn master_roots(components: &ComponentLibrary) -> HashMap<NodeId, ComponentId> {
    components
        .defs
        .values()
        .map(|def| (def.root, def.id))
        .collect()
}

/// Classify the node for the section matrix. A component master overrides the
/// underlying data variant (old Fanta's `is_component_master`); everything else
/// reads off `NodeData`, with `Group` splitting on whether it paints a surface.
pub(crate) fn classify_node_kind(node: &CanvasNode, is_master: bool) -> NodeKind {
    if is_master {
        return NodeKind::Component;
    }
    match &node.data {
        NodeData::Group(group) if group.is_frame_surface() => NodeKind::Frame,
        NodeData::Group(_) => NodeKind::Group,
        NodeData::Vector(_) => NodeKind::Shape,
        NodeData::Text(_) => NodeKind::Text,
        NodeData::Bitmap(_) => NodeKind::Image,
        NodeData::Instance(_) => NodeKind::Instance,
        _ => NodeKind::Other,
    }
}

/// The world-space box the inspector reports for one node: the position and
/// size of the same rectangle the canvas draws around the selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NodeGeometry {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// Whether a box has real extent on both axes. A stored box that collapsed to
/// zero — an auto-layout Hug that measured no content, a solver that ran before
/// its container had one — describes nothing on screen, so the inspector treats
/// it as no box rather than as a 0×0 node.
fn has_extent(bounds: &Bounds) -> bool {
    bounds.width() > 0.0 && bounds.height() > 0.0
}

/// The node's box in its OWN space: the box `canvas::authored_selection_bounds`
/// draws the selection rectangle around, so the inspector's numbers and that
/// rectangle describe the same thing.
///
/// A group is the interesting case, because it stores a box only when it clips
/// (`clip_size`) or was authored with one (`local_size`) and otherwise takes its
/// extent from its children. Two departures from `Scene::local_bounds`, both
/// about a stored box that collapsed to zero — which a plain group never clips
/// to, so its children go on rendering at full size while the box claims 0×0:
///
/// * the collapsed box is ignored in favor of the content, instead of being
///   reported as a sizeless node sitting at the group's origin;
/// * the content union is walked here rather than read back from
///   `Scene::local_bounds`, which unions the collapsed box *in* (dragging the
///   reported corner back to the group's own 0,0) and short-circuits a clipping
///   group straight to its clip rect.
pub(crate) fn selection_local_bounds(doc: &Doc, id: NodeId) -> Option<Bounds> {
    let node = doc.scene.get(id)?;
    if let NodeData::TextPath(text_path) = &node.data {
        return fanta_render::text_path_visual_bounds(text_path)
            .or_else(|| doc.scene.local_bounds(id));
    }
    let NodeData::Group(group) = &node.data else {
        return doc.scene.local_bounds(id);
    };
    let stored = group
        .clip_size
        .or(group.local_size)
        .map(|[width, height]| Bounds::from_xywh(0.0, 0.0, width, height));
    match stored {
        Some(bounds) if has_extent(&bounds) => Some(bounds),
        // Sizeless: the scene's memoized subtree union already IS the content
        // box, and answers in O(1) once warm.
        None => doc.scene.local_bounds(id),
        // Collapsed: measure the content, keeping the collapsed box only when
        // there is no content to measure.
        collapsed => group_content_bounds(doc, id).or(collapsed),
    }
}

/// Union of `id`'s children in `id`'s own space. Each child's bounds come from
/// the scene's memo, so this is O(children) and not a subtree walk.
fn group_content_bounds(doc: &Doc, id: NodeId) -> Option<Bounds> {
    let mut content: Option<Bounds> = None;
    for &child in doc.scene.children_of(Some(id)) {
        let Some(child_node) = doc.scene.get(child) else {
            continue;
        };
        let Some(child_bounds) = doc.scene.local_bounds(child) else {
            continue;
        };
        let Some(in_group_space) = child_bounds.try_transformed(&child_node.transform) else {
            continue;
        };
        content = Some(match content {
            Some(content) => content.union(&in_group_space),
            None => in_group_space,
        });
    }
    content
}

/// Position and size for the inspector's X/Y/W/H, or `None` for a node with no
/// box at all — a group with neither a stored box nor bounded content, such as
/// an empty page root. The size is the box's ORIENTED edge lengths, so rotating
/// a node does not change the W/H readout; the position is the corner of its
/// axis-aligned world box, which is where the canvas's selection rectangle
/// starts.
pub(crate) fn selection_world_geometry(doc: &Doc, id: NodeId) -> Option<NodeGeometry> {
    let local = selection_local_bounds(doc, id)?;
    let transform = doc.scene.world_transform(id)?;
    let world = local.try_transformed(&transform)?;
    let top_left = transform.transform_point(DVec2::new(local.min_x, local.min_y));
    let top_right = transform.transform_point(DVec2::new(local.max_x, local.min_y));
    let bottom_left = transform.transform_point(DVec2::new(local.min_x, local.max_y));
    Some(NodeGeometry {
        x: world.min_x,
        y: world.min_y,
        width: (top_right - top_left).length(),
        height: (bottom_left - top_left).length(),
    })
}

pub(crate) fn node_section(
    doc: &Doc,
    id: NodeId,
    masters: &HashMap<NodeId, ComponentId>,
) -> Option<NodeSection> {
    let node = doc.scene.get(id)?;
    let master_id = masters.get(&id).copied();
    let kind = classify_node_kind(node, master_id.is_some());
    let geometry = selection_world_geometry(doc, id);
    let (x, y) = geometry.map_or((0.0, 0.0), |geometry| (geometry.x, geometry.y));
    let (width, height) = geometry.map_or((0.0, 0.0), |geometry| (geometry.width, geometry.height));
    Some(NodeSection {
        geometry,
        id,
        kind,
        type_name: node_type_name(node, kind).into(),
        type_icon: node_type_icon(node, kind),
        name: node.name.clone(),
        x,
        y,
        width,
        height,
        rotation_degrees: doc
            .scene
            .world_transform(id)
            .map(|transform| transform_angle(&transform).to_degrees())
            .unwrap_or_default(),
        corner_radius: corner_radius_value(node),
        corner_smoothing: kind
            .is_corner_capable()
            .then(|| corner_smoothing_value(node))
            .flatten(),
        opacity_percent: f64::from(node.opacity.get()) * 100.0,
        blend_mode: node.blend_mode,
        fills: node_fills(node),
        strokes: node_strokes(node),
        stroke_align: node_stroke_align(node),
        visible: !node.flags.contains(NodeFlags::HIDDEN),
        locked: node.flags.contains(NodeFlags::LOCKED),
        typography: typography_snapshot(node),
        layout: layout_snapshot(node),
        layout_child: layout_child_snapshot(doc, node),
        image_fit: match &node.data {
            NodeData::Bitmap(bitmap) => Some(bitmap.fit),
            _ => None,
        },
        instance: instance_section(doc, node),
        master: master_id.and_then(|component| master_section(doc, component)),
        component_binding: component_binding_section(doc, id, masters),
        effects: node
            .effects
            .iter()
            .map(|shadow| EffectSnapshot {
                kind: shadow.kind,
                color: shadow.color,
                offset: shadow.offset,
                blur: shadow.blur,
                spread: shadow.spread,
            })
            .collect(),
        blurs: node
            .blurs
            .iter()
            .map(|blur| BlurSnapshot {
                kind: blur.kind,
                radius: blur.radius,
            })
            .collect(),
        reactions: node.reactions.iter().map(reaction_summary).collect(),
        bindings: binding_snapshots(doc, node),
    })
}

pub(crate) fn layout_snapshot(node: &CanvasNode) -> Option<LayoutSnapshot> {
    let NodeData::Group(group) = &node.data else {
        return None;
    };
    Some(LayoutSnapshot {
        clip: group.clip_size.is_some()
            && node
                .meta
                .get("clip_content")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
        auto_layout: auto_layout_snapshot(node),
    })
}

pub(crate) fn auto_layout_snapshot(node: &CanvasNode) -> Option<AutoLayoutSnapshot> {
    let NodeData::Group(group) = &node.data else {
        return None;
    };
    let layout = group.auto_layout?;
    // "Gap H" / "Gap V" are screen-axis labels: the primary-axis spacing is
    // horizontal in a horizontal stack and vertical in a vertical one, while
    // the counter spacing (between wrapped rows/columns) is the other axis.
    let (gap_h, gap_v) = match layout.mode {
        LayoutMode::Horizontal => (layout.spacing, layout.counter_spacing),
        LayoutMode::Vertical => (layout.counter_spacing, layout.spacing),
        LayoutMode::Grid => group
            .grid
            .as_ref()
            .map_or((0.0, 0.0), |grid| (grid.column_gap, grid.row_gap)),
    };
    let [top, right, bottom, left] = layout.padding;
    let [min_width, min_height] = layout.min_size;
    let [max_width, max_height] = layout.max_size;
    Some(AutoLayoutSnapshot {
        mode: layout.mode,
        gap_h,
        gap_v,
        pad_h: (left == right).then_some(right),
        pad_v: (top == bottom).then_some(top),
        primary_align: layout.primary_align,
        counter_align: layout.counter_align,
        primary_sizing: layout.primary_sizing,
        counter_sizing: layout.counter_sizing,
        min_width,
        max_width,
        min_height,
        max_height,
        wrap: layout.wrap,
        reverse_z: layout.reverse_z,
    })
}

/// The 3×3 grid cell matching the frame's alignment pair, or `None` when the
/// alignment isn't a pure cell (SpaceBetween / Stretch / Baseline). Columns
/// map to the visual horizontal axis, rows to the vertical one, resolved by
/// flow direction like the original.
pub(crate) fn align_grid_active_cell(layout: &AutoLayoutSnapshot) -> Option<(u8, u8)> {
    let primary_cell = match layout.primary_align {
        PrimaryAlign::Start => 0u8,
        PrimaryAlign::Center => 1,
        PrimaryAlign::End => 2,
        PrimaryAlign::SpaceBetween | PrimaryAlign::SpaceEvenly => return None,
    };
    let counter_cell = match layout.counter_align {
        CounterAlign::Start => 0u8,
        CounterAlign::Center => 1,
        CounterAlign::End => 2,
        CounterAlign::Stretch | CounterAlign::Baseline => return None,
    };
    Some(match layout.mode {
        LayoutMode::Horizontal | LayoutMode::Grid => (primary_cell, counter_cell),
        LayoutMode::Vertical => (counter_cell, primary_cell),
    })
}

pub(crate) fn layout_child_snapshot(doc: &Doc, node: &CanvasNode) -> Option<LayoutChildSnapshot> {
    let parent = doc.scene.get(node.parent?)?;
    let NodeData::Group(group) = &parent.data else {
        return None;
    };
    let parent_layout = group.auto_layout?;
    if !parent_layout.child_layout {
        return None;
    }
    let child = node.layout_child.unwrap_or_default();
    Some(LayoutChildSnapshot {
        fills_container: child.grow > 0.0,
        absolute: child.absolute,
    })
}

pub(crate) fn resolved_instance_def<'a>(
    doc: &'a Doc,
    id: NodeId,
    instance: &InstanceNode,
) -> Option<&'a ComponentDef> {
    let resolved = fanta_doc::resolved_component_with_context(
        &doc.scene,
        &doc.components,
        instance,
        &fanta_doc::InstanceExpansionContext::new(&doc.variables, &doc.active_modes, id),
    )?;
    doc.components.def(resolved.resolved_component)
}

pub(crate) fn instance_section(doc: &Doc, node: &CanvasNode) -> Option<InstanceSection> {
    let NodeData::Instance(instance) = &node.data else {
        return None;
    };
    let components = &doc.components;
    let def = resolved_instance_def(doc, node.id, instance)?;
    let mut variants = Vec::new();
    let mut component_name: SharedString = def.name.clone().into();
    if let Some(membership) = &def.variant_of
        && let Some(set) = components.sets.get(&membership.set)
    {
        component_name = set.name.clone().into();
        for axis in &set.axes {
            let value = membership
                .axis_values
                .get(&axis.name)
                .cloned()
                .or_else(|| axis.values.first().cloned())
                .unwrap_or_default();
            variants.push(VariantAxisSnapshot {
                axis: axis.name.clone().into(),
                value: value.into(),
                options: axis.values.iter().cloned().map(Into::into).collect(),
            });
        }
    }
    let props = def
        .props
        .iter()
        .filter(|prop| !matches!(prop.kind, ComponentPropKind::Variant { .. }))
        .map(|prop| {
            let value = instance.prop_values.get(&prop.id).unwrap_or(&prop.default);
            ComponentPropSnapshot {
                id: prop.id,
                name: prop.name.clone().into(),
                value: prop_value_snapshot(&prop.kind, value),
            }
        })
        .collect();
    let mut text_errors = crate::instance_text::content_edit_errors(doc, node.id);
    let texts = crate::instance_text::text_clones(doc, node.id)
        .into_iter()
        .map(|(path, label, content)| InstanceTextSnapshot {
            edit_error: text_errors.remove(&path).map(Into::into),
            path,
            label: label.into(),
            content: content.into(),
        })
        .collect();
    Some(InstanceSection {
        component_name,
        // The master root must still exist in the scene to be navigable.
        main_root: doc.scene.contains(def.root).then_some(def.root),
        variants,
        props,
        texts,
    })
}

/// Pick the editor a prop's current value gets. Number and Color are editable
/// (`SetInstanceProp(Float)` / `SetInstanceProp(Color)`); an instance-swap, a
/// text style or a variable alias has no inspector editor and reads out.
pub(crate) fn prop_value_snapshot(kind: &ComponentPropKind, value: &VarValue) -> PropValueSnapshot {
    match (kind, value) {
        (ComponentPropKind::Bool, VarValue::Boolean { value }) => PropValueSnapshot::Bool(*value),
        (ComponentPropKind::Text, VarValue::String { value }) => {
            PropValueSnapshot::Text(value.clone())
        }
        (ComponentPropKind::Number, VarValue::Float { value }) => PropValueSnapshot::Number(*value),
        (ComponentPropKind::Color, VarValue::Color { value }) => PropValueSnapshot::Color(*value),
        (_, VarValue::Float { value }) => PropValueSnapshot::Display(format_number(*value).into()),
        (_, VarValue::Color { value }) => PropValueSnapshot::Display(value.to_hex().into()),
        (_, VarValue::String { value }) => PropValueSnapshot::Display(value.clone().into()),
        (_, VarValue::Boolean { value }) => {
            PropValueSnapshot::Display(if *value { "On" } else { "Off" }.into())
        }
        (_, VarValue::TextStyle { .. }) => PropValueSnapshot::Display("Text style".into()),
        (_, VarValue::Enum { value }) => PropValueSnapshot::Display(value.clone().into()),
        (_, VarValue::Image { value }) => {
            PropValueSnapshot::Display(image_value_label(*value).into())
        }
        (_, VarValue::Alias { .. }) => PropValueSnapshot::Display("Variable".into()),
    }
}

/// The asset an image value names, or "No image".
pub(crate) fn image_value_label(asset: Option<fanta_doc::AssetId>) -> String {
    asset.map_or_else(|| "No image".to_string(), |asset| asset.to_string())
}

pub(crate) fn master_section(doc: &Doc, component: ComponentId) -> Option<MasterSection> {
    let def = doc.components.def(component)?;
    let variant_set = def.variant_of.as_ref().and_then(|membership| {
        let set = doc.components.sets.get(&membership.set)?;
        Some(VariantSetSnapshot {
            set_name: set.name.clone().into(),
            axes: set
                .axes
                .iter()
                .map(|axis| VariantSetAxisSnapshot {
                    name: axis.name.clone().into(),
                    values: axis.values.join(", ").into(),
                    selected: membership
                        .axis_values
                        .get(&axis.name)
                        .cloned()
                        .unwrap_or_else(|| MIXED_VALUE.to_string())
                        .into(),
                })
                .collect(),
            is_default_variant: set.default_variant == component,
        })
    });
    Some(MasterSection {
        id: component,
        name: def.name.clone().into(),
        variant_set,
        props: def
            .props
            .iter()
            .map(|prop| PropSchemaSnapshot {
                name: prop.name.clone().into(),
                kind: prop_kind_label(&prop.kind).into(),
                default: prop_default_label(&prop.default).into(),
                bindings: prop.bindings.len(),
            })
            .collect(),
        can_create_variant: can_create_variant_property(doc, component),
    })
}

fn component_binding_section(
    doc: &Doc,
    node_id: NodeId,
    masters: &HashMap<NodeId, ComponentId>,
) -> Option<ComponentBindingSection> {
    let component = doc
        .scene
        .ancestors_of(node_id)
        .find_map(|ancestor| masters.get(&ancestor.id).copied())?;
    let definition = doc.components.def(component)?;
    let node = doc.scene.get(node_id)?;
    let path = fanta_doc::def_local_path(&doc.scene, definition.root, node_id);
    let fields: Vec<ComponentBindingFieldSnapshot> = component_binding_candidates(node)
        .into_iter()
        .filter_map(|candidate| {
            let choices: Vec<ComponentBindingPropertySnapshot> = definition
                .props
                .iter()
                .filter(|property| {
                    component_property_accepts_binding(&property.kind, candidate.prop)
                })
                .map(|property| ComponentBindingPropertySnapshot {
                    id: property.id,
                    name: property.name.clone().into(),
                })
                .collect();
            if choices.is_empty() {
                return None;
            }
            let current = definition.props.iter().find_map(|property| {
                property
                    .bindings
                    .iter()
                    .any(|binding| binding.path == path && binding.prop == candidate.prop)
                    .then(|| ComponentBindingPropertySnapshot {
                        id: property.id,
                        name: property.name.clone().into(),
                    })
            });
            Some(ComponentBindingFieldSnapshot {
                prop: candidate.prop,
                label: candidate.label.into(),
                current,
                choices,
            })
        })
        .collect();
    (!fields.is_empty()).then_some(ComponentBindingSection { component, fields })
}

pub(crate) fn prop_kind_label(kind: &ComponentPropKind) -> String {
    match kind {
        ComponentPropKind::Bool => "Boolean".to_string(),
        ComponentPropKind::Text => "Text".to_string(),
        ComponentPropKind::Number => "Number".to_string(),
        ComponentPropKind::Color => "Color".to_string(),
        ComponentPropKind::InstanceSwap => "Instance swap".to_string(),
        ComponentPropKind::Variant { axis } => format!("Variant \u{b7} {axis}"),
    }
}

pub(crate) fn prop_default_label(value: &VarValue) -> String {
    match value {
        VarValue::Boolean { value } => if *value { "On" } else { "Off" }.to_string(),
        VarValue::Float { value } => format_number(*value),
        VarValue::String { value } => value.clone(),
        VarValue::Color { value } => value.to_hex(),
        VarValue::TextStyle { .. } => "Text style".to_string(),
        VarValue::Enum { value } => value.clone(),
        VarValue::Image { value } => image_value_label(*value),
        VarValue::Alias { .. } => "Variable".to_string(),
    }
}

pub(crate) fn reaction_summary(reaction: &Reaction) -> SharedString {
    let trigger = match &reaction.trigger {
        Trigger::Click => "On click".to_string(),
        Trigger::Drag => "On drag".to_string(),
        Trigger::Hover => "On hover".to_string(),
        Trigger::AfterDelay { delay_ms } => format!("After {delay_ms} ms"),
        Trigger::Key { keys } => format!("On key {}", keys.join(", ")),
        Trigger::WhilePressing => "While pressing".to_string(),
        Trigger::MouseEnter => "On mouse enter".to_string(),
        Trigger::MouseLeave => "On mouse leave".to_string(),
        Trigger::WhileHovering => "While hovering".to_string(),
    };
    let action = match &reaction.action {
        Action::Navigate { .. } => "navigate",
        Action::Back => "go back",
        Action::Close => "close",
        Action::OpenOverlay { .. } => "open overlay",
        Action::ScrollTo { .. } => "scroll to",
        Action::SetVariable { .. } => "set variable",
        Action::AdjustVariable { .. } => "adjust variable",
        Action::ToggleVariable { .. } => "toggle variable",
        Action::CycleVariable { .. } => "cycle variable",
        Action::Conditional { .. } => "conditional",
        Action::UpdateVariant { .. } => "change variant",
        Action::OpenLink { .. } => "open link",
    };
    format!("{trigger} → {action}").into()
}

pub(crate) fn binding_snapshots(doc: &Doc, node: &CanvasNode) -> Vec<BindingSnapshot> {
    node.bindings
        .iter()
        .map(|(prop, variable_id)| BindingSnapshot {
            property: bound_prop_label(prop).into(),
            variable: doc
                .variables
                .variable(*variable_id)
                .map(|variable| variable.name.clone())
                .unwrap_or_else(|| "Missing variable".to_string())
                .into(),
        })
        .collect()
}

pub(crate) fn bound_prop_label(prop: &BoundProp) -> String {
    match prop {
        BoundProp::FillColor { index } => format!("Fill {} color", index + 1),
        BoundProp::StrokeColor { index } => format!("Stroke {} color", index + 1),
        BoundProp::StrokeWidth { index } => format!("Stroke {} width", index + 1),
        BoundProp::CornerRadius => "Corner radius".to_string(),
        BoundProp::Opacity => "Opacity".to_string(),
        BoundProp::Visible => "Visibility".to_string(),
        BoundProp::TextContent => "Text".to_string(),
        BoundProp::TextStyle => "Text style".to_string(),
        BoundProp::ClipWidth => "Width".to_string(),
        BoundProp::ClipHeight => "Height".to_string(),
        BoundProp::ImageFill { index } => format!("Fill {} image", index + 1),
        BoundProp::Component => "Component".to_string(),
    }
}

/// Incremental "is this value shared across the selection" state: the
/// per-property equivalent of collecting every value and comparing against the
/// first. `merge(None)` (a node without the property) marks the property
/// mixed, matching the old `values.len() == ids.len()` gate, and once a
/// property is mixed the caller can stop paying for its per-node read.
#[derive(Clone, Copy)]
enum SharedValue {
    Unset,
    Value(f64),
    Mixed,
}

impl SharedValue {
    fn merge(&mut self, value: Option<f64>) {
        match (*self, value) {
            (Self::Mixed, _) | (_, None) => *self = Self::Mixed,
            (Self::Unset, Some(value)) => *self = Self::Value(value),
            (Self::Value(first), Some(value)) => {
                if (value - first).abs() >= 0.01 {
                    *self = Self::Mixed;
                }
            }
        }
    }

    fn is_mixed(self) -> bool {
        matches!(self, Self::Mixed)
    }

    fn get(self) -> Option<f64> {
        match self {
            Self::Value(value) => Some(value),
            Self::Unset | Self::Mixed => None,
        }
    }
}

pub(crate) fn multi_section(
    doc: &Doc,
    ids: &[NodeId],
    masters: &HashMap<NodeId, ComponentId>,
) -> MultiSection {
    // Only masters NOT already in a variant set can be combined; the op
    // (`combine_as_variants_operations`) filters the same way, so gating the
    // "Combine N as variants" button on the raw master count would offer it
    // for a selection that then does nothing.
    let master_count = ids
        .iter()
        .filter_map(|id| masters.get(id))
        .filter(|component| {
            doc.components
                .def(**component)
                .is_some_and(|def| def.variant_of.is_none())
        })
        .count();
    let first_id = ids.first().copied().unwrap_or_else(NodeId::new);
    // Huge selections degrade to a count summary (see the limit's docs).
    if ids.len() > MULTI_SELECTION_DETAIL_LIMIT {
        return MultiSection {
            count: ids.len(),
            first_id,
            x: None,
            y: None,
            width: None,
            height: None,
            rotation_degrees: None,
            colors: Vec::new(),
            master_count,
        };
    }
    let mut x = SharedValue::Unset;
    let mut y = SharedValue::Unset;
    let mut width = SharedValue::Unset;
    let mut height = SharedValue::Unset;
    let mut rotation = SharedValue::Unset;
    let mut colors = Vec::new();
    for &id in ids {
        // Each geometry read is skipped once every property it feeds is
        // already mixed — with many nodes the usual case after a handful.
        if !(x.is_mixed() && y.is_mixed() && width.is_mixed() && height.is_mixed()) {
            let geometry = selection_world_geometry(doc, id);
            x.merge(geometry.map(|geometry| geometry.x));
            y.merge(geometry.map(|geometry| geometry.y));
            width.merge(geometry.map(|geometry| geometry.width));
            height.merge(geometry.map(|geometry| geometry.height));
        }
        if !rotation.is_mixed() {
            rotation.merge(
                doc.scene
                    .world_transform(id)
                    .map(|transform| transform_angle(&transform).to_degrees()),
            );
        }
        if let Some(node) = doc.scene.get(id) {
            node_solid_colors(node, &mut colors);
        }
    }
    MultiSection {
        count: ids.len(),
        first_id,
        x: x.get(),
        y: y.get(),
        width: width.get(),
        height: height.get(),
        rotation_degrees: rotation.get(),
        colors: group_selection_colors(colors),
        master_count,
    }
}

/// Every solid color the node paints with, in the order the inspector's paint
/// sections list them: fills (a frame's background first), then strokes, then a
/// text node's glyph color.
pub(crate) fn node_solid_colors(node: &CanvasNode, out: &mut Vec<FantaColor>) {
    let mut push_fill = |fill: &Fill| {
        if let Fill::Solid { color, .. } = fill {
            out.push(*color);
        }
    };
    match &node.data {
        NodeData::Vector(vector) => {
            vector.fills.iter().for_each(&mut push_fill);
            vector
                .strokes
                .iter()
                .for_each(|stroke| push_fill(&stroke.paint));
        }
        NodeData::Boolean(boolean) => {
            boolean.fills.iter().for_each(&mut push_fill);
            boolean
                .strokes
                .iter()
                .for_each(|stroke| push_fill(&stroke.paint));
        }
        NodeData::Group(group) => {
            group
                .background
                .iter()
                .chain(group.background_fills.iter())
                .for_each(&mut push_fill);
            group
                .strokes
                .iter()
                .for_each(|stroke| push_fill(&stroke.paint));
        }
        NodeData::Text(text) => out.push(text.style.color),
        _ => {}
    }
}

/// Collapse the selection's solid colors into distinct rows with usage counts,
/// preserving first-seen order so the list is stable across rebuilds. Indexed
/// by a hash map: the old per-color `Vec` scan was O(distinct × total), which
/// on a many-colored selection turned one snapshot into millions of compares.
pub(crate) fn group_selection_colors(colors: Vec<FantaColor>) -> Vec<SelectionColorSnapshot> {
    let mut grouped: Vec<SelectionColorSnapshot> = Vec::new();
    let mut index: HashMap<FantaColor, usize> = HashMap::new();
    for color in colors {
        match index.entry(color) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                grouped[*entry.get()].uses += 1;
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(grouped.len());
                grouped.push(SelectionColorSnapshot { color, uses: 1 });
            }
        }
    }
    grouped
}

pub(crate) fn node_type_name(node: &CanvasNode, kind: NodeKind) -> &'static str {
    match kind {
        // Only these two override the data variant's own name. Everything else
        // already reads correctly from it — including `Vector` → "Shape", the
        // label the original inspector uses for every vector subtype.
        NodeKind::Component => "Component",
        NodeKind::Frame => "Frame",
        _ => node.data.default_name(),
    }
}

pub(crate) fn node_type_icon(node: &CanvasNode, kind: NodeKind) -> IconName {
    match kind {
        NodeKind::Component | NodeKind::Instance => IconName::Box,
        NodeKind::Text => IconName::ToolText,
        NodeKind::Image => IconName::Image,
        NodeKind::Shape => IconName::ToolRect,
        NodeKind::Frame | NodeKind::Group => IconName::ToolFrame,
        NodeKind::Other => match &node.data {
            NodeData::Video(_) => IconName::Image,
            _ => IconName::Box,
        },
    }
}

pub(crate) fn corner_radius_value(node: &CanvasNode) -> CornerRadiusValue {
    let (radius, radii) = match &node.data {
        NodeData::Vector(vector) => (vector.corner_radius, vector.corner_radii),
        NodeData::Group(group) => (group.corner_radius, group.corner_radii),
        _ => return CornerRadiusValue::NotApplicable,
    };
    match radii {
        Some(radii) => CornerRadiusValue::PerCorner(radii),
        None => CornerRadiusValue::Uniform(radius.unwrap_or(0.0)),
    }
}

pub(crate) fn corner_smoothing_value(node: &CanvasNode) -> Option<f64> {
    let smoothing = match &node.data {
        NodeData::Vector(vector) => vector.corner_smoothing,
        NodeData::Group(group) => group.corner_smoothing,
        _ => return None,
    };
    Some(f64::from(smoothing) * 100.0)
}

pub(crate) fn paint_snapshot(fill: &Fill, stroke_width: Option<f64>) -> PaintSnapshot {
    let (color, label, gradient, kind, opacity_percent, blend) = match fill {
        Fill::Solid { color, blend } => (
            Some(*color),
            SharedString::from(color.to_hex().trim_start_matches('#').to_string()),
            None,
            Some(PaintKind::Solid),
            Some(alpha_to_percent(color.a)),
            Some(*blend),
        ),
        Fill::Gradient { gradient, blend } => (
            None,
            GradientKind::of(gradient).label().into(),
            Some(gradient.clone()),
            Some(PaintKind::Gradient(GradientKind::of(gradient))),
            // A gradient's transparency lives on its stops, not the paint.
            None,
            Some(*blend),
        ),
        Fill::Image { opacity, blend, .. } => (
            None,
            "Image".into(),
            None,
            None,
            Some(f64::from(*opacity) * 100.0),
            Some(*blend),
        ),
        Fill::Pattern { opacity, blend, .. } => (
            None,
            "Pattern".into(),
            None,
            None,
            Some(f64::from(*opacity) * 100.0),
            Some(*blend),
        ),
        Fill::Video { opacity, blend, .. } => (
            None,
            "Video".into(),
            None,
            None,
            Some(f64::from(*opacity) * 100.0),
            Some(*blend),
        ),
        Fill::Shader {
            shader,
            opacity,
            blend,
        } => (
            None,
            shader.name.clone().into(),
            None,
            None,
            Some(f64::from(*opacity) * 100.0),
            Some(*blend),
        ),
    };
    PaintSnapshot {
        color,
        label,
        stroke_width,
        gradient,
        kind,
        opacity_percent,
        blend,
        visible: paint_is_visible(fill),
    }
}

pub(crate) fn alpha_to_percent(alpha: u8) -> f64 {
    f64::from(alpha) / 255.0 * 100.0
}

/// Whether a paint contributes any coverage. This is what the per-paint eye
/// reflects, since the model carries no per-paint visible flag.
pub(crate) fn paint_is_visible(fill: &Fill) -> bool {
    match fill {
        Fill::Solid { color, .. } => color.a != 0,
        Fill::Gradient { gradient, .. } => crate::color_picker::gradient_stops(gradient)
            .iter()
            .any(|stop| stop.color.a != 0),
        Fill::Image { opacity, .. } => *opacity > 0.0,
        Fill::Pattern { opacity, .. } => *opacity > 0.0,
        Fill::Video { opacity, .. } | Fill::Shader { opacity, .. } => *opacity > 0.0,
    }
}

/// Snapshot a paint's alpha so the eye can restore it on show.
pub(crate) fn paint_alpha(fill: &Fill) -> HiddenPaintAlpha {
    match fill {
        Fill::Solid { color, .. } => HiddenPaintAlpha::Solid(color.a),
        Fill::Gradient { gradient, .. } => HiddenPaintAlpha::Gradient(
            crate::color_picker::gradient_stops(gradient)
                .iter()
                .map(|stop| stop.color.a)
                .collect(),
        ),
        Fill::Image { opacity, .. } => HiddenPaintAlpha::Image(*opacity),
        Fill::Pattern { opacity, .. } => HiddenPaintAlpha::Pattern(*opacity),
        Fill::Video { opacity, .. } => HiddenPaintAlpha::Video(*opacity),
        Fill::Shader { opacity, .. } => HiddenPaintAlpha::Shader(*opacity),
    }
}

pub(crate) fn paint_alpha_is_visible(alpha: &HiddenPaintAlpha) -> bool {
    match alpha {
        HiddenPaintAlpha::Solid(a) => *a != 0,
        HiddenPaintAlpha::Gradient(stops) => stops.iter().any(|a| *a != 0),
        HiddenPaintAlpha::Image(opacity) => *opacity > 0.0,
        HiddenPaintAlpha::Pattern(opacity) => *opacity > 0.0,
        HiddenPaintAlpha::Video(opacity) | HiddenPaintAlpha::Shader(opacity) => *opacity > 0.0,
    }
}

/// The fully-transparent counterpart of `alpha`, shaped for the same paint kind.
pub(crate) fn zeroed_paint_alpha(fill: &Fill) -> HiddenPaintAlpha {
    match paint_alpha(fill) {
        HiddenPaintAlpha::Solid(_) => HiddenPaintAlpha::Solid(0),
        HiddenPaintAlpha::Gradient(stops) => HiddenPaintAlpha::Gradient(vec![0; stops.len()]),
        HiddenPaintAlpha::Image(_) => HiddenPaintAlpha::Image(0.0),
        HiddenPaintAlpha::Pattern(_) => HiddenPaintAlpha::Pattern(0.0),
        HiddenPaintAlpha::Video(_) => HiddenPaintAlpha::Video(0.0),
        HiddenPaintAlpha::Shader(_) => HiddenPaintAlpha::Shader(0.0),
    }
}

/// The fully-opaque counterpart, used when a paint is shown with no remembered
/// alpha (a doc that loaded already-hidden, or a panel rebuilt since the hide).
pub(crate) fn opaque_paint_alpha(alpha: &HiddenPaintAlpha) -> HiddenPaintAlpha {
    match alpha {
        HiddenPaintAlpha::Solid(_) => HiddenPaintAlpha::Solid(255),
        HiddenPaintAlpha::Gradient(stops) => HiddenPaintAlpha::Gradient(vec![255; stops.len()]),
        HiddenPaintAlpha::Image(_) => HiddenPaintAlpha::Image(1.0),
        HiddenPaintAlpha::Pattern(_) => HiddenPaintAlpha::Pattern(1.0),
        HiddenPaintAlpha::Video(_) => HiddenPaintAlpha::Video(1.0),
        HiddenPaintAlpha::Shader(_) => HiddenPaintAlpha::Shader(1.0),
    }
}

/// Write a snapshotted alpha back onto a paint. A stop-count mismatch (the
/// gradient gained or lost stops while hidden) leaves the extra stops alone.
pub(crate) fn set_paint_alpha(fill: &mut Fill, alpha: &HiddenPaintAlpha) {
    match (fill, alpha) {
        (Fill::Solid { color, .. }, HiddenPaintAlpha::Solid(a)) => color.a = *a,
        (Fill::Gradient { gradient, .. }, HiddenPaintAlpha::Gradient(alphas)) => {
            for (stop, a) in crate::color_picker::gradient_stops_mut(gradient)
                .iter_mut()
                .zip(alphas)
            {
                stop.color.a = *a;
            }
        }
        (Fill::Image { opacity, .. }, HiddenPaintAlpha::Image(value)) => *opacity = *value,
        (Fill::Pattern { opacity, .. }, HiddenPaintAlpha::Pattern(value)) => *opacity = *value,
        (Fill::Video { opacity, .. }, HiddenPaintAlpha::Video(value)) => *opacity = *value,
        (Fill::Shader { opacity, .. }, HiddenPaintAlpha::Shader(value)) => *opacity = *value,
        _ => {}
    }
}

pub(crate) fn node_fills(node: &CanvasNode) -> Option<Vec<PaintSnapshot>> {
    match &node.data {
        NodeData::Vector(vector) => Some(
            vector
                .fills
                .iter()
                .map(|fill| paint_snapshot(fill, None))
                .collect(),
        ),
        NodeData::Boolean(boolean) => Some(
            boolean
                .fills
                .iter()
                .map(|fill| paint_snapshot(fill, None))
                .collect(),
        ),
        NodeData::Group(group) => Some(
            group
                .background
                .iter()
                .chain(group.background_fills.iter())
                .map(|fill| paint_snapshot(fill, None))
                .collect(),
        ),
        _ => None,
    }
}

pub(crate) fn node_strokes(node: &CanvasNode) -> Option<Vec<PaintSnapshot>> {
    let strokes = node.data.strokes()?;
    Some(
        strokes
            .iter()
            .map(|stroke| paint_snapshot(&stroke.paint, Some(stroke.width)))
            .collect(),
    )
}

pub(crate) fn node_stroke_align(node: &CanvasNode) -> Option<StrokeAlign> {
    let strokes = node.data.strokes()?;
    strokes.first().map(|stroke| stroke.align)
}

pub(crate) fn typography_snapshot(node: &CanvasNode) -> Option<TypographySnapshot> {
    let NodeData::Text(text) = &node.data else {
        return None;
    };
    Some(TypographySnapshot {
        font_family: text.style.font_family.clone(),
        size_px: text.style.size_px,
        weight: text.style.weight,
        italic: text.style.italic,
        underline: text.style.underline,
        strikethrough: text.style.strikethrough,
        line_height: text.style.line_height,
        letter_spacing: text.style.letter_spacing,
        align: text.align,
        vertical_align: text.vertical_align,
        auto_resize: text.auto_resize,
        color: text.style.color,
        color_mixed: false,
    })
}

/// Overlay the live text session's sub-selection typography onto the node's
/// snapshot, so the panel reflects (and edits) the selected characters rather
/// than the node's base style — Figma's behavior while editing text. Node-box
/// facts (align, resize) stay node-level.
pub(crate) fn overlay_selection_typography(
    typography: &mut TypographySnapshot,
    selection: &crate::text_edit::SelectionTypography,
) {
    typography.font_family = selection.style.font_family.clone();
    typography.size_px = selection.style.size_px;
    typography.weight = selection.style.weight;
    typography.italic = selection.style.italic;
    typography.underline = selection.style.underline;
    typography.strikethrough = selection.style.strikethrough;
    typography.line_height = selection.style.line_height;
    typography.letter_spacing = selection.style.letter_spacing;
    typography.color = selection.style.color;
    typography.color_mixed = selection.color_mixed;
}

#[cfg(test)]
pub(crate) mod tests {
    use fanta_doc::{GroupNode, PathData, Stroke, TextPathNode};

    use super::*;

    #[test]
    fn primary_align_dropdown_lists_every_alignment() {
        for align in [
            PrimaryAlign::Start,
            PrimaryAlign::Center,
            PrimaryAlign::End,
            PrimaryAlign::SpaceBetween,
            PrimaryAlign::SpaceEvenly,
        ] {
            // Exhaustive so a new variant fails to compile until it is listed above.
            match align {
                PrimaryAlign::Start
                | PrimaryAlign::Center
                | PrimaryAlign::End
                | PrimaryAlign::SpaceBetween
                | PrimaryAlign::SpaceEvenly => {}
            }
            assert!(
                PRIMARY_ALIGNS.iter().any(|(listed, _)| *listed == align),
                "{align:?} is missing from the dropdown"
            );
        }
    }

    #[test]
    fn tab_pairs_hop_between_2up_partners() {
        let id = NodeId::new();
        assert_eq!(
            paired_field(&InspectorField::X(id)),
            Some(InspectorField::Y(id))
        );
        assert_eq!(
            paired_field(&InspectorField::Y(id)),
            Some(InspectorField::X(id))
        );
        assert_eq!(
            paired_field(&InspectorField::Width(id)),
            Some(InspectorField::Height(id))
        );
        assert_eq!(
            paired_field(&InspectorField::CornerRadius(id)),
            Some(InspectorField::CornerSmoothing(id))
        );
        assert_eq!(
            paired_field(&InspectorField::LayoutPadV(id)),
            Some(InspectorField::LayoutPadH(id))
        );
        assert_eq!(paired_field(&InspectorField::Name(id)), None);
        assert_eq!(paired_field(&InspectorField::Opacity(id)), None);
        // Rotation lost its 2-up partner when corner radius moved to Appearance.
        assert_eq!(paired_field(&InspectorField::Rotation(id)), None);
    }

    #[test]
    fn selection_colors_are_addressed_by_color_not_node() {
        let id = NodeId::new();
        assert_eq!(field_node(&InspectorField::Opacity(id)), Some(id));
        assert_eq!(
            field_node(&InspectorField::SelectionColor {
                from: FantaColor::BLACK
            }),
            None
        );
    }

    #[test]
    fn tab_cycles_the_four_corner_radii() {
        let id = NodeId::new();
        let mut field = InspectorField::CornerRadiusCorner { id, corner: 0 };
        let mut visited = Vec::new();
        for _ in 0..4 {
            field = paired_field(&field).expect("corner fields always pair");
            if let InspectorField::CornerRadiusCorner { corner, .. } = field {
                visited.push(corner);
            }
        }
        assert_eq!(visited, vec![1, 2, 3, 0]);
    }

    #[test]
    fn scrub_values_clamp_to_field_ranges() {
        let id = NodeId::new();
        assert_eq!(
            clamp_field_value(&InspectorField::Opacity(id), 140.0),
            100.0
        );
        assert_eq!(clamp_field_value(&InspectorField::Opacity(id), -5.0), 0.0);
        assert_eq!(clamp_field_value(&InspectorField::Width(id), -10.0), 1.0);
        assert_eq!(
            clamp_field_value(&InspectorField::CornerRadius(id), -3.0),
            0.0
        );
        assert_eq!(clamp_field_value(&InspectorField::X(id), -250.0), -250.0);
        assert_eq!(
            clamp_field_value(&InspectorField::EffectSpread { id, index: 0 }, -4.0),
            -4.0
        );
    }

    #[test]
    fn scrub_values_clamp_the_new_percent_fields() {
        let id = NodeId::new();
        assert_eq!(
            clamp_field_value(&InspectorField::CornerSmoothing(id), 130.0),
            100.0
        );
        assert_eq!(
            clamp_field_value(&InspectorField::CornerSmoothing(id), -1.0),
            0.0
        );
        assert_eq!(
            clamp_field_value(
                &InspectorField::PaintOpacity {
                    id,
                    index: 0,
                    is_stroke: false
                },
                150.0
            ),
            100.0
        );
        assert_eq!(
            clamp_field_value(&InspectorField::BlurRadius { id, index: 0 }, -8.0),
            0.0
        );
    }

    pub(crate) fn vector_with_fill(fill: Fill) -> NodeData {
        let mut vector = fanta_doc::VectorNode::rect_solid(0.0, 0.0, 10.0, 10.0, FantaColor::BLACK);
        vector.fills = smallvec::smallvec![fill];
        NodeData::Vector(vector)
    }

    pub(crate) fn node_with_data(data: NodeData) -> CanvasNode {
        CanvasNode::new(data)
    }

    pub(crate) fn frame_group() -> GroupNode {
        GroupNode {
            background: Some(Fill::solid(FantaColor::WHITE)),
            ..GroupNode::default()
        }
    }

    pub(crate) fn text_node() -> fanta_doc::TextNode {
        fanta_doc::TextNode::new("Hello", 100.0, 20.0)
    }

    #[test]
    fn node_kinds_split_frames_from_groups_and_collapse_every_shape() {
        let plain_group = node_with_data(NodeData::Group(GroupNode::default()));
        assert_eq!(classify_node_kind(&plain_group, false), NodeKind::Group);

        let frame = node_with_data(NodeData::Group(frame_group()));
        assert_eq!(classify_node_kind(&frame, false), NodeKind::Frame);

        // Rect, ellipse, star, line, boolean-op results are all one `Vector` in
        // the model and one "Shape" in the inspector.
        let rect = node_with_data(vector_with_fill(Fill::solid(FantaColor::BLACK)));
        assert_eq!(classify_node_kind(&rect, false), NodeKind::Shape);

        let text = node_with_data(NodeData::Text(text_node()));
        assert_eq!(classify_node_kind(&text, false), NodeKind::Text);

        // A master overrides whatever data variant backs it.
        assert_eq!(classify_node_kind(&frame, true), NodeKind::Component);
        assert_eq!(classify_node_kind(&rect, true), NodeKind::Component);
    }

    #[test]
    fn only_corner_capable_kinds_get_radius_and_smoothing() {
        assert!(NodeKind::Frame.is_corner_capable());
        assert!(NodeKind::Group.is_corner_capable());
        assert!(NodeKind::Shape.is_corner_capable());
        assert!(NodeKind::Component.is_corner_capable());
        assert!(!NodeKind::Text.is_corner_capable());
        assert!(!NodeKind::Image.is_corner_capable());
        assert!(!NodeKind::Instance.is_corner_capable());
        assert!(!NodeKind::Other.is_corner_capable());
    }

    #[test]
    fn master_roots_indexes_every_def_by_its_root_node() {
        let mut library = ComponentLibrary::new();
        let root = NodeId::new();
        let component = ComponentId::new();
        library
            .defs
            .insert(component, ComponentDef::new(component, root, "Button"));
        let index = master_roots(&library);
        assert_eq!(index.get(&root), Some(&component));
        assert_eq!(index.get(&NodeId::new()), None);
    }

    #[test]
    fn corner_smoothing_value_reads_out_as_a_percent() {
        let mut vector = fanta_doc::VectorNode::rect_solid(0.0, 0.0, 10.0, 10.0, FantaColor::BLACK);
        vector.corner_smoothing = 0.45;
        let node = node_with_data(NodeData::Vector(vector));
        // The model stores an f32, so widening to a percent carries f32 dust.
        assert!((corner_smoothing_value(&node).unwrap() - 45.0).abs() < 1e-4);

        let text = node_with_data(NodeData::Text(text_node()));
        assert_eq!(corner_smoothing_value(&text), None);
    }

    fn doc_with_rects(count: usize, offset_each: bool) -> (Doc, Vec<NodeId>) {
        let mut doc = Doc::new();
        let mut ids = Vec::with_capacity(count);
        for index in 0..count {
            let mut node = CanvasNode::new(NodeData::Vector(fanta_doc::VectorNode::rect_solid(
                0.0,
                0.0,
                10.0,
                10.0,
                FantaColor::BLACK,
            )));
            if offset_each {
                node.transform = Transform2D::translation(index as f64 * 20.0, 0.0);
            }
            ids.push(node.id);
            doc.scene.insert(node).expect("insert rect");
        }
        (doc, ids)
    }

    #[test]
    fn text_path_snapshot_size_uses_shaped_glyph_bounds() {
        let mut path = PathData::new();
        path.move_to(0.0, 20.0).line_to(240.0, 20.0);
        let mut text_path = TextPathNode::new(path, "Tight");
        text_path.style.size_px = 28.0;
        let exact = fanta_render::text_path_visual_bounds(&text_path)
            .expect("text path should have shaped visual bounds");
        let conservative = NodeData::TextPath(text_path.clone())
            .local_bounds()
            .expect("text path should have conservative document bounds");
        assert_ne!(exact, conservative);

        let mut node = CanvasNode::new(NodeData::TextPath(text_path));
        node.transform =
            Transform2D::scale_xy(1.5, 0.75).then(&Transform2D::translation(30.0, -12.0));
        let id = node.id;
        let mut doc = Doc::new();
        doc.scene.insert(node).expect("insert text path");

        let masters = HashMap::new();
        let section = node_section(&doc, id, &masters).expect("text path snapshot");
        assert!((section.width - exact.width() * 1.5).abs() < 1.0e-9);
        assert!((section.height - exact.height() * 0.75).abs() < 1.0e-9);

        let multi = multi_section(&doc, &[id], &masters);
        assert_eq!(multi.width, Some(section.width));
        assert_eq!(multi.height, Some(section.height));
    }

    #[test]
    fn multi_section_reads_shared_and_mixed_values() {
        let masters = HashMap::new();
        // Identical rects at the same spot: everything reads as one value.
        let (doc, ids) = doc_with_rects(3, false);
        let section = multi_section(&doc, &ids, &masters);
        assert_eq!(section.count, 3);
        assert_eq!(section.x, Some(0.0));
        assert_eq!(section.y, Some(0.0));
        assert_eq!(section.width, Some(10.0));
        assert_eq!(section.height, Some(10.0));
        assert_eq!(section.rotation_degrees, Some(0.0));
        assert_eq!(section.colors.len(), 1);
        assert_eq!(section.colors[0].uses, 3);

        // Offset rects: X is mixed, size/rotation still shared.
        let (doc, ids) = doc_with_rects(3, true);
        let section = multi_section(&doc, &ids, &masters);
        assert_eq!(section.x, None);
        assert_eq!(section.y, Some(0.0));
        assert_eq!(section.width, Some(10.0));
        assert_eq!(section.rotation_degrees, Some(0.0));
    }

    #[test]
    fn huge_selections_degrade_to_a_count_summary() {
        let masters = HashMap::new();
        let (doc, ids) = doc_with_rects(MULTI_SELECTION_DETAIL_LIMIT + 1, false);
        let section = multi_section(&doc, &ids, &masters);
        assert_eq!(section.count, MULTI_SELECTION_DETAIL_LIMIT + 1);
        assert_eq!(section.first_id, ids[0]);
        // Geometry and colors are skipped wholesale — every field reads mixed
        // and the colors section is empty — but the variants gate still counts.
        assert_eq!(section.x, None);
        assert_eq!(section.y, None);
        assert_eq!(section.width, None);
        assert_eq!(section.height, None);
        assert_eq!(section.rotation_degrees, None);
        assert!(section.colors.is_empty());
        assert_eq!(section.master_count, 0);

        // One under the limit still reads full detail.
        let (doc, ids) = doc_with_rects(2, false);
        let section = multi_section(&doc, &ids, &masters);
        assert_eq!(section.x, Some(0.0));
        assert_eq!(section.colors.len(), 1);
    }

    #[test]
    fn shared_value_merge_matches_collect_then_compare() {
        let mut shared = SharedValue::Unset;
        assert_eq!(shared.get(), None);
        shared.merge(Some(5.0));
        assert_eq!(shared.get(), Some(5.0));
        // Within the 0.01 tolerance of the FIRST value: still shared.
        shared.merge(Some(5.005));
        assert_eq!(shared.get(), Some(5.0));
        shared.merge(Some(5.02));
        assert!(shared.is_mixed());
        // Mixed is terminal.
        shared.merge(Some(5.0));
        assert!(shared.is_mixed());

        // A node without the property (None) means mixed, matching the old
        // `values.len() == ids.len()` gate.
        let mut with_gap = SharedValue::Unset;
        with_gap.merge(None);
        with_gap.merge(Some(1.0));
        assert!(with_gap.is_mixed());
        assert_eq!(with_gap.get(), None);
    }

    #[test]
    fn selection_colors_group_by_value_and_count_uses() {
        let red = FantaColor::rgb(255, 0, 0);
        let blue = FantaColor::rgb(0, 0, 255);
        let grouped = group_selection_colors(vec![red, blue, red, red]);
        assert_eq!(grouped.len(), 2);
        // First-seen order, so the list is stable across rebuilds.
        assert_eq!(grouped[0].color, red);
        assert_eq!(grouped[0].uses, 3);
        assert_eq!(grouped[1].color, blue);
        assert_eq!(grouped[1].uses, 1);
        assert!(group_selection_colors(Vec::new()).is_empty());
    }

    #[test]
    fn selection_colors_read_fills_strokes_and_glyph_color() {
        let fill = FantaColor::rgb(1, 2, 3);
        let stroke = FantaColor::rgb(4, 5, 6);
        let mut vector = fanta_doc::VectorNode::rect_solid(0.0, 0.0, 10.0, 10.0, fill);
        vector.strokes = smallvec::smallvec![Stroke::solid(stroke, 1.0)];
        let mut colors = Vec::new();
        node_solid_colors(&node_with_data(NodeData::Vector(vector)), &mut colors);
        assert_eq!(colors, vec![fill, stroke]);

        let mut text = text_node();
        text.set_glyph_color(FantaColor::rgb(9, 9, 9));
        let mut colors = Vec::new();
        node_solid_colors(&node_with_data(NodeData::Text(text)), &mut colors);
        assert_eq!(colors, vec![FantaColor::rgb(9, 9, 9)]);

        // Gradient paints carry no single solid color, so they contribute none.
        let mut colors = Vec::new();
        node_solid_colors(
            &node_with_data(vector_with_fill(Fill::Gradient {
                gradient: Gradient::Linear {
                    start: [0.0, 0.0],
                    end: [1.0, 0.0],
                    stops: Vec::new(),
                },
                blend: BlendMode::Normal,
            })),
            &mut colors,
        );
        assert!(colors.is_empty());
    }

    /// A 200×80 rectangle parented to `parent`, offset by (`x`, `y`).
    fn child_rect(parent: NodeId, x: f64, y: f64) -> CanvasNode {
        let mut child = CanvasNode::new(NodeData::Vector(fanta_doc::VectorNode::rect_solid(
            0.0,
            0.0,
            200.0,
            80.0,
            FantaColor::BLACK,
        )));
        child.parent = Some(parent);
        child.transform = Transform2D::translation(x, y);
        child
    }

    /// A doc holding one group (`data`) with `children` rectangles under it.
    fn doc_with_group(data: NodeData, children: &[(f64, f64)]) -> (Doc, NodeId) {
        let mut doc = Doc::new();
        let group = CanvasNode::new(data);
        let group_id = group.id;
        doc.scene.insert(group).expect("insert group");
        for (x, y) in children {
            doc.scene
                .insert(child_rect(group_id, *x, *y))
                .expect("insert child");
        }
        (doc, group_id)
    }

    fn geometry(doc: &Doc, id: NodeId) -> (f64, f64, f64, f64) {
        let section = node_section(doc, id, &HashMap::new()).expect("node section");
        (section.x, section.y, section.width, section.height)
    }

    #[test]
    fn an_unclipped_group_reports_the_box_its_children_span() {
        let (doc, group_id) = doc_with_group(
            NodeData::Group(GroupNode::default()),
            &[(100.0, 50.0), (400.0, 50.0)],
        );
        assert_eq!(geometry(&doc, group_id), (100.0, 50.0, 500.0, 80.0));
        assert!(
            node_section(&doc, group_id, &HashMap::new())
                .expect("node section")
                .geometry
                .is_some()
        );
    }

    #[test]
    fn a_clipped_frame_reports_its_clip_box_even_when_content_overflows_it() {
        let (doc, frame_id) = doc_with_group(
            NodeData::Group(GroupNode {
                clip_size: Some([300.0, 120.0]),
                ..GroupNode::default()
            }),
            &[(-50.0, -40.0)],
        );
        assert_eq!(geometry(&doc, frame_id), (0.0, 0.0, 300.0, 120.0));
    }

    #[test]
    fn a_frame_that_does_not_clip_still_reports_its_own_box_not_the_overflow() {
        // "Clip content" off widens `Scene::local_bounds` to the union with the
        // overflowing child, but the frame's position and size — and the
        // rectangle the canvas draws around it — are still its own box.
        let (mut doc, frame_id) = doc_with_group(
            NodeData::Group(GroupNode {
                clip_size: Some([300.0, 120.0]),
                ..GroupNode::default()
            }),
            &[(-50.0, -40.0)],
        );
        doc.scene.get_mut(frame_id).expect("the frame").meta =
            serde_json::json!({ "clip_content": false });
        assert_eq!(
            doc.scene.local_bounds(frame_id).map(|bounds| bounds.min_x),
            Some(-50.0),
            "precondition: the scene's local bounds swallow the overflow"
        );
        assert_eq!(geometry(&doc, frame_id), (0.0, 0.0, 300.0, 120.0));
    }

    #[test]
    fn a_group_whose_stored_box_collapsed_reports_the_content_it_still_shows() {
        // An auto-layout Hug that measured no content leaves a 0×0 box behind.
        // A plain group never clips, so its children keep rendering at full
        // size; reporting the collapsed box gave the inspector X/Y/W/H all zero
        // for a group plainly sitting somewhere with a size.
        let (doc, group_id) = doc_with_group(
            NodeData::Group(GroupNode {
                local_size: Some([0.0, 0.0]),
                ..GroupNode::default()
            }),
            &[(100.0, 50.0)],
        );
        assert_eq!(geometry(&doc, group_id), (100.0, 50.0, 200.0, 80.0));
    }

    #[test]
    fn a_rotated_group_keeps_its_size_and_reports_its_boxs_world_corner() {
        let (mut doc, group_id) =
            doc_with_group(NodeData::Group(GroupNode::default()), &[(0.0, 0.0)]);
        doc.scene
            .set_transform(group_id, Transform2D::rotation(std::f64::consts::FRAC_PI_2))
            .expect("rotate the group");
        let (x, y, width, height) = geometry(&doc, group_id);
        // A quarter turn about the origin sends the 200×80 box to
        // x ∈ [-80, 0], y ∈ [0, 200]; the size is the box's edge lengths, which
        // rotation does not change.
        assert!((x - -80.0).abs() < 1e-9, "x was {x}");
        assert!(y.abs() < 1e-9, "y was {y}");
        assert!((width - 200.0).abs() < 1e-9, "width was {width}");
        assert!((height - 80.0).abs() < 1e-9, "height was {height}");
    }

    #[test]
    fn a_scaled_group_reports_the_size_its_scale_draws() {
        let (mut doc, group_id) =
            doc_with_group(NodeData::Group(GroupNode::default()), &[(10.0, 20.0)]);
        doc.scene
            .set_transform(group_id, Transform2D::scale(2.0))
            .expect("scale the group");
        assert_eq!(geometry(&doc, group_id), (20.0, 40.0, 400.0, 160.0));
    }

    #[test]
    fn a_page_root_reports_the_box_its_content_spans() {
        // Page roots are deliberately unsized (the importer strips `local_size`
        // and `clip_size`), so their box is whatever their content spans.
        let (mut doc, page_id) = doc_with_group(
            NodeData::Group(GroupNode::default()),
            &[(120.0, 60.0), (520.0, 60.0)],
        );
        doc.add_page(page_id);
        assert_eq!(geometry(&doc, page_id), (120.0, 60.0, 600.0, 80.0));
    }

    #[test]
    fn a_page_root_with_no_content_has_no_box_at_all() {
        let (mut doc, page_id) = doc_with_group(NodeData::Group(GroupNode::default()), &[]);
        doc.add_page(page_id);
        let section = node_section(&doc, page_id, &HashMap::new()).expect("node section");
        assert_eq!(
            section.geometry, None,
            "an unsized empty page root has no box"
        );
        // The flattened fields still have to hold a number; surfaces that can
        // say "no value" read `geometry` instead of these.
        assert_eq!(
            (section.x, section.y, section.width, section.height),
            (0.0, 0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn multi_selection_geometry_reads_the_same_boxes_as_a_single_selection() {
        let (doc, group_id) = doc_with_group(
            NodeData::Group(GroupNode {
                local_size: Some([0.0, 0.0]),
                ..GroupNode::default()
            }),
            &[(100.0, 50.0)],
        );
        let child = doc.scene.children_of(Some(group_id))[0];
        let section = multi_section(&doc, &[group_id, child], &HashMap::new());
        // The collapsed group and its child span the same box, so every field
        // reads as one shared value rather than mixed.
        assert_eq!(section.x, Some(100.0));
        assert_eq!(section.y, Some(50.0));
        assert_eq!(section.width, Some(200.0));
        assert_eq!(section.height, Some(80.0));
    }
}
