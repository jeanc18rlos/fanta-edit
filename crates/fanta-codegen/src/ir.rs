//! The code IR both emitters read, built once from the settled document:
//! components with their variant trees, screens, the images they use, and
//! the findings met on the way.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr as _;

use fanta_doc::{
    Action as DesignAction, AssetId, AxisSizing, BlendMode, BlurKind, BoundProp, Bounds,
    CanvasNode, Color, ComponentId, ComponentPropId, ComponentPropKind, ConstraintH, ConstraintV,
    CounterAlign, Doc, Fill, FillRule, Gradient, GradientStop, GridAlign, GridCell, GridTrack,
    GroupNode, ImageFitMode, InstanceNode, LayoutMode, ModeId, NodeData, NodeFlags, NodeId,
    OverrideValue, PathData, PrimaryAlign, ResolvedVarValue, ShadowKind, Stroke, StrokeAlign,
    StrokeCap, StrokeJoin, TextAlign, TextAutoResize, TextNode, TextStyle, Trigger, VAlign,
    VarValue, VariableCollectionId, VariableId, VectorNode, apply_text_tokens,
    boolean_geometry_signature, displayed_text_node, expand_instance, grid_cells,
    parse_variant_name, resolve_bound_value, resolved_component,
};
use fanta_format::{WebRenderSource, css_blend_mode, css_color, number, slugify};

use crate::tailwind;
use crate::theme::{Theme, TokenGroup, line_height, unique};
use crate::{
    APPROXIMATED, ASSET_MISSING, CONTRAST, Finding, INSTANCE_INLINED, INTERACTION_UNSUPPORTED,
    PROPERTY_UNSUPPORTED, RASTERIZED, TARGET_SIZE, TEXT_EMPTY, Target, VARIANT_SWITCH, first_free,
    story_id,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Atom,
    Molecule,
    Organism,
    Template,
}

impl Level {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Atom => "atoms",
            Self::Molecule => "molecules",
            Self::Organism => "organisms",
            Self::Template => "templates",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Atom => "Atoms",
            Self::Molecule => "Molecules",
            Self::Organism => "Organisms",
            Self::Template => "Templates",
        }
    }
}

pub(crate) struct CodeModule {
    pub components: Vec<CodeComponent>,
    pub screens: Vec<CodeScreen>,
    /// File name under the package's `src/assets/` to bytes: copied images
    /// and engine rasters.
    pub assets: BTreeMap<String, Vec<u8>>,
}

pub(crate) struct CodeComponent {
    pub name: String,
    pub level: Level,
    pub design: NodeId,
    pub axes: Vec<CodeAxis>,
    pub props: Vec<CodeProp>,
    pub interaction: Option<Interaction>,
    pub members: Vec<Member>,
    pub default_member: usize,
    /// Every member has the default member's structure, so one tree with
    /// per-member classes renders them all; otherwise a switch.
    pub aligned: bool,
    /// The root is a button: `<button>` on the web, `Pressable` on native.
    pub interactive: bool,
    pub stories: Vec<Story>,
    /// Navigate-on-click reactions inside the component, which every screen
    /// that renders it inherits.
    pub links: Vec<(NodeId, String)>,
}

impl CodeComponent {
    /// `components/<level>/<Name>`, under each package's `src/`.
    pub fn directory(&self) -> String {
        format!("components/{}/{}", self.level.folder(), self.name)
    }

    pub fn title(&self) -> String {
        format!("{}/{}", self.level.title(), self.name)
    }

    /// `Size=Small, State=Default`, the key a member is selected by.
    pub fn member_key(&self, member: &Member) -> String {
        self.axes
            .iter()
            .zip(&member.values)
            .map(|(axis, value)| format!("{}={value}", axis.name))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub(crate) struct CodeAxis {
    /// The design's axis name.
    pub name: String,
    pub prop: String,
    pub values: Vec<String>,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CodeProp {
    pub name: String,
    pub kind: PropKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PropKind {
    Text(String),
    Bool(bool),
    Slot,
}

#[derive(Debug, Clone)]
pub(crate) struct Interaction {
    pub axis: usize,
    /// The value whose members get the pseudo-class styles.
    pub rest: String,
    pub states: Vec<(String, PseudoState)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PseudoState {
    Hover,
    Pressed,
    Focused,
    Disabled,
}

impl PseudoState {
    /// The Tailwind variant: on the root itself, or on a descendant through
    /// the root's `group` class.
    pub fn variant(self, root: bool) -> &'static str {
        match (self, root) {
            (Self::Hover, true) => "hover",
            (Self::Hover, false) => "group-hover",
            (Self::Pressed, true) => "active",
            (Self::Pressed, false) => "group-active",
            (Self::Focused, true) => "focus-visible",
            (Self::Focused, false) => "group-focus-visible",
            (Self::Disabled, true) => "disabled",
            (Self::Disabled, false) => "group-disabled",
        }
    }
}

pub(crate) struct Member {
    pub values: Vec<String>,
    pub root: CodeNode,
}

pub(crate) struct Story {
    pub id: String,
    pub export: String,
    pub node: NodeId,
    pub member: Option<usize>,
    pub modes: BTreeMap<VariableCollectionId, ModeId>,
    pub mode_classes: Vec<String>,
    pub frame: Frame,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub width: f64,
    pub height: f64,
    pub offset: [f64; 2],
}

pub(crate) struct CodeScreen {
    pub name: String,
    pub route: String,
    pub root: CodeNode,
    pub stories: Vec<Story>,
    pub links: Vec<(NodeId, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CodeNode {
    /// The design node, `data-fanta-id`. Inside an inlined instance, the
    /// master node the element comes from.
    pub id: NodeId,
    pub name: String,
    pub element: Element,
    pub layout: Layout,
    pub size: [Size; 2],
    pub position: Position,
    pub flex: Option<FlexItem>,
    pub grid_cell: Option<GridCell>,
    pub declarations: Vec<Declaration>,
    /// React Native style props (`boxShadow`, `backgroundImage`) for what
    /// NativeWind cannot map onto a device: the New Architecture draws them
    /// from their CSS text, and react-native-web passes them to the browser.
    pub style: BTreeMap<&'static str, String>,
    /// An image fill, drawn through the element's inline style.
    pub background_image: Option<BackgroundImage>,
    pub hidden: bool,
    /// The boolean property that shows the node.
    pub visible_prop: Option<String>,
    pub slot: Option<Slot>,
    /// The text property whose classes join the node's own, so an instance
    /// can repaint it.
    pub class_prop: Option<String>,
    pub mode_classes: Vec<String>,
    pub action: Option<NodeAction>,
    /// Rendered as a button: `<button>` on the web, `Pressable` on native.
    pub button: bool,
    /// The button's accessible name when nothing inside it is text.
    pub label: Option<String>,
    /// Has absolutely positioned children, so it is their containing block.
    pub positioned_children: bool,
    /// A box the generator adds (a React Native grid's rows and cells), which
    /// no design node is, so it carries no test id.
    pub synthesized: bool,
    pub children: Vec<CodeNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Element {
    Box,
    Text(TextContent),
    Image {
        import: String,
        alt: String,
    },
    Svg {
        view_box: [f64; 4],
        paths: Vec<SvgPath>,
    },
    Instance(InstanceUse),
    /// An engine render of what the target cannot express.
    Raster {
        import: String,
        alt: String,
        offset: [f64; 2],
        size: [f64; 2],
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextContent {
    pub prop: Option<String>,
    /// The content in runs; a run without declarations is plain text.
    pub runs: Vec<TextRun>,
}

impl TextContent {
    /// One run in the base style.
    pub fn is_plain(&self) -> bool {
        matches!(self.runs.as_slice(), [run] if run.declarations.is_empty())
    }

    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextRun {
    pub text: String,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SvgPath {
    pub d: String,
    pub fill: Option<String>,
    pub even_odd: bool,
    pub stroke: Option<SvgStroke>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SvgStroke {
    pub color: String,
    pub width: f64,
    pub cap: &'static str,
    pub join: &'static str,
    pub dash: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InstanceUse {
    pub component: usize,
    pub props: Vec<(String, PropValue)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PropValue {
    Text(String),
    Bool(bool),
    Variant(String),
    Slot(Box<InstanceUse>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Slot {
    /// The property replaces the node.
    Replace(String),
    /// The property replaces the node's children (a template placeholder).
    Children(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NodeAction {
    Navigate(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BackgroundImage {
    pub import: String,
    /// CSS `background-size`.
    pub size: &'static str,
    pub repeat: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Layout {
    None,
    /// Children positioned absolutely.
    Free,
    Flex(FlexLayout),
    Grid(GridSpec),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlexLayout {
    pub row: bool,
    pub reverse: bool,
    pub wrap: bool,
    /// Between children along the main axis.
    pub gap: f64,
    /// Between wrapped lines.
    pub line_gap: f64,
    pub padding: [f64; 4],
    pub justify: PrimaryAlign,
    pub align: CounterAlign,
    pub content_between: bool,
    pub min: [Option<f64>; 2],
    pub max: [Option<f64>; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GridSpec {
    pub columns: Vec<GridTrack>,
    pub rows: Vec<GridTrack>,
    pub column_gap: f64,
    pub row_gap: f64,
    pub padding: [f64; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Size {
    /// The element's natural size (for an instance, its component's).
    Auto,
    /// Filled by the parent: flex grow, stretch or two insets.
    Fill,
    Hug,
    Px(f64),
    Token(String),
    Css(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Position {
    Flow,
    Absolute { x: Pin, y: Pin },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pin {
    /// Distance from the parent's left (top) edge.
    Start(f64),
    /// Distance from the parent's right (bottom) edge.
    End(f64),
    Both(f64, f64),
    /// Offset of the node's center from the parent's center.
    Center(f64),
    Percent(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlexItem {
    pub grow: f64,
    /// The parent's main axis is horizontal.
    pub row: bool,
    pub align_self: Option<CounterAlign>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Declaration {
    pub property: Property,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// A theme key: `bg-<key>`.
    Token(String),
    Literal(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Property {
    BackgroundColor,
    BackgroundImage,
    Background,
    Color,
    FontFamily,
    FontSize,
    FontWeight,
    LineHeight,
    LetterSpacing,
    FontStyle,
    TextDecoration,
    TextAlign,
    WhiteSpace,
    LineClamp,
    FontVariationSettings,
    TextShadow,
    BorderRadius,
    BorderTopLeftRadius,
    BorderTopRightRadius,
    BorderBottomRightRadius,
    BorderBottomLeftRadius,
    /// React Native draws strokes as borders; the web as box-shadow rings.
    BorderWidth,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderColor,
    BoxShadow,
    Opacity,
    MixBlendMode,
    Filter,
    BackdropFilter,
    Overflow,
    ObjectFit,
    Rotate,
    Transform,
    TransformOrigin,
}

impl CodeNode {
    fn new(id: NodeId, name: &str) -> Self {
        Self {
            id,
            name: name.to_owned(),
            element: Element::Box,
            layout: Layout::None,
            size: [Size::Auto, Size::Auto],
            position: Position::Flow,
            flex: None,
            grid_cell: None,
            declarations: Vec::new(),
            style: BTreeMap::new(),
            background_image: None,
            hidden: false,
            visible_prop: None,
            slot: None,
            class_prop: None,
            mode_classes: Vec::new(),
            action: None,
            button: false,
            label: None,
            positioned_children: false,
            synthesized: false,
            children: Vec::new(),
        }
    }

    fn declare(&mut self, property: Property, value: Value) {
        self.declarations
            .retain(|existing| existing.property != property);
        self.declarations.push(Declaration { property, value });
    }

    fn literal(&mut self, property: Property, value: impl Into<String>) {
        self.declare(property, Value::Literal(value.into()));
    }

    /// Whether `other` has this node's structure, the rule `componentize`
    /// uses: the same kinds of elements in the same order. One tree then
    /// renders both, with classes and values picked per member.
    pub fn aligns_with(&self, other: &CodeNode) -> bool {
        let same_kind = match (&self.element, &other.element) {
            (Element::Box, Element::Box)
            | (Element::Image { .. }, Element::Image { .. })
            | (Element::Raster { .. }, Element::Raster { .. }) => true,
            // A text picked per member is plain; rich text has to match.
            (Element::Text(left), Element::Text(right)) => {
                left.prop == right.prop
                    && (left.runs == right.runs || (left.is_plain() && right.is_plain()))
            }
            (Element::Svg { paths: left, .. }, Element::Svg { paths: right, .. }) => {
                left.len() == right.len()
                    && left.iter().zip(right).all(|(left, right)| {
                        left.fill.is_some() == right.fill.is_some()
                            && left.stroke.is_some() == right.stroke.is_some()
                    })
            }
            (Element::Instance(left), Element::Instance(right)) => {
                left.component == right.component
            }
            _ => false,
        };
        same_kind
            && self.background_image.is_some() == other.background_image.is_some()
            && self.visible_prop == other.visible_prop
            && self.slot == other.slot
            && self.class_prop == other.class_prop
            && self.action == other.action
            && self.button == other.button
            && self.children.len() == other.children.len()
            && self
                .children
                .iter()
                .zip(&other.children)
                .all(|(left, right)| left.aligns_with(right))
    }
}

#[cfg(test)]
pub(crate) fn test_node(id: NodeId) -> CodeNode {
    CodeNode::new(id, "")
}

/// Where a node's data comes from: the scene, or the clones of `instance`
/// being inlined, keyed by the master node each one copies.
#[derive(Clone, Copy)]
enum Source<'a> {
    Scene,
    Expansion {
        clones: &'a BTreeMap<NodeId, CanvasNode>,
        instance: NodeId,
    },
}

#[derive(Clone, Copy)]
struct Context<'a> {
    source: Source<'a>,
    /// Component properties bound to master nodes, while building a member.
    wiring: Option<&'a BTreeMap<NodeId, Wiring>>,
    inside_button: bool,
    /// The root being built is a `<button>`: a component with an
    /// interaction axis.
    root_button: bool,
}

impl<'a> Context<'a> {
    fn scene(wiring: Option<&'a BTreeMap<NodeId, Wiring>>, root_button: bool) -> Self {
        Self {
            source: Source::Scene,
            wiring,
            inside_button: false,
            root_button,
        }
    }
}

fn lookup<'s>(doc: &'s Doc, id: NodeId, source: Source<'s>) -> Option<&'s CanvasNode> {
    match source {
        Source::Scene => doc.scene.get(id),
        Source::Expansion { clones, .. } => clones.get(&id),
    }
}

#[derive(Clone)]
enum Parent {
    Root,
    Free,
    Flex {
        row: bool,
        align: CounterAlign,
        child_layout: bool,
    },
    Grid,
}

#[derive(Clone)]
struct Place {
    parent: Parent,
    parent_size: [f64; 2],
    parent_origin: [f64; 2],
}

impl Place {
    fn root() -> Self {
        Self {
            parent: Parent::Root,
            parent_size: [0.0, 0.0],
            parent_origin: [0.0, 0.0],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Wiring {
    text: Option<String>,
    visible: Option<String>,
    slot: Option<Slot>,
    class: Option<String>,
}

enum PropRef {
    /// A variant property: the instance's member already carries its value.
    Variant,
    Prop(usize),
}

struct Entry {
    members: Vec<ComponentId>,
    default_member: usize,
    design_name: String,
    design: NodeId,
    name: String,
    level: Level,
    axes: Vec<CodeAxis>,
    member_values: Vec<Vec<String>>,
    props: Vec<CodeProp>,
    prop_ids: BTreeMap<ComponentPropId, PropRef>,
    wiring: BTreeMap<NodeId, Wiring>,
    interaction: Option<Interaction>,
    interactive: bool,
}

impl Entry {
    /// The axis values that pick `member`, leaving out the defaults.
    fn variant_props(&self, member: usize) -> Vec<(String, PropValue)> {
        self.axes
            .iter()
            .zip(&self.member_values[member])
            .filter(|(axis, value)| **value != axis.default)
            .map(|(axis, value)| (axis.prop.clone(), PropValue::Variant(value.clone())))
            .collect()
    }
}

struct ScreenFrame {
    frame: NodeId,
    name: String,
    route: String,
}

struct Builder<'a> {
    doc: &'a Doc,
    target: Target,
    assets: &'a BTreeMap<AssetId, Vec<u8>>,
    render: Option<&'a dyn WebRenderSource>,
    theme: &'a Theme,
    findings: &'a mut Vec<Finding>,
    entries: Vec<Entry>,
    by_component: BTreeMap<ComponentId, usize>,
    screens: Vec<ScreenFrame>,
    names: BTreeSet<String>,
    asset_files: BTreeMap<AssetId, String>,
    files: BTreeMap<String, Vec<u8>>,
    file_names: BTreeSet<String>,
    links: Vec<(NodeId, String)>,
}

/// The IR for one target: the native one draws what NativeWind cannot (a
/// grid, blend modes, blurs, inner shadows) another way.
pub(crate) fn build(
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    render: Option<&dyn WebRenderSource>,
    theme: &Theme,
    findings: &mut Vec<Finding>,
    target: Target,
) -> CodeModule {
    let mut builder = Builder {
        doc,
        target,
        assets,
        render,
        theme,
        findings,
        entries: Vec::new(),
        by_component: BTreeMap::new(),
        screens: Vec::new(),
        names: RESERVED_NAMES
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect(),
        asset_files: BTreeMap::new(),
        files: BTreeMap::new(),
        file_names: BTreeSet::new(),
        links: Vec::new(),
    };
    builder.discover_components();
    builder.assign_levels();
    builder.discover_screens();
    let mut components = Vec::with_capacity(builder.entries.len());
    for index in 0..builder.entries.len() {
        components.push(builder.component(index));
    }
    let mut screens = Vec::new();
    for index in 0..builder.screens.len() {
        let mut screen = builder.screen(index);
        let mut inherited = Vec::new();
        component_links(
            &screen.root,
            &components,
            &mut BTreeSet::new(),
            &mut inherited,
        );
        for link in inherited {
            if !screen.links.contains(&link) {
                screen.links.push(link);
            }
        }
        screens.push(screen);
    }
    CodeModule {
        components,
        screens,
        assets: builder.files,
    }
}

/// The links of every component `node` renders, through nested instances and
/// slot fills, each component once.
fn component_links(
    node: &CodeNode,
    components: &[CodeComponent],
    seen: &mut BTreeSet<usize>,
    links: &mut Vec<(NodeId, String)>,
) {
    if let Element::Instance(instance) = &node.element {
        let slots = instance.props.iter().filter_map(|(_, value)| match value {
            PropValue::Slot(slot) => Some(slot.component),
            _ => None,
        });
        for index in std::iter::once(instance.component).chain(slots) {
            if seen.insert(index)
                && let Some(component) = components.get(index)
            {
                for (id, route) in &component.links {
                    // The instance's `data-fanta-id` replaces its root's; a
                    // slot fill is written without one, so it keeps the root's.
                    let shown = if index == instance.component
                        && component.members.iter().any(|member| member.root.id == *id)
                    {
                        node.id
                    } else {
                        *id
                    };
                    links.push((shown, route.clone()));
                }
                for member in &component.members {
                    component_links(&member.root, components, seen, links);
                }
            }
        }
    }
    for child in &node.children {
        component_links(child, components, seen, links);
    }
}

impl Builder<'_> {
    fn discover_components(&mut self) {
        let doc = self.doc;
        let library = &doc.components;
        let mut in_sets = BTreeSet::new();
        let mut groups: Vec<(ComponentId, Option<ComponentId>, Vec<ComponentId>)> = Vec::new();
        for (set_id, set) in &library.sets {
            let mut members = Vec::new();
            for member in &set.members {
                if library.defs.contains_key(member)
                    && !members.contains(member)
                    && !in_sets.contains(member)
                {
                    members.push(*member);
                }
            }
            if members.is_empty() {
                continue;
            }
            in_sets.extend(members.iter().copied());
            groups.push((*set_id, Some(*set_id), members));
        }
        for def_id in library.defs.keys() {
            if !in_sets.contains(def_id) {
                groups.push((*def_id, None, vec![*def_id]));
            }
        }
        groups.sort_by_key(|(primary, ..)| *primary);
        let repainted = repainted_layers(doc);

        for (_, set_id, members) in groups {
            let set = set_id.and_then(|id| library.sets.get(&id));
            let default_member = set
                .and_then(|set| {
                    members
                        .iter()
                        .position(|member| *member == set.default_variant)
                })
                .unwrap_or(0);
            let defs: Vec<_> = members
                .iter()
                .filter_map(|member| library.defs.get(member))
                .collect();
            let Some(default_def) = defs.get(default_member) else {
                continue;
            };
            let design_name = set.map_or(default_def.name.clone(), |set| set.name.clone());
            let design = set.and_then(|set| set.root).unwrap_or(default_def.root);
            let name = self.allocate_name(
                design_name.rsplit('/').next().unwrap_or(&design_name),
                "Component",
            );

            let mut taken: BTreeSet<String> = RESERVED_PROPS
                .iter()
                .map(|name| (*name).to_owned())
                .collect();
            let mut axes = Vec::new();
            let mut member_values = vec![Vec::new(); defs.len()];
            if let Some(set) = set {
                for axis in &set.axes {
                    let mut values = axis.values.clone();
                    for (index, def) in defs.iter().enumerate() {
                        let value = def
                            .variant_of
                            .as_ref()
                            .and_then(|membership| membership.axis_values.get(&axis.name).cloned())
                            .or_else(|| {
                                parse_variant_name(&def.name)?
                                    .into_iter()
                                    .find(|(name, _)| *name == axis.name)
                                    .map(|(_, value)| value)
                            })
                            .or_else(|| axis.values.first().cloned())
                            .unwrap_or_default();
                        if !values.contains(&value) {
                            values.push(value.clone());
                        }
                        member_values[index].push(value);
                    }
                    let default = member_values[default_member]
                        .last()
                        .cloned()
                        .unwrap_or_default();
                    axes.push(CodeAxis {
                        name: axis.name.clone(),
                        prop: identifier(&camel_case(&axis.name, "variant"), &mut taken),
                        values,
                        default,
                    });
                }
            }

            let mut props: Vec<CodeProp> = Vec::new();
            let mut by_design_name: BTreeMap<String, usize> = BTreeMap::new();
            let mut prop_ids = BTreeMap::new();
            let mut wiring: BTreeMap<NodeId, Wiring> = BTreeMap::new();
            let order: Vec<usize> = std::iter::once(default_member)
                .chain((0..defs.len()).filter(|index| *index != default_member))
                .collect();
            for index in order {
                let def = defs[index];
                for prop in &def.props {
                    let kind = match &prop.kind {
                        ComponentPropKind::Variant { axis } => {
                            if axes.iter().any(|code| code.name == *axis) {
                                prop_ids.insert(prop.id, PropRef::Variant);
                            }
                            continue;
                        }
                        ComponentPropKind::Text => PropKind::Text(
                            self.concrete(&prop.default)
                                .and_then(|value| match value {
                                    ResolvedVarValue::String { value }
                                    | ResolvedVarValue::Enum { value } => Some(value),
                                    _ => None,
                                })
                                .unwrap_or_default(),
                        ),
                        ComponentPropKind::Bool => PropKind::Bool(matches!(
                            self.concrete(&prop.default),
                            Some(ResolvedVarValue::Boolean { value: true })
                        )),
                        ComponentPropKind::InstanceSwap => PropKind::Slot,
                        ComponentPropKind::Number | ComponentPropKind::Color => {
                            self.findings.push(Finding::new(
                                Some(def.root),
                                PROPERTY_UNSUPPORTED,
                                format!(
                                    "Property \"{}\" of {name} is a number or color, which the generated component does not expose",
                                    prop.name
                                ),
                            ));
                            continue;
                        }
                    };
                    let design_prop_name = prop
                        .name
                        .split('#')
                        .next()
                        .unwrap_or(&prop.name)
                        .trim()
                        .to_owned();
                    let slot = match by_design_name.get(&design_prop_name) {
                        Some(slot) => *slot,
                        None => {
                            let code_name =
                                identifier(&camel_case(&design_prop_name, "property"), &mut taken);
                            props.push(CodeProp {
                                name: code_name,
                                kind: kind.clone(),
                            });
                            by_design_name.insert(design_prop_name, props.len() - 1);
                            props.len() - 1
                        }
                    };
                    prop_ids.insert(prop.id, PropRef::Prop(slot));
                    let code_name = props[slot].name.clone();
                    for binding in &prop.bindings {
                        let Some(target) = binding.path.last() else {
                            continue;
                        };
                        let entry = wiring.entry(*target).or_default();
                        match (&kind, binding.prop) {
                            (PropKind::Text(_), BoundProp::TextContent) => {
                                entry.text = Some(code_name.clone())
                            }
                            (PropKind::Bool(_), BoundProp::Visible) => {
                                entry.visible = Some(code_name.clone())
                            }
                            (PropKind::Slot, BoundProp::Component) => {
                                entry.slot = Some(Slot::Replace(code_name.clone()))
                            }
                            _ => self.findings.push(Finding::new(
                                Some(*target),
                                PROPERTY_UNSUPPORTED,
                                format!(
                                    "Property \"{}\" of {name} drives a field the generated component does not expose",
                                    prop.name
                                ),
                            )),
                        }
                    }
                    // A swap that no variant binds to a layer replaces the one
                    // that shows its default. One that others bind has no layer
                    // here: a button without its icon.
                    let bound = defs
                        .iter()
                        .flat_map(|def| &def.props)
                        .any(|other| other.id == prop.id && !other.bindings.is_empty());
                    if kind == PropKind::Slot && !bound {
                        let swapped = match &prop.default {
                            VarValue::String { value } => ComponentId::from_str(value).ok(),
                            _ => None,
                        };
                        let target = swapped.and_then(|swapped| {
                            doc.scene.descendants_of(def.root).find(|id| {
                                doc.scene.get(*id).is_some_and(|node| {
                                    matches!(&node.data, NodeData::Instance(instance) if instance.component == swapped)
                                })
                            })
                        });
                        match target {
                            Some(target) => {
                                wiring.entry(target).or_default().slot =
                                    Some(Slot::Replace(code_name.clone()));
                            }
                            None => self.findings.push(Finding::new(
                                Some(def.root),
                                PROPERTY_UNSUPPORTED,
                                format!(
                                    "Instance swap property \"{}\" of {name} names no nested instance; its slot renders nothing by default",
                                    prop.name
                                ),
                            )),
                        }
                    }
                }
            }
            // A layer that some instance repaints takes the color as classes.
            for def in &defs {
                for id in doc.scene.descendants_of(def.root) {
                    let Some(node) = doc.scene.get(id) else {
                        continue;
                    };
                    if id == def.root || !repainted.contains(&id) || repaint(node).is_none() {
                        continue;
                    }
                    let design_prop_name = format!("{} class name", node.name);
                    let index = match by_design_name.get(&design_prop_name) {
                        Some(index) => *index,
                        None => {
                            props.push(CodeProp {
                                name: identifier(
                                    &camel_case(&design_prop_name, "layerClassName"),
                                    &mut taken,
                                ),
                                kind: PropKind::Text(String::new()),
                            });
                            by_design_name.insert(design_prop_name, props.len() - 1);
                            props.len() - 1
                        }
                    };
                    wiring.entry(id).or_default().class = Some(props[index].name.clone());
                }
            }
            // Template placeholders become slots named after the layer.
            for def in &defs {
                for id in doc.scene.descendants_of(def.root) {
                    let Some(node) = doc.scene.get(id) else {
                        continue;
                    };
                    if node
                        .editing
                        .as_ref()
                        .is_none_or(|rules| rules.placeholder.is_none())
                    {
                        continue;
                    }
                    let index = match by_design_name.get(&node.name) {
                        Some(index) => *index,
                        None => {
                            props.push(CodeProp {
                                name: identifier(&camel_case(&node.name, "content"), &mut taken),
                                kind: PropKind::Slot,
                            });
                            by_design_name.insert(node.name.clone(), props.len() - 1);
                            props.len() - 1
                        }
                    };
                    let code_name = props[index].name.clone();
                    let has_children = !doc.scene.children_of(Some(id)).is_empty();
                    wiring.entry(id).or_default().slot = Some(if has_children && node.is_group() {
                        Slot::Children(code_name)
                    } else {
                        Slot::Replace(code_name)
                    });
                }
            }

            let interaction = set.and_then(|_| self.interaction(&axes, &member_values, &members));
            let interactive =
                interaction.is_some() || doc.scene.get(default_def.root).is_some_and(has_click);
            let index = self.entries.len();
            if let Some(set_id) = set_id {
                self.by_component.insert(set_id, index);
            }
            for member in &members {
                self.by_component.insert(*member, index);
            }
            self.entries.push(Entry {
                members,
                default_member,
                design_name,
                design,
                name,
                level: Level::Atom,
                axes,
                member_values,
                props,
                prop_ids,
                wiring,
                interaction,
                interactive,
            });
        }
    }

    /// The axis whose values are interaction states, by name or by the
    /// while-hovering and while-pressing variant swaps between members.
    fn interaction(
        &self,
        axes: &[CodeAxis],
        member_values: &[Vec<String>],
        members: &[ComponentId],
    ) -> Option<Interaction> {
        for (index, axis) in axes.iter().enumerate() {
            let rest = axis
                .values
                .iter()
                .find(|value| value.eq_ignore_ascii_case("default"));
            let states: Vec<(String, PseudoState)> = axis
                .values
                .iter()
                .filter_map(|value| Some((value.clone(), pseudo_state(value)?)))
                .collect();
            if let Some(rest) = rest
                && !states.is_empty()
                && states.len() + 1 == axis.values.len()
            {
                return Some(Interaction {
                    axis: index,
                    rest: rest.clone(),
                    states,
                });
            }
        }
        let mut found: Option<Interaction> = None;
        for (from, member) in members.iter().enumerate() {
            let Some(def) = self.doc.components.def(*member) else {
                continue;
            };
            for id in self.doc.scene.descendants_of(def.root) {
                let Some(node) = self.doc.scene.get(id) else {
                    continue;
                };
                for reaction in &node.reactions {
                    let state = match reaction.trigger {
                        Trigger::WhileHovering => PseudoState::Hover,
                        Trigger::WhilePressing => PseudoState::Pressed,
                        _ => continue,
                    };
                    for action in reaction.actions() {
                        let DesignAction::UpdateVariant { component, .. } = action else {
                            continue;
                        };
                        let Some(to) = members.iter().position(|member| member == component) else {
                            continue;
                        };
                        let differing: Vec<usize> = (0..axes.len())
                            .filter(|axis| {
                                member_values[from].get(*axis) != member_values[to].get(*axis)
                            })
                            .collect();
                        let [axis] = differing[..] else {
                            continue;
                        };
                        let rest = member_values[from][axis].clone();
                        let value = member_values[to][axis].clone();
                        let interaction = found.get_or_insert_with(|| Interaction {
                            axis,
                            rest: rest.clone(),
                            states: Vec::new(),
                        });
                        if interaction.axis == axis
                            && interaction.rest == rest
                            && !interaction
                                .states
                                .iter()
                                .any(|(existing, _)| *existing == value)
                        {
                            interaction.states.push((value, state));
                        }
                    }
                }
            }
        }
        found
    }

    fn assign_levels(&mut self) {
        let mut memo: Vec<Option<Level>> = vec![None; self.entries.len()];
        let mut visiting = BTreeSet::new();
        for index in 0..self.entries.len() {
            self.level_of(index, &mut memo, &mut visiting);
        }
        for (entry, level) in self.entries.iter_mut().zip(memo) {
            entry.level = level.unwrap_or(Level::Organism);
        }
    }

    fn level_of(
        &self,
        index: usize,
        memo: &mut Vec<Option<Level>>,
        visiting: &mut BTreeSet<usize>,
    ) -> Level {
        if let Some(level) = memo[index] {
            return level;
        }
        let entry = &self.entries[index];
        if let Some(level) = level_prefix(&entry.design_name) {
            memo[index] = Some(level);
            return level;
        }
        if !visiting.insert(index) {
            return Level::Organism;
        }
        let mut placeholder = false;
        let mut used = BTreeSet::new();
        for member in &entry.members {
            let Some(def) = self.doc.components.def(*member) else {
                continue;
            };
            for id in self.doc.scene.descendants_of(def.root) {
                let Some(node) = self.doc.scene.get(id) else {
                    continue;
                };
                placeholder |= node
                    .editing
                    .as_ref()
                    .is_some_and(|rules| rules.placeholder.is_some());
                if let NodeData::Instance(instance) = &node.data
                    && let Some(other) = self.by_component.get(&instance.component)
                {
                    used.insert(*other);
                }
            }
        }
        let level = if placeholder {
            Level::Template
        } else if used.is_empty() {
            Level::Atom
        } else if used
            .iter()
            .all(|other| *other != index && self.level_of(*other, memo, visiting) == Level::Atom)
        {
            Level::Molecule
        } else {
            Level::Organism
        };
        visiting.remove(&index);
        memo[index] = Some(level);
        level
    }

    fn discover_screens(&mut self) {
        let doc = self.doc;
        let candidates: Vec<NodeId> = if doc.pages().is_empty() {
            doc.scene.roots().to_vec()
        } else {
            doc.pages()
                .iter()
                .flat_map(|page| doc.scene.children_of(Some(*page)).to_vec())
                .collect()
        };
        let set_roots: BTreeSet<NodeId> = doc
            .components
            .sets
            .values()
            .filter_map(|set| set.root)
            .collect();
        // `index` is the start screen's file among Expo Router's routes.
        let mut routes = BTreeSet::from(["index".to_owned()]);
        let mut frames = Vec::new();
        for id in candidates {
            let Some(node) = doc.scene.get(id) else {
                continue;
            };
            let is_frame =
                matches!(&node.data, NodeData::Group(group) if group.clip_size.is_some());
            if !is_frame || doc.is_component_root(id) || set_roots.contains(&id) {
                continue;
            }
            frames.push(id);
        }
        let start = doc
            .flow_start()
            .filter(|start| frames.contains(start))
            .or_else(|| frames.first().copied());
        for frame in frames {
            let name = doc.scene.get(frame).map_or("", |node| node.name.as_str());
            let code_name = self.allocate_name(name, "Screen");
            let route = if Some(frame) == start {
                "/".to_owned()
            } else {
                format!("/{}", unique(&slugify(name, "screen"), &mut routes))
            };
            self.screens.push(ScreenFrame {
                frame,
                name: code_name,
                route,
            });
        }
        // Sorted by route so the index route comes first.
        self.screens.sort_by_key(|screen| screen.route != "/");
    }

    /// A component or screen name no other takes, ignoring case: folders on
    /// macOS and Windows and Storybook ids do. It also declares `<Name>Props`.
    fn allocate_name(&mut self, name: &str, fallback: &str) -> String {
        let base = pascal_case(name, fallback);
        let name = first_free(
            |candidate| {
                self.names.contains(&candidate.to_ascii_lowercase())
                    || self
                        .names
                        .contains(&format!("{candidate}Props").to_ascii_lowercase())
            },
            |attempt| numbered(&base, attempt),
        );
        self.names.insert(name.to_ascii_lowercase());
        self.names
            .insert(format!("{name}Props").to_ascii_lowercase());
        name
    }

    fn component(&mut self, index: usize) -> CodeComponent {
        let wiring = self.entries[index].wiring.clone();
        let interactive = self.entries[index].interactive;
        let design_name = &self.entries[index].design_name;
        let label = match design_name.rsplit('/').next().map(str::trim) {
            Some(last) if !last.is_empty() => last.to_owned(),
            _ => self.entries[index].name.clone(),
        };
        self.links.clear();
        let mut members = Vec::new();
        for (member_index, member) in self.entries[index].members.clone().into_iter().enumerate() {
            let Some(root_id) = self.doc.components.def(member).map(|def| def.root) else {
                continue;
            };
            let mut root = self
                .node(
                    root_id,
                    Context::scene(Some(&wiring), interactive),
                    &Place::root(),
                )
                .unwrap_or_else(|| CodeNode::new(root_id, ""));
            self.accessibility(root_id);
            if interactive && let Some(node) = self.doc.scene.get(root_id) {
                let size = self.node_box(node, root_id).1;
                self.target_size(root_id, size);
            }
            // A button with nothing to read is named after the component,
            // not after its variant layer.
            if let Some(node) = self.doc.scene.get(root_id)
                && meta_label(node).is_none()
                && root.label.as_deref() == Some(node.name.as_str())
            {
                root.label = Some(label.clone());
            }
            members.push(Member {
                values: self.entries[index].member_values[member_index].clone(),
                root,
            });
        }
        // shortcut: a variant member's elements carry that member's ids, which
        // a screen shows only for the member its instance picks, so links
        // inside variant sets are not inherited; follow the picked member when
        // a design needs it.
        let links = std::mem::take(&mut self.links);
        let links = if members.len() == 1 {
            links
        } else {
            Vec::new()
        };
        let entry = &self.entries[index];
        let default_member = entry.default_member.min(members.len().saturating_sub(1));
        let aligned = members.iter().all(|member| {
            members
                .get(default_member)
                .is_some_and(|default| default.root.aligns_with(&member.root))
        });
        let mut component = CodeComponent {
            name: entry.name.clone(),
            level: entry.level,
            design: entry.design,
            axes: entry
                .axes
                .iter()
                .map(|axis| CodeAxis {
                    name: axis.name.clone(),
                    prop: axis.prop.clone(),
                    values: axis.values.clone(),
                    default: axis.default.clone(),
                })
                .collect(),
            props: entry.props.clone(),
            interaction: entry.interaction.clone(),
            members,
            default_member,
            aligned,
            interactive,
            stories: Vec::new(),
            links,
        };
        if !aligned {
            self.findings.push(Finding::new(
                Some(component.design),
                VARIANT_SWITCH,
                format!(
                    "The variants of {} do not share one structure, so the component switches between whole trees and the pointer shows no pseudo-class styles",
                    component.name
                ),
            ));
        }
        let title = component.title();
        let mut exports = taken_story_ids(&title, &component.name);
        let mut stories = Vec::new();
        for (member_index, member) in component.members.iter().enumerate() {
            let export = if component.axes.is_empty() {
                "Default".to_owned()
            } else {
                component
                    .axes
                    .iter()
                    .zip(&member.values)
                    .map(|(axis, value)| {
                        format!(
                            "{}{}",
                            pascal_case(&axis.name, "Axis"),
                            pascal_case(value, "Value")
                        )
                    })
                    .collect()
            };
            stories.extend(self.stories(
                &title,
                &export,
                member.root.id,
                Some(member_index),
                &mut exports,
            ));
        }
        component.stories = stories;
        component
    }

    fn screen(&mut self, index: usize) -> CodeScreen {
        let frame = self.screens[index].frame;
        let name = self.screens[index].name.clone();
        let route = self.screens[index].route.clone();
        self.links.clear();
        let mut root = self
            .node(frame, Context::scene(None, false), &Place::root())
            .unwrap_or_else(|| CodeNode::new(frame, &name));
        // The page or section around the frame pins these on the canvas.
        for (collection, mode) in self.inherited_pins(frame) {
            if let Some(class) = self.theme.mode_class(collection, mode) {
                root.mode_classes.push(class);
            }
        }
        self.accessibility(frame);
        let links = std::mem::take(&mut self.links);
        let mut exports = taken_story_ids(&format!("Screens/{name}"), &name);
        let stories = self.stories(
            &format!("Screens/{name}"),
            "Default",
            frame,
            None,
            &mut exports,
        );
        CodeScreen {
            name,
            route,
            root,
            stories,
            links,
        }
    }

    /// A story per member or screen, and one more per mode of every
    /// collection the code reads through custom properties and nothing pins.
    /// `ids` holds the story ids the file already uses.
    fn stories(
        &mut self,
        title: &str,
        export: &str,
        node: NodeId,
        member: Option<usize>,
        ids: &mut BTreeSet<String>,
    ) -> Vec<Story> {
        let frame = self.frame(node);
        let own_pins = self
            .doc
            .scene
            .get(node)
            .map(|root| self.pins(root))
            .unwrap_or_default();
        let inherited = self.inherited_pins(node);
        // A screen's root carries the modes pinned around it as classes; a
        // component's stories apply them around it, as the canvas does.
        let applied = if member.is_some() {
            inherited.clone()
        } else {
            BTreeMap::new()
        };
        let applied_classes: Vec<String> = applied
            .iter()
            .filter_map(|(collection, mode)| self.theme.mode_class(*collection, *mode))
            .collect();
        let mut stories = Vec::new();
        let mut add = |export: String,
                       modes: BTreeMap<VariableCollectionId, ModeId>,
                       mode_classes: Vec<String>| {
            let export = first_free(
                |candidate| ids.contains(&story_id(title, candidate)),
                |attempt| numbered(&export, attempt),
            );
            let id = story_id(title, &export);
            ids.insert(id.clone());
            stories.push(Story {
                id,
                export,
                node,
                member,
                modes,
                mode_classes,
                frame,
            });
        };
        add(export.to_owned(), applied.clone(), applied_classes.clone());
        let mut visited = BTreeSet::new();
        let mut collections = BTreeSet::new();
        let mut baked = Vec::new();
        self.collections_used(node, &mut visited, &mut collections, &mut baked);
        // A pinned collection shows only its pinned mode, in code and golden.
        collections.retain(|collection| {
            !own_pins.contains_key(collection) && !inherited.contains_key(collection)
        });
        for collection_id in collections {
            let (Some(collection), Some(names)) = (
                self.doc.variables.collections.get(&collection_id),
                self.theme.collections.get(&collection_id),
            ) else {
                continue;
            };
            for mode in &collection.modes {
                if mode.id == names.root_mode {
                    continue;
                }
                let Some(class) = self.theme.mode_class(collection_id, mode.id) else {
                    continue;
                };
                let mut modes = applied.clone();
                modes.insert(collection_id, mode.id);
                let mut mode_classes = applied_classes.clone();
                mode_classes.push(class);
                add(
                    format!(
                        "{export}{}{}",
                        pascal_case(&collection.name, "Collection"),
                        pascal_case(&mode.name, "Mode")
                    ),
                    modes,
                    mode_classes,
                );
            }
        }
        for (id, property, variable) in baked {
            let mut collections = BTreeSet::new();
            self.variable_collections(variable, &mut collections);
            let changes_by_mode = collections.iter().any(|collection| {
                self.doc
                    .variables
                    .collections
                    .get(collection)
                    .is_some_and(|collection| collection.modes.len() > 1)
            });
            let Some(variable) = self.doc.variables.variable(variable) else {
                continue;
            };
            if !changes_by_mode {
                continue;
            }
            let what = match property {
                BoundProp::TextContent => "text",
                BoundProp::Visible => "visibility",
                _ => "image",
            };
            self.findings.push(Finding::new(
                Some(id),
                APPROXIMATED,
                format!(
                    "Its {what} is bound to \"{}\", which changes by mode; the generated code keeps the value the canvas shows",
                    variable.name
                ),
            ));
        }
        stories
    }

    /// The modes `node` pins that are modes of their collections, the pins
    /// the engine honors.
    fn pins(&self, node: &CanvasNode) -> BTreeMap<VariableCollectionId, ModeId> {
        let Some(group) = node.data.as_group() else {
            return BTreeMap::new();
        };
        group
            .explicit_modes
            .iter()
            .filter(|(collection, mode)| {
                self.doc
                    .variables
                    .collections
                    .get(collection)
                    .is_some_and(|collection| collection.has_mode(**mode))
            })
            .map(|(collection, mode)| (*collection, *mode))
            .collect()
    }

    /// The modes the frames around `node` pin for the collections `node`
    /// does not pin itself, the nearest pin winning, as the engine resolves
    /// them.
    fn inherited_pins(&self, node: NodeId) -> BTreeMap<VariableCollectionId, ModeId> {
        let own = self
            .doc
            .scene
            .get(node)
            .map(|node| self.pins(node))
            .unwrap_or_default();
        let mut inherited = BTreeMap::new();
        for ancestor in self.doc.scene.ancestors_of(node) {
            for (collection, mode) in self.pins(ancestor) {
                if !own.contains_key(&collection) {
                    inherited.entry(collection).or_insert(mode);
                }
            }
        }
        inherited
    }

    /// The collections the code under `root` reads through custom
    /// properties; `baked` gets the bindings it writes as values instead.
    fn collections_used(
        &self,
        root: NodeId,
        visited: &mut BTreeSet<NodeId>,
        collections: &mut BTreeSet<VariableCollectionId>,
        baked: &mut Vec<(NodeId, BoundProp, VariableId)>,
    ) {
        if !visited.insert(root) {
            return;
        }
        for id in self.doc.scene.descendants_of(root) {
            let Some(node) = self.doc.scene.get(id) else {
                continue;
            };
            for (property, variable) in &node.bindings {
                if reads_custom_property(*property) {
                    self.variable_collections(*variable, collections);
                } else {
                    baked.push((id, *property, *variable));
                }
            }
            if let NodeData::Instance(instance) = &node.data
                && let Some(resolved) = resolved_component(&self.doc.components, instance)
            {
                self.collections_used(resolved.resolved_root, visited, collections, baked);
            }
        }
    }

    fn variable_collections(
        &self,
        variable: VariableId,
        collections: &mut BTreeSet<VariableCollectionId>,
    ) {
        let mut seen = BTreeSet::new();
        let mut pending = vec![variable];
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(variable) = self.doc.variables.variable(id) else {
                continue;
            };
            collections.insert(variable.collection);
            for value in variable.values_by_mode.values() {
                if let VarValue::Alias { variable } = value {
                    pending.push(*variable);
                }
            }
        }
    }

    /// The story box: the node's visual bounds (effects included) when a
    /// renderer is present, else its own box, with the node's offset in it.
    fn frame(&self, node: NodeId) -> Frame {
        let own = self.doc.scene.world_bounds(node);
        let visual = self
            .render
            .and_then(|render| render.design_bounds(node))
            .or(own);
        match (own, visual) {
            (Some(own), Some(visual)) => Frame {
                width: round(visual.width()),
                height: round(visual.height()),
                offset: [
                    round(own.min_x - visual.min_x),
                    round(own.min_y - visual.min_y),
                ],
            },
            _ => Frame {
                width: 0.0,
                height: 0.0,
                offset: [0.0, 0.0],
            },
        }
    }

    fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.doc.scene.children_of(Some(id)).to_vec()
    }

    fn node(&mut self, id: NodeId, context: Context<'_>, place: &Place) -> Option<CodeNode> {
        let mut node = lookup(self.doc, id, context.source)?.clone();
        // A clone carries a fresh id; everything written names the master node.
        node.id = id;
        let mut code = CodeNode::new(id, &node.name);
        code.hidden = node.flags.contains(NodeFlags::HIDDEN);
        // The canvas draws a bound visibility, not the flag; an expansion
        // has already applied it.
        if matches!(context.source, Source::Scene)
            && let Some(variable) = node.bindings.get(&BoundProp::Visible)
            && let Some(ResolvedVarValue::Boolean { value }) = self.resolve(*variable, id)
        {
            code.hidden = !value;
        }
        let wiring = context.wiring.and_then(|wiring| wiring.get(&id)).cloned();
        if let Some(wiring) = &wiring {
            code.visible_prop = wiring.visible.clone();
            code.slot = wiring.slot.clone();
            code.class_prop = wiring.class.clone();
        }
        // A property shows or hides the node, whatever the master's flag.
        if code.visible_prop.is_some() {
            code.hidden = false;
        }
        let clickable =
            has_click(&node) || (context.root_button && matches!(place.parent, Parent::Root));
        let (origin, size) = self.node_box(&node, id);
        let mut own = own_size(&node, size);
        for (axis, property) in [BoundProp::ClipWidth, BoundProp::ClipHeight]
            .into_iter()
            .enumerate()
        {
            if let (Size::Px(_), Some(variable)) = (&own[axis], node.bindings.get(&property)) {
                own[axis] = match self.token_value(*variable, TokenGroup::Spacing) {
                    Value::Token(key) => Size::Token(key),
                    Value::Literal(css) if !css.is_empty() => Size::Css(css),
                    Value::Literal(_) => continue,
                };
            }
        }
        self.place(&mut code, &node, origin, size, own, place);
        self.wrapper(&mut code, &node);

        match &node.data {
            NodeData::Group(group) => self.group(&mut code, &node, group, size, context, clickable),
            NodeData::Vector(vector) => self.vector(&mut code, &node, vector, origin, size),
            NodeData::Text(text) => self.text(
                &mut code,
                &node,
                text,
                wiring.and_then(|wiring| wiring.text),
                context,
            ),
            NodeData::Bitmap(bitmap) => {
                if let Some(import) = self.asset(bitmap.asset, id) {
                    code.element = Element::Image {
                        import,
                        alt: alt_text(&node),
                    };
                    let fit = match bitmap.fit {
                        ImageFitMode::Fill => "cover",
                        ImageFitMode::Fit => "contain",
                        ImageFitMode::Stretch => "fill",
                        ImageFitMode::Tile => {
                            self.approximate(id, "a tiled image is drawn once, covering the box");
                            "cover"
                        }
                    };
                    code.literal(Property::ObjectFit, fit);
                    self.effects(&mut code, &node, ShadowTarget::Box);
                    if bitmap.crop.is_some() || bitmap.tint.is_some() {
                        self.approximate(id, "image crop and tint are not drawn");
                    }
                }
            }
            NodeData::Instance(instance) => self.instance(&mut code, &node, instance, context),
            NodeData::Boolean(boolean) => {
                let geometry = boolean_geometry_signature(&self.doc.scene, id)
                    .ok()
                    .and_then(|signature| boolean.baked_vector(&signature))
                    .map(|vector| vector.path)
                    .or_else(|| self.render.and_then(|render| render.outline(id)));
                match geometry {
                    Some(path) => {
                        let vector = VectorNode {
                            path,
                            fills: boolean.fills.clone(),
                            strokes: boolean.strokes.clone(),
                            ..VectorNode::default()
                        };
                        let (origin, size) = path_box(&vector.path);
                        self.vector(&mut code, &node, &vector, origin, size);
                    }
                    None => self.raster(
                        &mut code,
                        id,
                        size,
                        "A boolean operation without its outline",
                    ),
                }
            }
            NodeData::TextPath(_) => self.raster(&mut code, id, size, "Text on a path"),
            NodeData::Video(_)
            | NodeData::Audio(_)
            | NodeData::NodeGraph(_)
            | NodeData::Model3d(_)
            | NodeData::AiArtifact(_)
            | NodeData::Embed(_) => {
                let what = format!("A {} layer", node.data.kind_tag().replace('_', " "));
                self.raster(&mut code, id, size, &what)
            }
        }

        if self.target == Target::Native
            && !matches!(code.element, Element::Raster { .. })
            && let Some(what) = native_raster(&node, &code)
        {
            match context.source {
                Source::Scene => self.raster(&mut code, id, size, what),
                // The engine draws scene nodes: here it would draw the master,
                // without the overrides this instance shows.
                Source::Expansion { instance, .. } => self.findings.push(Finding::new(
                    Some(instance),
                    APPROXIMATED,
                    format!(
                        "{what} inside this instance, which is written out in place, keeps its classes, which a device does not draw"
                    ),
                )),
            }
        }
        // Images and SVGs keep their own width between two insets, so they
        // need their size where other elements stretch.
        if matches!(code.element, Element::Image { .. } | Element::Svg { .. })
            && let Position::Absolute { x, y } = &code.position
        {
            for (axis, pin) in [x, y].into_iter().enumerate() {
                if matches!(pin, Pin::Both(..)) && code.size[axis] == Size::Fill {
                    code.size[axis] = Size::Px(round(size[axis]));
                }
            }
        }
        if !matches!(code.element, Element::Instance(_)) {
            self.reactions(&mut code, &node);
        }
        if has_click(&node) {
            self.target_size(id, size);
            if context.inside_button {
                self.findings.push(Finding::new(
                    Some(id),
                    INTERACTION_UNSUPPORTED,
                    "A click target inside another is generated without its own button",
                ));
            }
        }
        let raster = matches!(code.element, Element::Raster { .. });
        code.button = clickable
            && !context.inside_button
            && (raster || matches!(code.element, Element::Box | Element::Text(_)));
        // An engine image carries no text, so it reads the text it shows.
        if code.button && (raster || !self.names_itself(id, &mut BTreeSet::new())) {
            code.label = Some(
                meta_label(&node)
                    .or_else(|| raster.then(|| self.design_text(id)).flatten())
                    .unwrap_or_else(|| node.name.clone()),
            );
        }
        Some(code)
    }

    /// The visible text the design shows under `id`, the name of an engine
    /// image that is a button.
    fn design_text(&self, id: NodeId) -> Option<String> {
        let doc = self.doc;
        let texts: Vec<String> = doc
            .scene
            .descendants_of(id)
            .filter_map(|descendant| {
                let shown =
                    displayed_text_node(&doc.scene, &doc.variables, &doc.active_modes, descendant)?;
                let NodeData::Text(text) = &shown.data else {
                    return None;
                };
                let content = text.content.trim();
                (!shown.flags.contains(NodeFlags::HIDDEN) && !content.is_empty())
                    .then(|| content.to_owned())
            })
            .collect();
        (!texts.is_empty()).then(|| texts.join(" "))
    }

    /// Whether the design under `id` holds text or an image with alternative
    /// text, which name a button for screen readers.
    fn names_itself(&self, id: NodeId, visited: &mut BTreeSet<NodeId>) -> bool {
        if !visited.insert(id) {
            return false;
        }
        self.doc.scene.descendants_of(id).any(|descendant| {
            let Some(node) = self.doc.scene.get(descendant) else {
                return false;
            };
            match &node.data {
                NodeData::Text(text) => {
                    !node.flags.contains(NodeFlags::HIDDEN) && !text.content.trim().is_empty()
                }
                NodeData::Bitmap(_) => !alt_text(node).trim().is_empty(),
                NodeData::Instance(instance) => resolved_component(&self.doc.components, instance)
                    .is_some_and(|resolved| self.names_itself(resolved.resolved_root, visited)),
                _ => false,
            }
        })
    }

    /// The node's box in its own coordinates: origin and size.
    fn node_box(&self, node: &CanvasNode, id: NodeId) -> ([f64; 2], [f64; 2]) {
        match &node.data {
            NodeData::Group(group) => match group.clip_size.or(group.local_size) {
                Some(size) => ([0.0, 0.0], size),
                None => bounds_box(self.doc.scene.local_bounds(id)),
            },
            NodeData::Vector(vector) => path_box(&vector.path),
            NodeData::TextPath(text) => bounds_box(text.path.rough_bounds()),
            NodeData::Boolean(_) => bounds_box(self.doc.scene.local_bounds(id)),
            data => ([0.0, 0.0], data.local_size().unwrap_or([0.0, 0.0])),
        }
    }

    fn place(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        origin: [f64; 2],
        size: [f64; 2],
        own: [Size; 2],
        place: &Place,
    ) {
        code.size = own;
        // SVG matrix order: x' = xx·x + yx·y + tx, y' = xy·x + yy·y + ty.
        let [x_x, x_y, y_x, y_y, translate_x, translate_y] = node.transform.to_components();
        let corner = [
            x_x * origin[0] + y_x * origin[1] + translate_x - place.parent_origin[0],
            x_y * origin[0] + y_y * origin[1] + translate_y - place.parent_origin[1],
        ];
        let rotated = !(x_x == 1.0 && x_y == 0.0 && y_x == 0.0 && y_y == 1.0);
        if rotated {
            let pure_rotation = (x_x - y_y).abs() < 1e-9
                && (x_y + y_x).abs() < 1e-9
                && ((x_x * x_x + x_y * x_y) - 1.0).abs() < 1e-6;
            if pure_rotation {
                code.literal(
                    Property::Rotate,
                    format!("{}deg", number(round(x_y.atan2(x_x).to_degrees()))),
                );
            } else {
                code.literal(
                    Property::Transform,
                    format!(
                        "matrix({},{},{},{},0,0)",
                        number(x_x),
                        number(x_y),
                        number(y_x),
                        number(y_y)
                    ),
                );
            }
            code.literal(Property::TransformOrigin, "top-left");
        }
        let layout_child = node.layout_child.unwrap_or_default();
        match &place.parent {
            Parent::Root => {}
            Parent::Flex {
                row,
                align,
                child_layout,
            } if !layout_child.absolute => {
                let layout_child = if *child_layout {
                    layout_child
                } else {
                    Default::default()
                };
                let (main, cross) = if *row { (0, 1) } else { (1, 0) };
                let grow = f64::from(layout_child.grow);
                if grow > 0.0 {
                    code.size[main] = Size::Fill;
                }
                let stretch = layout_child.align_self == Some(CounterAlign::Stretch)
                    || (layout_child.align_self.is_none() && *align == CounterAlign::Stretch);
                if stretch {
                    code.size[cross] = Size::Fill;
                }
                code.flex = Some(FlexItem {
                    grow,
                    row: *row,
                    align_self: layout_child.align_self,
                });
                if rotated {
                    self.approximate(
                        node.id,
                        "auto layout places a rotated child by its unrotated box",
                    );
                }
            }
            Parent::Grid if !layout_child.absolute => {
                code.grid_cell = layout_child.grid;
            }
            Parent::Free | Parent::Flex { .. } | Parent::Grid => {
                let constraints = node.constraints.unwrap_or_default();
                let [width, height] = size;
                let [parent_width, parent_height] = place.parent_size;
                let x = match constraints.horizontal {
                    ConstraintH::Left => Pin::Start(corner[0]),
                    ConstraintH::Right => Pin::End(parent_width - corner[0] - width),
                    ConstraintH::LeftRight => {
                        code.size[0] = Size::Fill;
                        Pin::Both(corner[0], parent_width - corner[0] - width)
                    }
                    ConstraintH::Center => {
                        Pin::Center(corner[0] + width / 2.0 - parent_width / 2.0)
                    }
                    ConstraintH::Scale if parent_width > 0.0 => {
                        code.size[0] =
                            Size::Css(format!("{}%", number(round(width / parent_width * 100.0))));
                        Pin::Percent(round(corner[0] / parent_width * 100.0))
                    }
                    ConstraintH::Scale => Pin::Start(corner[0]),
                };
                let y = match constraints.vertical {
                    ConstraintV::Top => Pin::Start(corner[1]),
                    ConstraintV::Bottom => Pin::End(parent_height - corner[1] - height),
                    ConstraintV::TopBottom => {
                        code.size[1] = Size::Fill;
                        Pin::Both(corner[1], parent_height - corner[1] - height)
                    }
                    ConstraintV::Center => {
                        Pin::Center(corner[1] + height / 2.0 - parent_height / 2.0)
                    }
                    ConstraintV::Scale if parent_height > 0.0 => {
                        code.size[1] = Size::Css(format!(
                            "{}%",
                            number(round(height / parent_height * 100.0))
                        ));
                        Pin::Percent(round(corner[1] / parent_height * 100.0))
                    }
                    ConstraintV::Scale => Pin::Start(corner[1]),
                };
                code.position = Position::Absolute { x, y };
            }
        }
    }

    /// Opacity, blend mode, blurs and shadows: the wrapper fields every node
    /// kind carries. Shadows land in the box shadow, text shadow or filter
    /// once the element is known; see [`Self::effects`].
    fn wrapper(&mut self, code: &mut CodeNode, node: &CanvasNode) {
        if let Some(variable) = node.bindings.get(&BoundProp::Opacity) {
            code.declare(
                Property::Opacity,
                self.token_value(*variable, TokenGroup::Opacity),
            );
        } else if node.opacity.get() < 1.0 {
            code.literal(
                Property::Opacity,
                number(round(f64::from(node.opacity.get()))),
            );
        }
        if node.blend_mode != BlendMode::Normal {
            match css_blend_mode(node.blend_mode) {
                Some(mode) => code.literal(Property::MixBlendMode, mode),
                None => self.approximate(
                    node.id,
                    "this blend mode has no CSS equivalent and draws as normal",
                ),
            }
        }
        for blur in &node.blurs {
            let radius = px(blur.radius.max(0.0) * 0.5);
            match blur.kind {
                BlurKind::Layer => code.literal(Property::Filter, format!("blur({radius})")),
                BlurKind::Background => {
                    code.literal(Property::BackdropFilter, radius);
                    // Nor would the engine's image: it draws the layer alone.
                    if self.target == Target::Native {
                        self.approximate(
                            node.id,
                            "on React Native, a background blur is drawn in a browser only; a device does not blur what is behind the layer",
                        );
                    }
                }
            }
        }
    }

    fn group(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        group: &GroupNode,
        size: [f64; 2],
        context: Context<'_>,
        clickable: bool,
    ) {
        let fills: Vec<Fill> = group
            .background
            .iter()
            .chain(group.background_fills.iter())
            .cloned()
            .collect();
        if self.box_paint(code, node, &fills, size).is_err() {
            self.approximate(node.id, "a fill CSS cannot draw (pattern, shader, video, angular or diamond gradient) is left out");
        }
        let [border_top, border_right, border_bottom, border_left] =
            self.box_strokes(code, node, &group.strokes);
        self.radius(
            code,
            node,
            group.corner_radius,
            group.corner_radii,
            group.corner_smoothing,
        );
        self.effects(code, node, ShadowTarget::Box);
        let clips = group.clip_size.is_some()
            && node
                .meta
                .get("clip_content")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
        if clips {
            code.literal(Property::Overflow, "hidden");
        }
        for (collection, mode) in &group.explicit_modes {
            if let Some(class) = self.theme.mode_class(*collection, *mode) {
                code.mode_classes.push(class);
            }
        }
        if !matches!(context.source, Source::Scene) && !group.explicit_modes.is_empty() {
            self.approximate(
                node.id,
                "a mode pinned inside an inlined instance follows the instance",
            );
        }

        let children = self.children(node.id);
        if children.is_empty() {
            return;
        }
        let masked = children.iter().any(|child| {
            lookup(self.doc, *child, context.source).is_some_and(|child| child.is_mask)
        });
        if masked && matches!(context.source, Source::Scene) && self.render.is_some() {
            self.raster(code, node.id, size, "A layer with a mask");
            return;
        }
        if masked {
            self.approximate(
                node.id,
                "masks are not drawn; the masked layers show in full",
            );
        }

        let (parent, mut layout) = match &group.auto_layout {
            Some(auto_layout) if auto_layout.mode == LayoutMode::Grid => {
                let grid = group.grid.clone().unwrap_or_default();
                (
                    Parent::Grid,
                    Layout::Grid(GridSpec {
                        columns: grid.columns,
                        rows: grid.rows,
                        column_gap: grid.column_gap,
                        row_gap: grid.row_gap,
                        padding: auto_layout.padding,
                    }),
                )
            }
            Some(auto_layout) => {
                let row = auto_layout.mode == LayoutMode::Horizontal;
                if auto_layout.spacing < 0.0 || auto_layout.counter_spacing < 0.0 {
                    self.approximate(node.id, "negative spacing is drawn as no gap");
                }
                if auto_layout.reverse_z {
                    self.approximate(node.id, "\"last on top\" stacking is drawn first on top");
                }
                let mut padding = auto_layout.padding;
                if auto_layout.include_strokes
                    && let Some(stroke) = group.strokes.first()
                {
                    let inset = match stroke.align {
                        StrokeAlign::Inside => stroke.width,
                        StrokeAlign::Center => stroke.width / 2.0,
                        StrokeAlign::Outside => 0.0,
                    };
                    for side in &mut padding {
                        *side += inset;
                    }
                }
                (
                    Parent::Flex {
                        row,
                        align: auto_layout.counter_align,
                        child_layout: auto_layout.child_layout,
                    },
                    Layout::Flex(FlexLayout {
                        row,
                        reverse: auto_layout.flow_reverse,
                        wrap: auto_layout.wrap,
                        gap: if auto_layout.primary_align == PrimaryAlign::SpaceBetween {
                            0.0
                        } else {
                            auto_layout.spacing.max(0.0)
                        },
                        line_gap: if auto_layout.wrap {
                            auto_layout.counter_spacing.max(0.0)
                        } else {
                            0.0
                        },
                        padding,
                        justify: auto_layout.primary_align,
                        align: auto_layout.counter_align,
                        content_between: auto_layout.wrap && auto_layout.counter_auto_spacing,
                        min: auto_layout.min_size,
                        max: auto_layout.max_size,
                    }),
                )
            }
            None => (Parent::Free, Layout::Free),
        };
        // A border takes layout space the canvas's stroke does not.
        let mut short_padding = false;
        if let Layout::Flex(FlexLayout { padding, .. }) | Layout::Grid(GridSpec { padding, .. }) =
            &mut layout
        {
            for (side, border) in padding
                .iter_mut()
                .zip([border_top, border_right, border_bottom, border_left])
            {
                short_padding |= *side < border;
                *side = (*side - border).max(0.0);
            }
        }
        code.layout = layout;
        let (origin, _) = self.node_box(node, node.id);
        // Absolutely positioned children are placed inside the border.
        let child_place = Place {
            parent,
            parent_size: [
                size[0] - border_left - border_right,
                size[1] - border_top - border_bottom,
            ],
            parent_origin: [origin[0] + border_left, origin[1] + border_top],
        };
        let child_context = Context {
            inside_button: context.inside_button || clickable,
            root_button: false,
            ..context
        };
        for child in children {
            if lookup(self.doc, child, context.source).is_some_and(|child| child.is_mask) {
                continue;
            }
            if let Some(child) = self.node(child, child_context, &child_place) {
                code.positioned_children |= matches!(child.position, Position::Absolute { .. });
                code.children.push(child);
            }
        }
        if short_padding
            && code
                .children
                .iter()
                .any(|child| child.position == Position::Flow)
        {
            self.approximate(
                node.id,
                "on React Native, the stroke is a border wider than the padding, so the children sit further in than on the canvas",
            );
        }
        if self.target == Target::Native
            && let Layout::Grid(grid) = &code.layout
        {
            let grid = grid.clone();
            self.grid_rows(code, &grid);
        }
    }

    /// React Native has no grid: the grid becomes a column of rows, one per
    /// row track, and each row holding a child gets a box per column track,
    /// sized as the track sizes it, with the cell's child aligned in it. So
    /// cells line up across rows, and empty cells and rows keep their space.
    /// Cells are the engine's, auto-placed children included.
    fn grid_rows(&mut self, code: &mut CodeNode, grid: &GridSpec) {
        let placed: BTreeMap<NodeId, GridCell> = grid_cells(&self.doc.scene, code.id)
            .into_iter()
            .collect();
        let mut cells: BTreeMap<(u16, u16), Vec<CodeNode>> = BTreeMap::new();
        let mut positioned = Vec::new();
        let mut approximated = false;
        for mut child in std::mem::take(&mut code.children) {
            if matches!(child.position, Position::Absolute { .. }) {
                positioned.push(child);
                continue;
            }
            let cell = placed.get(&child.id).copied().or(child.grid_cell.take());
            approximated |= cell.is_none();
            let cell = cell.unwrap_or_default();
            approximated |= cell.column_span > 1 || cell.row_span > 1;
            child.grid_cell = Some(cell);
            cells.entry((cell.row, cell.column)).or_default().push(child);
        }
        let flex = |row: bool, gap: f64, padding: [f64; 4], justify, align| {
            Layout::Flex(FlexLayout {
                row,
                reverse: false,
                wrap: false,
                gap,
                line_gap: 0.0,
                padding,
                justify,
                align,
                content_between: false,
                min: [None, None],
                max: [None, None],
            })
        };
        let track = |track: Option<&GridTrack>| match track {
            Some(GridTrack::Fixed { size }) => (Size::Px(round(*size)), 0.0),
            Some(GridTrack::Flex { fr }) => (Size::Fill, *fr),
            Some(GridTrack::Hug) | None => (Size::Hug, 0.0),
        };
        let (id, name) = (code.id, code.name.clone());
        let synthesized = |name: String| CodeNode {
            synthesized: true,
            ..CodeNode::new(id, &name)
        };
        let extent = |tracks: usize, used: Option<u16>| {
            used.map_or(0, |used| usize::from(used) + 1).max(tracks)
        };
        let rows = extent(grid.rows.len(), cells.keys().map(|(row, _)| *row).max());
        let columns = extent(grid.columns.len(), cells.keys().map(|(_, column)| *column).max());
        let occupied: BTreeSet<u16> = cells.keys().map(|(row, _)| *row).collect();
        for row in 0..rows {
            let Ok(row_track) = u16::try_from(row) else {
                break;
            };
            let mut line = synthesized(format!("{name} row {}", row + 1));
            line.layout = flex(
                true,
                grid.column_gap,
                [0.0; 4],
                PrimaryAlign::Start,
                CounterAlign::Stretch,
            );
            let (height, grow) = track(grid.rows.get(row));
            line.size = [Size::Fill, height];
            line.flex = Some(FlexItem {
                grow,
                row: false,
                align_self: None,
            });
            if occupied.contains(&row_track) {
                for column in 0..columns {
                    let Ok(column_track) = u16::try_from(column) else {
                        break;
                    };
                    let column_size = grid.columns.get(column);
                    // An auto column is as wide as each row's own child.
                    approximated |= !matches!(
                        column_size,
                        Some(GridTrack::Fixed { .. } | GridTrack::Flex { .. })
                    ) && occupied.len() > 1;
                    let (width, grow) = track(column_size);
                    let mut cell = synthesized(format!("{name} cell {}, {}", row + 1, column + 1));
                    cell.size = [width, Size::Fill];
                    cell.flex = Some(FlexItem {
                        grow,
                        row: true,
                        align_self: None,
                    });
                    let children = cells.remove(&(row_track, column_track)).unwrap_or_default();
                    approximated |= children.len() > 1;
                    let mut alignment = (GridAlign::Start, GridAlign::Start);
                    for mut child in children {
                        if let Some(placed) = child.grid_cell.take() {
                            alignment = (placed.horizontal, placed.vertical);
                        }
                        child.flex = Some(FlexItem {
                            grow: if child.size[1] == Size::Fill { 1.0 } else { 0.0 },
                            row: false,
                            align_self: (child.size[0] == Size::Fill)
                                .then_some(CounterAlign::Stretch),
                        });
                        cell.children.push(child);
                    }
                    let (horizontal, vertical) = alignment;
                    cell.layout = flex(
                        false,
                        0.0,
                        [0.0; 4],
                        match vertical {
                            GridAlign::Start => PrimaryAlign::Start,
                            GridAlign::Center => PrimaryAlign::Center,
                            GridAlign::End => PrimaryAlign::End,
                        },
                        match horizontal {
                            GridAlign::Start => CounterAlign::Start,
                            GridAlign::Center => CounterAlign::Center,
                            GridAlign::End => CounterAlign::End,
                        },
                    );
                    line.children.push(cell);
                }
            }
            code.children.push(line);
        }
        code.children.extend(positioned);
        code.layout = flex(
            false,
            grid.row_gap,
            grid.padding,
            PrimaryAlign::Start,
            CounterAlign::Stretch,
        );
        if approximated {
            self.approximate(
                code.id,
                "on React Native, a grid is drawn as rows of boxes, which lose spans, auto-sized columns over several rows and children that share a cell",
            );
        }
    }

    fn vector(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        vector: &VectorNode,
        origin: [f64; 2],
        size: [f64; 2],
    ) {
        if vector.path.is_rect() {
            if self.box_paint(code, node, &vector.fills, size).is_err() {
                self.raster(code, node.id, size, "A fill CSS cannot draw");
                return;
            }
            // A rectangle has no children for its border to push in.
            self.box_strokes(code, node, &vector.strokes);
            self.radius(
                code,
                node,
                vector.corner_radius,
                vector.corner_radii,
                vector.corner_smoothing,
            );
            self.effects(code, node, ShadowTarget::Box);
            return;
        }
        let d = vector.path.to_svg_d();
        let even_odd = vector.path.fill_rule == FillRule::EvenOdd;
        let paint = |this: &Self, property: BoundProp, color: Color| match node
            .bindings
            .get(&property)
            .map(|variable| this.token_value(*variable, TokenGroup::Color))
        {
            Some(value) if value != Value::Literal(String::new()) => value,
            _ => Value::Literal(css_color(color)),
        };
        let mut fills = Vec::new();
        for (index, fill) in vector.fills.iter().enumerate() {
            let Fill::Solid { color, blend } = fill else {
                self.raster(
                    code,
                    node.id,
                    size,
                    "A vector filled with a gradient, image or pattern",
                );
                return;
            };
            if *blend != BlendMode::Normal {
                self.approximate(node.id, "a per-paint blend mode draws as normal");
            }
            fills.push(paint(
                self,
                BoundProp::FillColor {
                    index: index as u16,
                },
                *color,
            ));
        }
        let mut strokes = Vec::new();
        for (index, stroke) in vector.strokes.iter().enumerate() {
            let Fill::Solid { color, .. } = &stroke.paint else {
                self.raster(
                    code,
                    node.id,
                    size,
                    "A vector stroked with a gradient or image",
                );
                return;
            };
            if stroke.align != StrokeAlign::Center {
                self.approximate(
                    node.id,
                    "an inside or outside stroke on a vector is drawn centered",
                );
            }
            strokes.push(paint(
                self,
                BoundProp::StrokeColor {
                    index: index as u16,
                },
                *color,
            ));
        }
        // One paint for every path becomes the element's text color, so a
        // variant or a pseudo-class changes it like any other class.
        let shared = fills
            .first()
            .or(strokes.first())
            .filter(|first| fills.iter().chain(&strokes).all(|paint| paint == *first))
            .cloned();
        let color = |paint: &Value| match &shared {
            Some(_) => "currentColor".to_owned(),
            None => self.css_value(paint),
        };
        let mut paths: Vec<SvgPath> = fills
            .iter()
            .map(|fill| SvgPath {
                d: d.clone(),
                fill: Some(color(fill)),
                even_odd,
                stroke: None,
            })
            .collect();
        for (stroke, paint) in vector.strokes.iter().zip(&strokes) {
            paths.push(SvgPath {
                d: d.clone(),
                fill: None,
                even_odd,
                stroke: Some(SvgStroke {
                    color: color(paint),
                    width: stroke.width,
                    cap: match stroke.cap {
                        StrokeCap::Butt => "butt",
                        StrokeCap::Round => "round",
                        StrokeCap::Square => "square",
                    },
                    join: match stroke.join {
                        StrokeJoin::Miter => "miter",
                        StrokeJoin::Round => "round",
                        StrokeJoin::Bevel => "bevel",
                    },
                    dash: stroke.dash.clone(),
                }),
            });
        }
        code.element = Element::Svg {
            view_box: [
                round(origin[0]),
                round(origin[1]),
                round(size[0]),
                round(size[1]),
            ],
            paths,
        };
        if let Some(shared) = shared {
            code.declare(Property::Color, shared);
        }
        code.literal(Property::Overflow, "visible");
        self.effects(code, node, ShadowTarget::Filter);
    }

    fn text(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        text: &TextNode,
        prop: Option<String>,
        context: Context<'_>,
    ) {
        let displayed = match context.source {
            Source::Scene => displayed_text_node(
                &self.doc.scene,
                &self.doc.variables,
                &self.doc.active_modes,
                node.id,
            ),
            Source::Expansion { .. } => {
                let mut clone = node.clone();
                if let Some(variable) = node.bindings.get(&BoundProp::TextContent)
                    && let Some(value) = self.resolve(*variable, node.id)
                    && let NodeData::Text(text) = &mut clone.data
                {
                    match value {
                        ResolvedVarValue::String { value } | ResolvedVarValue::Enum { value } => {
                            text.content = value
                        }
                        ResolvedVarValue::Float { value } => text.content = number(value),
                        ResolvedVarValue::Boolean { value } => text.content = value.to_string(),
                        _ => {}
                    }
                }
                apply_text_tokens(
                    &mut clone,
                    &self.doc.variables,
                    &self.doc.scene,
                    node.id,
                    &self.doc.active_modes,
                );
                Some(clone)
            }
        }
        .unwrap_or_else(|| node.clone());
        let NodeData::Text(shown) = &displayed.data else {
            return;
        };

        let style = &text.style;
        let typography = node
            .bindings
            .get(&BoundProp::TextStyle)
            .and_then(|variable| {
                self.theme
                    .token(*variable)
                    .filter(|token| token.group == TokenGroup::Typography)
                    .map(|token| token.name.clone())
            });
        match &typography {
            Some(token) => {
                code.declare(Property::FontFamily, Value::Token(token.clone()));
                code.declare(Property::FontSize, Value::Token(token.clone()));
            }
            None => {
                code.literal(Property::FontFamily, style.font_family.clone());
                code.literal(Property::FontSize, px(style.size_px));
                code.literal(Property::FontWeight, style.weight.to_string());
                code.literal(Property::LineHeight, line_height(style));
                if style.letter_spacing != 0.0 {
                    code.literal(Property::LetterSpacing, px(style.letter_spacing));
                }
            }
        }
        match node.bindings.get(&BoundProp::FillColor { index: 0 }) {
            Some(variable) => code.declare(
                Property::Color,
                self.token_value(*variable, TokenGroup::Color),
            ),
            None => code.literal(Property::Color, css_color(style.color)),
        }
        text_decorations(code, style);
        if !style.font_variations.is_empty() {
            code.literal(
                Property::FontVariationSettings,
                style
                    .font_variations
                    .iter()
                    .map(|variation| {
                        format!(
                            "'{}' {}",
                            variation.axis,
                            number(f64::from(variation.value))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        match text.align {
            // Browsers center the text of a `<button>`. It shows only where
            // the box can be wider than its text.
            TextAlign::Left
                if self.target == Target::Web
                    && (context.inside_button || code.button)
                    && text.auto_resize != TextAutoResize::WidthAndHeight =>
            {
                code.literal(Property::TextAlign, "left");
            }
            TextAlign::Left => {}
            TextAlign::Center => code.literal(Property::TextAlign, "center"),
            TextAlign::Right => code.literal(Property::TextAlign, "right"),
            TextAlign::Justify => code.literal(Property::TextAlign, "justify"),
        }
        let multiline = shown.content.contains('\n');
        match (text.auto_resize, multiline) {
            (TextAutoResize::WidthAndHeight, false) => code.literal(Property::WhiteSpace, "nowrap"),
            (TextAutoResize::WidthAndHeight, true) => code.literal(Property::WhiteSpace, "pre"),
            (_, true) => code.literal(Property::WhiteSpace, "pre-wrap"),
            _ => {}
        }
        let line = style.size_px
            * if style.line_height > 0.0 {
                style.line_height
            } else {
                1.2
            };
        match (text.truncate, text.max_lines) {
            (true, None | Some(1))
                if text.auto_resize != TextAutoResize::None || text.local_size[1] < 2.0 * line =>
            {
                code.literal(Property::LineClamp, "truncate")
            }
            (true, None) if line > 0.0 => code.literal(
                Property::LineClamp,
                ((text.local_size[1] / line).floor().clamp(1.0, 1000.0) as u32).to_string(),
            ),
            (true, None) => code.literal(Property::LineClamp, "truncate"),
            (_, Some(lines)) => code.literal(Property::LineClamp, lines.to_string()),
            (false, None) => {}
        }
        if text.auto_resize == TextAutoResize::None && text.vertical_align != VAlign::Top {
            code.layout = Layout::Flex(FlexLayout {
                row: false,
                reverse: false,
                wrap: false,
                gap: 0.0,
                line_gap: 0.0,
                padding: [0.0; 4],
                justify: if text.vertical_align == VAlign::Center {
                    PrimaryAlign::Center
                } else {
                    PrimaryAlign::End
                },
                align: CounterAlign::Stretch,
                content_between: false,
                min: [None, None],
                max: [None, None],
            });
        }
        if text.paragraph_spacing != 0.0 || text.paragraph_indent != 0.0 {
            self.approximate(node.id, "paragraph spacing and indent are not drawn");
        }
        self.effects(code, node, ShadowTarget::Text);
        code.element = Element::Text(TextContent {
            prop,
            runs: self.runs(node.id, shown, style),
        });
    }

    fn runs(&mut self, id: NodeId, text: &TextNode, base: &TextStyle) -> Vec<TextRun> {
        let content = &text.content;
        let plain = |text: &str| TextRun {
            text: text.to_owned(),
            declarations: Vec::new(),
        };
        if text.style_runs.is_empty() {
            return vec![plain(content)];
        }
        let mut runs = Vec::new();
        let mut cursor = 0;
        let mut style_runs = text.style_runs.clone();
        style_runs.sort_by_key(|run| run.start);
        for run in &style_runs {
            let (Some(before), Some(inside)) = (
                content.get(cursor..run.start),
                content.get(run.start..run.end),
            ) else {
                self.approximate(
                    id,
                    "rich text runs that split a character are drawn in the base style",
                );
                return vec![plain(content)];
            };
            if !before.is_empty() {
                runs.push(plain(before));
            }
            let mut span = CodeNode::new(id, "");
            if run.style.font_family != base.font_family {
                span.literal(Property::FontFamily, run.style.font_family.clone());
            }
            if run.style.size_px != base.size_px {
                span.literal(Property::FontSize, px(run.style.size_px));
            }
            if run.style.weight != base.weight {
                span.literal(Property::FontWeight, run.style.weight.to_string());
            }
            if run.style.line_height != base.line_height
                || run.style.line_height_auto_percent != base.line_height_auto_percent
            {
                span.literal(Property::LineHeight, line_height(&run.style));
            }
            if run.style.letter_spacing != base.letter_spacing {
                span.literal(Property::LetterSpacing, px(run.style.letter_spacing));
            }
            if run.style.color != base.color {
                span.literal(Property::Color, css_color(run.style.color));
            }
            text_decorations(&mut span, &run.style);
            runs.push(TextRun {
                text: inside.to_owned(),
                declarations: span.declarations,
            });
            cursor = run.end;
        }
        match content.get(cursor..) {
            Some(rest) if !rest.is_empty() => runs.push(plain(rest)),
            _ => {}
        }
        runs
    }

    fn instance(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        instance: &InstanceNode,
        context: Context<'_>,
    ) {
        let Some(index) = self.by_component.get(&instance.component).copied() else {
            self.approximate(
                node.id,
                "an instance of a component the project does not define draws nothing",
            );
            return;
        };
        let resolved = resolved_component(&self.doc.components, instance);
        let entry = &self.entries[index];
        let member = resolved
            .and_then(|resolved| {
                entry
                    .members
                    .iter()
                    .position(|member| *member == resolved.resolved_component)
            })
            .unwrap_or(entry.default_member);
        let mut props = entry.variant_props(member);
        let mut swaps: Vec<(String, ComponentId)> = Vec::new();
        for (prop_id, value) in &instance.prop_values {
            let Some(PropRef::Prop(prop)) = entry.prop_ids.get(prop_id) else {
                continue;
            };
            let prop = &entry.props[*prop];
            match (&prop.kind, self.concrete(value)) {
                (
                    PropKind::Text(default),
                    Some(ResolvedVarValue::String { value } | ResolvedVarValue::Enum { value }),
                ) => {
                    if value != *default {
                        if value.is_empty() {
                            self.findings.push(Finding::new(
                                Some(node.id),
                                TEXT_EMPTY,
                                format!(
                                    "{} of this {} is empty, so a box sized by that text collapses. Give it a text, or hide the layer with a `visible` override",
                                    prop.name, entry.name
                                ),
                            ));
                        }
                        set_prop(&mut props, &prop.name, PropValue::Text(value));
                    }
                }
                (PropKind::Bool(default), Some(ResolvedVarValue::Boolean { value })) => {
                    if value != *default {
                        set_prop(&mut props, &prop.name, PropValue::Bool(value));
                    }
                }
                (PropKind::Slot, Some(ResolvedVarValue::String { value })) => {
                    if let Ok(component) = ComponentId::from_str(&value) {
                        swaps.push((prop.name.clone(), component));
                    }
                }
                _ => {}
            }
        }
        let mut inline = false;
        let master_root = self
            .doc
            .components
            .def(entry.members[member])
            .and_then(|def| self.doc.scene.get(def.root));
        for override_ in &instance.overrides {
            let target = override_.target_path.last();
            let wiring = target.and_then(|target| entry.wiring.get(target));
            if let Some(color) = one_color(&override_.value) {
                match target {
                    // The instance's own classes land on the component's root.
                    None => {
                        if let Some(property) = master_root.and_then(repaint) {
                            code.declare(property, Value::Literal(css_color(color)));
                            continue;
                        }
                    }
                    Some(target) => {
                        if let Some(prop) = wiring.and_then(|wiring| wiring.class.as_ref())
                            && let Some(class) = repaint_class(self.doc, *target, color)
                        {
                            set_prop(&mut props, prop, PropValue::Text(class));
                            continue;
                        }
                    }
                }
            }
            match (&override_.value, wiring) {
                (
                    OverrideValue::Text { value },
                    Some(Wiring {
                        text: Some(prop), ..
                    }),
                ) if override_.target_prop == BoundProp::TextContent => {
                    set_prop(&mut props, prop, PropValue::Text(value.clone()));
                }
                (
                    OverrideValue::Visible { value },
                    Some(Wiring {
                        visible: Some(prop),
                        ..
                    }),
                ) => {
                    set_prop(&mut props, prop, PropValue::Bool(*value));
                }
                (
                    OverrideValue::SwapInstance { component },
                    Some(Wiring {
                        slot: Some(Slot::Replace(prop)),
                        ..
                    }),
                ) => {
                    swaps.push((prop.clone(), *component));
                }
                _ => inline = true,
            }
        }
        // The slots of this member, with the color each gives its icon.
        let slots: Vec<(String, Color)> = self
            .doc
            .components
            .def(entry.members[member])
            .into_iter()
            .flat_map(|def| self.doc.scene.descendants_of(def.root))
            .filter_map(|id| match &entry.wiring.get(&id)?.slot {
                Some(Slot::Replace(prop)) => Some((prop.clone(), slot_color(self.doc, id)?)),
                _ => None,
            })
            .collect();
        let interactive = entry.interactive;
        let component_name = entry.name.clone();
        let root_size = self
            .doc
            .components
            .def(entry.members[member])
            .and_then(|def| {
                self.doc
                    .scene
                    .get(def.root)
                    .map(|root| self.node_box(root, def.root).1)
            });

        if inline {
            self.findings.push(Finding::new(
                Some(node.id),
                INSTANCE_INLINED,
                format!(
                    "This instance of {component_name} overrides layers no component property exposes, so it is written out in place"
                ),
            ));
            self.inline_instance(code, node, instance, context);
            return;
        }
        for (prop, component) in swaps {
            match self.by_component.get(&component) {
                Some(other) => {
                    let entry = &self.entries[*other];
                    let member = entry
                        .members
                        .iter()
                        .position(|member| *member == component)
                        .unwrap_or(entry.default_member);
                    let mut filled = entry.variant_props(member);
                    if let Some((_, color)) = slots.iter().find(|(slot, _)| *slot == prop)
                        && let Some(layer) = sole_vector(self.doc, component)
                        && let Some(class_prop) =
                            entry.wiring.get(&layer).and_then(|wiring| wiring.class.as_ref())
                        && let Some(class) = repaint_class(self.doc, layer, *color)
                    {
                        set_prop(&mut filled, class_prop, PropValue::Text(class));
                    }
                    let slot = InstanceUse {
                        component: *other,
                        props: filled,
                    };
                    set_prop(&mut props, &prop, PropValue::Slot(Box::new(slot)));
                }
                None => self.approximate(
                    node.id,
                    "an instance swap to a component the project does not define is left out",
                ),
            }
        }
        if let Some(root_size) = root_size {
            for axis in 0..2 {
                if code.size[axis] == Size::Auto
                    && (instance.local_size[axis] - root_size[axis]).abs() > 0.01
                {
                    code.size[axis] = Size::Px(round(instance.local_size[axis]));
                }
            }
        }
        code.element = Element::Instance(InstanceUse {
            component: index,
            props,
        });
        self.effects(code, node, ShadowTarget::Box);
        self.reactions(code, node);
        if code.action.is_some() && !interactive {
            self.findings.push(Finding::new(
                Some(node.id),
                INTERACTION_UNSUPPORTED,
                format!("{component_name} is not a button, so this click target cannot be reached with the keyboard"),
            ));
        }
        if interactive && context.inside_button {
            self.findings.push(Finding::new(
                Some(node.id),
                INTERACTION_UNSUPPORTED,
                format!("{component_name} is a button inside another button, which browsers and screen readers do not support"),
            ));
        }
    }

    fn inline_instance(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        instance: &InstanceNode,
        context: Context<'_>,
    ) {
        let expansion = expand_instance(&self.doc.scene, &self.doc.components, instance);
        let Some(root) = resolved_component(&self.doc.components, instance)
            .map(|resolved| resolved.resolved_root)
        else {
            return;
        };
        let clones: BTreeMap<NodeId, CanvasNode> = expansion
            .into_iter()
            .map(|expanded| {
                (
                    expanded.def_path.last().copied().unwrap_or(root),
                    expanded.node,
                )
            })
            .collect();
        let inner = Context {
            source: Source::Expansion {
                clones: &clones,
                instance: node.id,
            },
            wiring: None,
            inside_button: context.inside_button,
            root_button: false,
        };
        let first_link = self.links.len();
        let Some(mut expanded) = self.node(root, inner, &Place::root()) else {
            return;
        };
        // The element carries the instance's id, so the root's links name it.
        for link in self.links.iter_mut().skip(first_link) {
            if link.0 == expanded.id {
                link.0 = node.id;
            }
        }
        expanded.id = node.id;
        expanded.hidden = code.hidden;
        expanded.visible_prop = code.visible_prop.clone();
        expanded.slot = code.slot.clone();
        expanded.position = code.position.clone();
        expanded.flex = code.flex.clone();
        expanded.grid_cell = code.grid_cell;
        for axis in 0..2 {
            if code.size[axis] == Size::Fill || matches!(code.size[axis], Size::Css(_)) {
                expanded.size[axis] = code.size[axis].clone();
            }
        }
        for declaration in &code.declarations {
            expanded.declare(declaration.property, declaration.value.clone());
        }
        *code = expanded;
    }

    fn reactions(&mut self, code: &mut CodeNode, node: &CanvasNode) {
        for reaction in &node.reactions {
            let click = matches!(reaction.trigger, Trigger::Click);
            for action in reaction.actions() {
                match (click, action) {
                    (true, DesignAction::Navigate { to }) => {
                        match self.screens.iter().find(|screen| screen.frame == *to) {
                            Some(screen) => {
                                code.action = Some(NodeAction::Navigate(screen.route.clone()));
                                let link = (code.id, screen.route.clone());
                                // The flow tests are named by node and route,
                                // and Playwright refuses two tests of one name.
                                if !self.links.contains(&link) {
                                    self.links.push(link);
                                }
                            }
                            None => self.findings.push(Finding::new(
                                Some(node.id),
                                INTERACTION_UNSUPPORTED,
                                "Navigates to a frame that is not a screen; the click does nothing",
                            )),
                        }
                    }
                    (false, DesignAction::UpdateVariant { .. })
                        if matches!(reaction.trigger, Trigger::WhileHovering | Trigger::WhilePressing) => {}
                    _ => self.findings.push(Finding::new(
                        Some(node.id),
                        INTERACTION_UNSUPPORTED,
                        "Only clicks that navigate between screens are generated; this reaction does nothing",
                    )),
                }
            }
        }
    }

    /// Fills of a box (frame or rectangle) as background declarations.
    /// `Err` when a fill has no CSS form.
    fn box_paint(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        fills: &[Fill],
        size: [f64; 2],
    ) -> Result<(), ()> {
        enum Layer {
            /// The class value and the color the design stores.
            Color(Value, Color),
            Image(String),
            Asset(BackgroundImage),
        }
        let mut layers = Vec::new();
        let mut inexpressible = false;
        for (index, fill) in fills.iter().enumerate() {
            let bound = node.bindings.get(&BoundProp::FillColor {
                index: index as u16,
            });
            match fill {
                Fill::Solid { color, blend } => {
                    if color.a == 0 && bound.is_none() {
                        continue;
                    }
                    if *blend != BlendMode::Normal {
                        self.approximate(node.id, "a per-paint blend mode draws as normal");
                    }
                    layers.push(Layer::Color(
                        match bound {
                            Some(variable) => self.token_value(*variable, TokenGroup::Color),
                            None => Value::Literal(css_color(*color)),
                        },
                        *color,
                    ));
                }
                Fill::Gradient { gradient, .. } => match gradient_css(gradient, size) {
                    Some(css) => layers.push(Layer::Image(css)),
                    None => inexpressible = true,
                },
                Fill::Image {
                    asset,
                    mode,
                    opacity,
                    crop,
                    rotation,
                    adjust,
                    ..
                } => {
                    if *opacity < 1.0
                        || crop.is_some()
                        || rotation.is_some()
                        || !adjust.is_default()
                    {
                        self.approximate(
                            node.id,
                            "image fill opacity, crop, rotation and adjustments are not drawn",
                        );
                    }
                    if let Some(import) = self.asset(*asset, node.id) {
                        let (size, repeat) = match mode {
                            ImageFitMode::Fill => ("cover", false),
                            ImageFitMode::Fit => ("contain", false),
                            ImageFitMode::Stretch => ("100% 100%", false),
                            ImageFitMode::Tile => ("auto", true),
                        };
                        layers.push(Layer::Asset(BackgroundImage {
                            import,
                            size,
                            repeat,
                        }));
                    }
                }
                Fill::Video { .. } | Fill::Pattern { .. } | Fill::Shader { .. } => {
                    inexpressible = true
                }
            }
        }
        if inexpressible {
            return Err(());
        }
        if let Some(position) = layers
            .iter()
            .rposition(|layer| matches!(layer, Layer::Asset(_)))
        {
            if layers.len() > 2 || (layers.len() == 2 && !matches!(layers[0], Layer::Color(..))) {
                self.approximate(
                    node.id,
                    "only an image and the color under it are drawn of this fill stack",
                );
            }
            if let Some(Layer::Color(color, _)) = layers.first() {
                code.declare(Property::BackgroundColor, color.clone());
            }
            if let Layer::Asset(image) = layers.swap_remove(position) {
                code.background_image = Some(image);
            }
            return Ok(());
        }
        match layers.as_slice() {
            [] => {}
            [Layer::Color(color, _)] => code.declare(Property::BackgroundColor, color.clone()),
            // NativeWind maps no background image; React Native draws
            // gradients over the background color from their CSS text.
            layers if self.target == Target::Native => {
                let (bottom, above) = match layers {
                    [Layer::Color(color, _), above @ ..] => (Some(color), above),
                    _ => (None, layers),
                };
                if let Some(color) = bottom {
                    code.declare(Property::BackgroundColor, color.clone());
                }
                let mut images = Vec::new();
                for layer in above.iter().rev() {
                    match layer {
                        Layer::Color(Value::Literal(css), _)
                            if !css.is_empty() && !css.starts_with("var(") =>
                        {
                            images.push(format!("linear-gradient({css}, {css})"));
                        }
                        Layer::Color(_, color) => {
                            self.approximate(
                                node.id,
                                "on React Native, a fill bound to a variable over another fill draws the color the design stores",
                            );
                            let css = css_color(*color);
                            images.push(format!("linear-gradient({css}, {css})"));
                        }
                        Layer::Image(css) => images.push(css.clone()),
                        Layer::Asset(_) => {}
                    }
                }
                if !images.is_empty() {
                    code.style.insert("backgroundImage", images.join(", "));
                }
            }
            [Layer::Image(css)] => code.literal(Property::BackgroundImage, css.clone()),
            layers => {
                let css: Vec<String> = layers
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(index, layer)| match layer {
                        Layer::Color(value, _) if index == 0 => self.css_value(value),
                        Layer::Color(value, _) => {
                            let color = self.css_value(value);
                            format!("linear-gradient({color}, {color})")
                        }
                        Layer::Image(css) => css.clone(),
                        Layer::Asset(_) => String::new(),
                    })
                    .collect();
                code.literal(Property::Background, css.join(", "));
            }
        }
        Ok(())
    }

    /// Strokes of a box as inset and outset rings, so they take no layout
    /// space, as on the canvas. A device draws no ring (NativeWind maps one
    /// shadow and never `inset`), so React Native gets a border, see
    /// [`Self::border`]. Returns the border widths: top, right, bottom, left.
    fn box_strokes(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        strokes: &[Stroke],
    ) -> [f64; 4] {
        if self.target == Target::Native {
            return self.border(code, node, strokes);
        }
        let mut rings = Vec::new();
        for (index, stroke) in strokes.iter().enumerate().rev() {
            let Fill::Solid { color, .. } = &stroke.paint else {
                self.approximate(node.id, "a gradient or image stroke is left out");
                continue;
            };
            if !stroke.dash.is_empty() {
                self.approximate(node.id, "a dashed stroke is drawn solid");
            }
            let color = match node.bindings.get(&BoundProp::StrokeColor {
                index: index as u16,
            }) {
                Some(variable) => self
                    .css_variable(*variable)
                    .unwrap_or_else(|| css_color(*color)),
                None => css_color(*color),
            };
            let width = match node.bindings.get(&BoundProp::StrokeWidth {
                index: index as u16,
            }) {
                Some(variable) => self
                    .css_variable(*variable)
                    .unwrap_or_else(|| px(stroke.width)),
                None => px(stroke.width),
            };
            if let Some([top, right, bottom, left]) = stroke.per_side {
                if stroke.align != StrokeAlign::Inside {
                    self.approximate(node.id, "per-side strokes are drawn inside");
                }
                for (offset, side) in [
                    (format!("0 {}", px(top)), top),
                    (format!("{} 0", px(-right)), right),
                    (format!("0 {}", px(-bottom)), bottom),
                    (format!("{} 0", px(left)), left),
                ] {
                    if side > 0.0 {
                        rings.push(format!("inset {offset} 0 0 {color}"));
                    }
                }
                continue;
            }
            match stroke.align {
                StrokeAlign::Inside => rings.push(format!("inset 0 0 0 {width} {color}")),
                StrokeAlign::Outside => rings.push(format!("0 0 0 {width} {color}")),
                StrokeAlign::Center => {
                    let half = if width.starts_with("var(") {
                        format!("calc({width}/2)")
                    } else {
                        px(stroke.width / 2.0)
                    };
                    rings.push(format!("inset 0 0 0 {half} {color}"));
                    rings.push(format!("0 0 0 {half} {color}"));
                }
            }
        }
        if !rings.is_empty() {
            code.literal(Property::BoxShadow, rings.join(", "));
        }
        [0.0; 4]
    }

    /// The top solid stroke as a React Native border, whose classes resolve a
    /// bound color per mode as the web's ring does. A border takes layout
    /// space, so the caller takes the returned widths off the padding.
    fn border(&mut self, code: &mut CodeNode, node: &CanvasNode, strokes: &[Stroke]) -> [f64; 4] {
        let solid: Vec<(usize, &Stroke, Color)> = strokes
            .iter()
            .enumerate()
            .filter_map(|(index, stroke)| match &stroke.paint {
                Fill::Solid { color, .. } => Some((index, stroke, *color)),
                _ => None,
            })
            .collect();
        if solid.len() < strokes.len() {
            self.approximate(node.id, "a gradient or image stroke is left out");
        }
        let Some(&(index, stroke, color)) = solid.last() else {
            return [0.0; 4];
        };
        if solid.len() > 1 {
            self.approximate(
                node.id,
                "on React Native, only the top stroke is drawn, as a border",
            );
        }
        if !stroke.dash.is_empty() {
            self.approximate(node.id, "a dashed stroke is drawn solid");
        }
        let index = index as u16;
        let bound = |this: &Self, property: BoundProp, group: TokenGroup| {
            node.bindings
                .get(&property)
                .map(|variable| this.token_value(*variable, group))
                .filter(|value| *value != Value::Literal(String::new()))
        };
        let widths = match stroke.per_side {
            Some(sides) => {
                if stroke.align != StrokeAlign::Inside {
                    self.approximate(node.id, "per-side strokes are drawn inside");
                }
                for (property, width) in [
                    Property::BorderTopWidth,
                    Property::BorderRightWidth,
                    Property::BorderBottomWidth,
                    Property::BorderLeftWidth,
                ]
                .into_iter()
                .zip(sides)
                {
                    if width > 0.0 {
                        code.literal(property, px(width));
                    }
                }
                sides.map(|width| width.max(0.0))
            }
            None => {
                if stroke.align != StrokeAlign::Inside {
                    self.approximate(
                        node.id,
                        "on React Native, a centered or outside stroke is drawn inside the box, as a border",
                    );
                }
                if stroke.width > 0.0 {
                    let width = bound(self, BoundProp::StrokeWidth { index }, TokenGroup::BorderWidth)
                        .unwrap_or_else(|| Value::Literal(px(stroke.width)));
                    code.declare(Property::BorderWidth, width);
                }
                // shortcut: the padding gives up the width the canvas shows, so
                // a width variable that changes by mode moves the children in
                // its other modes; take the width per mode when a design needs it.
                [stroke.width.max(0.0); 4]
            }
        };
        if widths.iter().any(|width| *width > 0.0) {
            let color = bound(self, BoundProp::StrokeColor { index }, TokenGroup::Color)
                .unwrap_or_else(|| Value::Literal(css_color(color)));
            code.declare(Property::BorderColor, color);
        }
        widths
    }

    fn effects(&mut self, code: &mut CodeNode, node: &CanvasNode, target: ShadowTarget) {
        let mut inner = Vec::new();
        let mut drop = Vec::new();
        let mut spread = false;
        for shadow in &node.effects {
            let color = css_color(shadow.color);
            let [x, y] = shadow.offset;
            match (shadow.kind, target) {
                (ShadowKind::Inner, ShadowTarget::Box) => inner.push(format!(
                    "inset {} {} {} {} {color}",
                    px(x),
                    px(y),
                    px(shadow.blur),
                    px(shadow.spread)
                )),
                (ShadowKind::Drop, ShadowTarget::Box) => {
                    spread |= shadow.spread != 0.0;
                    drop.push(format!(
                        "{} {} {} {} {color}",
                        px(x),
                        px(y),
                        px(shadow.blur),
                        px(shadow.spread)
                    ))
                }
                (ShadowKind::Drop, ShadowTarget::Text | ShadowTarget::Filter) => {
                    if shadow.spread != 0.0 {
                        self.approximate(node.id, "shadow spread on text and vectors is not drawn");
                    }
                    drop.push(format!("{} {} {} {color}", px(x), px(y), px(shadow.blur)));
                }
                (ShadowKind::Inner, _) => {
                    self.approximate(node.id, "inner shadows on text and vectors are not drawn")
                }
            }
        }
        match target {
            ShadowTarget::Box => {
                let mut shadows: Vec<String> = code
                    .declarations
                    .iter()
                    .find(|declaration| declaration.property == Property::BoxShadow)
                    .and_then(|declaration| match &declaration.value {
                        Value::Literal(css) => Some(css.clone()),
                        Value::Token(_) => None,
                    })
                    .into_iter()
                    .collect();
                // NativeWind maps one outer shadow without spread onto a
                // device, in pseudo-class variants too; React Native draws
                // any other list from its CSS text.
                let mapped = shadows.is_empty() && inner.is_empty() && drop.len() == 1 && !spread;
                shadows.extend(inner);
                shadows.extend(drop);
                if !shadows.is_empty() {
                    let css = shadows.join(", ");
                    if self.target == Target::Native && !mapped {
                        code.style.insert("boxShadow", css);
                    } else {
                        code.literal(Property::BoxShadow, css);
                    }
                }
            }
            ShadowTarget::Text if !drop.is_empty() => {
                code.literal(Property::TextShadow, drop.join(", "))
            }
            ShadowTarget::Filter if !drop.is_empty() => {
                let mut filter: Vec<String> = code
                    .declarations
                    .iter()
                    .find(|declaration| declaration.property == Property::Filter)
                    .and_then(|declaration| match &declaration.value {
                        Value::Literal(css) => Some(css.clone()),
                        Value::Token(_) => None,
                    })
                    .into_iter()
                    .collect();
                filter.extend(drop.iter().map(|shadow| format!("drop-shadow({shadow})")));
                code.literal(Property::Filter, filter.join(" "));
            }
            ShadowTarget::Text | ShadowTarget::Filter => {}
        }
    }

    fn radius(
        &mut self,
        code: &mut CodeNode,
        node: &CanvasNode,
        radius: Option<f64>,
        radii: Option<[f64; 4]>,
        smoothing: f32,
    ) {
        if smoothing > 0.0 {
            self.approximate(
                node.id,
                "corner smoothing is drawn as plain rounded corners",
            );
        }
        if let Some(variable) = node.bindings.get(&BoundProp::CornerRadius) {
            code.declare(
                Property::BorderRadius,
                self.token_value(*variable, TokenGroup::Radius),
            );
            return;
        }
        match (radii, radius) {
            (Some([top_left, top_right, bottom_right, bottom_left]), _)
                if !(top_left == top_right
                    && top_right == bottom_right
                    && bottom_right == bottom_left) =>
            {
                for (property, value) in [
                    (Property::BorderTopLeftRadius, top_left),
                    (Property::BorderTopRightRadius, top_right),
                    (Property::BorderBottomRightRadius, bottom_right),
                    (Property::BorderBottomLeftRadius, bottom_left),
                ] {
                    if value > 0.0 {
                        code.literal(property, px(value));
                    }
                }
            }
            (Some([all, ..]), _) | (None, Some(all)) if all > 0.0 => {
                code.literal(Property::BorderRadius, px(all))
            }
            _ => {}
        }
    }

    /// The engine's image of `id` in place of what the target cannot draw,
    /// in the box of `size` the canvas gives it: the image is positioned
    /// absolutely, so a hugging box would collapse around it.
    fn raster(&mut self, code: &mut CodeNode, id: NodeId, size: [f64; 2], what: &str) {
        let scope = if what.starts_with("On React Native") {
            "on React Native, "
        } else {
            ""
        };
        let inside = format!("inside \"{}\", which the engine draws as an image", code.name);
        for child in std::mem::take(&mut code.children) {
            self.flattened(&child, scope, &inside);
        }
        code.layout = Layout::None;
        code.positioned_children = false;
        code.declarations.retain(|declaration| {
            matches!(
                declaration.property,
                Property::Opacity
                    | Property::Rotate
                    | Property::Transform
                    | Property::TransformOrigin
            )
        });
        code.style.clear();
        code.background_image = None;
        for axis in 0..2 {
            if matches!(code.size[axis], Size::Hug | Size::Auto) {
                code.size[axis] = Size::Px(round(size[axis]));
            }
        }
        let image = self.render.and_then(|render| render.raster(id));
        let world = self.doc.scene.world_bounds(id);
        let (Some(image), Some(world)) = (image, world) else {
            code.element = Element::Box;
            self.findings.push(Finding::new(
                Some(id),
                RASTERIZED,
                format!(
                    "{what} needs the engine's image, and none was rendered; the box is left empty"
                ),
            ));
            return;
        };
        let file = self.file_name(&format!("raster-{}", slugify(&code.name, "layer")), "png");
        self.files.insert(file.clone(), image.bytes);
        code.element = Element::Raster {
            import: file,
            alt: String::new(),
            offset: [
                round(image.bounds.min_x - world.min_x),
                round(image.bounds.min_y - world.min_y),
            ],
            size: [round(image.bounds.width()), round(image.bounds.height())],
        };
        self.findings.push(Finding::new(
            Some(id),
            RASTERIZED,
            format!("{what} is drawn by the engine as an image"),
        ));
    }

    /// Findings for what `node` and its subtree lose `inside` an ancestor
    /// the engine draws as an image: links, buttons and component
    /// properties, which an image cannot carry. Its links leave the flows.
    fn flattened(&mut self, node: &CodeNode, scope: &str, inside: &str) {
        let finding = |code: &str, message: String| {
            Finding::new(Some(node.id), code, upper_first(&format!("{scope}{message}")))
        };
        if let Some(NodeAction::Navigate(route)) = &node.action {
            self.links.retain(|link| *link != (node.id, route.clone()));
            self.findings.push(finding(
                INTERACTION_UNSUPPORTED,
                format!("this link to {route} is {inside}, so it is left out"),
            ));
        } else if node.button {
            self.findings.push(finding(
                INTERACTION_UNSUPPORTED,
                format!("this button is {inside}, so it is left out"),
            ));
        }
        if let Element::Instance(instance) = &node.element
            && let Some(entry) = self.entries.get(instance.component)
            && entry.interactive
        {
            self.findings.push(finding(
                INTERACTION_UNSUPPORTED,
                format!("this {} button is {inside}, so it cannot be pressed", entry.name),
            ));
        }
        let text = match &node.element {
            Element::Text(text) => text.prop.as_ref(),
            _ => None,
        };
        let slot = match &node.slot {
            Some(Slot::Replace(prop) | Slot::Children(prop)) => Some(prop),
            None => None,
        };
        for prop in [text, node.visible_prop.as_ref(), slot].into_iter().flatten() {
            self.findings.push(finding(
                PROPERTY_UNSUPPORTED,
                format!("the component property {prop} is {inside}, so it has no effect"),
            ));
        }
        for child in &node.children {
            self.flattened(child, scope, inside);
        }
    }

    /// The file an image asset is copied to, under `src/assets/`.
    fn asset(&mut self, asset: AssetId, node: NodeId) -> Option<String> {
        if let Some(file) = self.asset_files.get(&asset) {
            return Some(file.clone());
        }
        let Some(bytes) = self.assets.get(&asset) else {
            self.findings.push(Finding::new(
                Some(node),
                ASSET_MISSING,
                format!("Image {asset} is not in the project and is left out"),
            ));
            return None;
        };
        let name = self
            .doc
            .asset_library
            .get(&asset)
            .map(|asset| {
                asset
                    .name
                    .rsplit_once('.')
                    .map_or(asset.name.as_str(), |(stem, _)| stem)
            })
            .unwrap_or("image");
        let file = self.file_name(&slugify(name, "image"), extension(bytes));
        self.files.insert(file.clone(), bytes.clone());
        self.asset_files.insert(asset, file.clone());
        Some(file)
    }

    /// `<stem>.<extension>`, or `<stem>-2.<extension>`, … when taken.
    fn file_name(&mut self, stem: &str, extension: &str) -> String {
        let file = first_free(
            |file| self.file_names.contains(file),
            |attempt| match attempt {
                1 => format!("{stem}.{extension}"),
                _ => format!("{stem}-{attempt}.{extension}"),
            },
        );
        self.file_names.insert(file.clone());
        file
    }

    fn approximate(&mut self, node: NodeId, what: &str) {
        self.findings
            .push(Finding::new(Some(node), APPROXIMATED, upper_first(what)));
    }

    fn concrete(&self, value: &VarValue) -> Option<ResolvedVarValue> {
        let mut value = value.clone();
        for _ in 0..8 {
            match value {
                VarValue::Alias { variable } => {
                    let variable = self.doc.variables.variable(variable)?;
                    let mode = self.theme.collections.get(&variable.collection)?.root_mode;
                    value = variable.value_for_mode(mode)?.clone();
                }
                concrete => return concrete.as_resolved(),
            }
        }
        None
    }

    fn resolve(&self, variable: VariableId, node: NodeId) -> Option<ResolvedVarValue> {
        resolve_bound_value(
            &self.doc.variables,
            &self.doc.scene,
            node,
            &self.doc.active_modes,
            variable,
        )
    }

    /// The token class value for a bound property: the theme key when the
    /// token sits in `group`, else its custom property.
    fn token_value(&self, variable: VariableId, group: TokenGroup) -> Value {
        match self.theme.token(variable) {
            Some(token) if token.group == group => Value::Token(token.name.clone()),
            Some(token) => Value::Literal(format!("var(--{})", token.name)),
            None => Value::Literal(String::new()),
        }
    }

    fn css_variable(&self, variable: VariableId) -> Option<String> {
        self.theme
            .token(variable)
            .map(|token| format!("var(--{})", token.name))
    }

    fn css_value(&self, value: &Value) -> String {
        match value {
            Value::Token(name) => format!("var(--{name})"),
            Value::Literal(css) => css.clone(),
        }
    }

    /// R13: text below WCAG AA contrast against its nearest solid
    /// background, at the modes in force on the canvas.
    fn accessibility(&mut self, root: NodeId) {
        let doc = self.doc;
        for id in doc.scene.descendants_of(root) {
            let Some(node) = doc.scene.get(id) else {
                continue;
            };
            let NodeData::Text(text) = &node.data else {
                continue;
            };
            if node.flags.contains(NodeFlags::HIDDEN) || text.content.trim().is_empty() {
                continue;
            }
            let mut foreground = match node
                .bindings
                .get(&BoundProp::FillColor { index: 0 })
                .and_then(|variable| self.resolve(*variable, id))
            {
                Some(ResolvedVarValue::Color { value }) => value,
                _ => text.style.color,
            };
            let mut opacity = match node
                .bindings
                .get(&BoundProp::Opacity)
                .and_then(|variable| self.resolve(*variable, id))
            {
                Some(ResolvedVarValue::Float { value }) => value.clamp(0.0, 1.0),
                _ => f64::from(node.opacity.get()),
            };
            // Fills from the nearest down: translucent solids stack until an
            // opaque one; any other paint leaves the background unknown.
            let mut translucent = Vec::new();
            let mut opaque = None;
            let mut known = true;
            'ancestors: for ancestor in doc.scene.ancestors_of(id) {
                let NodeData::Group(group) = &ancestor.data else {
                    continue;
                };
                let fills: Vec<&Fill> = group
                    .background
                    .iter()
                    .chain(group.background_fills.iter())
                    .collect();
                if fills.is_empty() {
                    opacity *= f64::from(ancestor.opacity.get());
                    continue;
                }
                for (index, fill) in fills.iter().enumerate().rev() {
                    let Fill::Solid { color, .. } = fill else {
                        known = false;
                        break 'ancestors;
                    };
                    let color = match ancestor
                        .bindings
                        .get(&BoundProp::FillColor {
                            index: index as u16,
                        })
                        .and_then(|variable| self.resolve(*variable, ancestor.id))
                    {
                        Some(ResolvedVarValue::Color { value }) => value,
                        _ => *color,
                    };
                    if color.a == u8::MAX {
                        opaque = Some(color);
                        break 'ancestors;
                    }
                    if color.a > 0 {
                        translucent.push(color);
                    }
                }
            }
            if !known {
                continue;
            }
            // Nothing opaque behind it: the page the design is shown on.
            let background = translucent
                .iter()
                .rev()
                .fold(opaque.unwrap_or(Color::WHITE), |below, above| {
                    composite(*above, below)
                });
            foreground.a = (f64::from(foreground.a) * opacity)
                .round()
                .clamp(0.0, 255.0) as u8;
            let foreground = composite(foreground, background);
            let ratio = contrast(foreground, background);
            let style = &text.style;
            let large = style.size_px >= 24.0 || (style.size_px >= 18.66 && style.weight >= 700);
            let minimum = if large { 3.0 } else { 4.5 };
            if ratio < minimum {
                self.findings.push(Finding::new(
                    Some(id),
                    CONTRAST,
                    format!(
                        "Text contrast {:.2}:1 against {} is below WCAG AA {}:1",
                        ratio,
                        background.to_hex(),
                        number(minimum)
                    ),
                ));
            }
        }
    }

    /// R13: an interactive element smaller than a touch target.
    fn target_size(&mut self, id: NodeId, [width, height]: [f64; 2]) {
        let message = if width < 24.0 || height < 24.0 {
            "is smaller than the 24 by 24 CSS pixel target the web needs and the 44 by 44 points React Native needs"
        } else if width < 44.0 || height < 44.0 {
            "is smaller than the 44 by 44 point target React Native needs"
        } else {
            return;
        };
        self.findings.push(Finding::new(
            Some(id),
            TARGET_SIZE,
            format!(
                "This {} by {} target {message}",
                number(round(width)),
                number(round(height))
            ),
        ));
    }
}

#[derive(Clone, Copy)]
enum ShadowTarget {
    Box,
    Text,
    Filter,
}

/// Names a component's props may not take: React's own, and the names the
/// component file declares or imports, which a parameter would shadow.
const RESERVED_PROPS: [&str; 14] = [
    "className",
    "props",
    "ids",
    "member",
    "key",
    "ref",
    "children",
    "style",
    "cn",
    "cva",
    "navigate",
    "router",
    "fantaIds",
    "fantaMembers",
];

/// Identifiers the generated files declare or import beside component and
/// screen names: `App.tsx`, the stories files and the component files.
const RESERVED_NAMES: [&str; 7] = [
    "App",
    "Default",
    "Meta",
    "Story",
    "StoryObj",
    "ComponentPropsWithoutRef",
    "ReactNode",
];

const RESERVED_WORDS: [&str; 46] = [
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

fn identifier(name: &str, taken: &mut BTreeSet<String>) -> String {
    let base = if RESERVED_WORDS.contains(&name) {
        format!("{name}Value")
    } else {
        name.to_owned()
    };
    let name = first_free(
        |candidate| taken.contains(candidate),
        |attempt| numbered(&base, attempt),
    );
    taken.insert(name.clone());
    name
}

/// `name`, then `name2`, `name3`, … for identifiers.
fn numbered(name: &str, attempt: u32) -> String {
    match attempt {
        1 => name.to_owned(),
        _ => format!("{name}{attempt}"),
    }
}

fn words(name: &str) -> Vec<String> {
    name.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `Primary button` → `PrimaryButton`; `fallback` when nothing is left, and
/// as a prefix when the name starts with a digit.
pub(crate) fn pascal_case(name: &str, fallback: &str) -> String {
    let joined: String = words(name)
        .iter()
        .map(|word| {
            let mut characters = word.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect();
    if joined.is_empty() {
        fallback.to_owned()
    } else if joined.starts_with(|character: char| character.is_ascii_digit()) {
        format!("{fallback}{joined}")
    } else {
        joined
    }
}

pub(crate) fn camel_case(name: &str, fallback: &str) -> String {
    let pascal = pascal_case(name, &pascal_case(fallback, "Value"));
    let mut characters = pascal.chars();
    characters
        .next()
        .map(|first| first.to_ascii_lowercase().to_string() + characters.as_str())
        .unwrap_or_default()
}

fn level_prefix(name: &str) -> Option<Level> {
    let (prefix, _) = name.split_once('/')?;
    let prefix = prefix.trim().to_ascii_lowercase();
    let prefix = prefix.strip_suffix('s').unwrap_or(&prefix);
    match prefix {
        "atom" => Some(Level::Atom),
        "molecule" => Some(Level::Molecule),
        "organism" => Some(Level::Organism),
        "template" => Some(Level::Template),
        _ => None,
    }
}

fn pseudo_state(value: &str) -> Option<PseudoState> {
    match value.to_ascii_lowercase().as_str() {
        "hover" => Some(PseudoState::Hover),
        "pressed" => Some(PseudoState::Pressed),
        "focused" => Some(PseudoState::Focused),
        "disabled" => Some(PseudoState::Disabled),
        _ => None,
    }
}

/// Whether the code reads a binding of `property` through its custom
/// property, so a mode class changes it. Text content, visibility and images
/// are written as the value the canvas shows.
fn reads_custom_property(property: BoundProp) -> bool {
    !matches!(
        property,
        BoundProp::TextContent | BoundProp::Visible | BoundProp::ImageFill { .. }
    )
}

/// Story ids no export may take: those of the identifiers a stories file
/// declares or imports itself.
fn taken_story_ids(title: &str, name: &str) -> BTreeSet<String> {
    [name, "Meta", "Story", "StoryObj"]
        .into_iter()
        .map(|identifier| story_id(title, identifier))
        .collect()
}

fn has_click(node: &CanvasNode) -> bool {
    node.reactions
        .iter()
        .any(|reaction| matches!(reaction.trigger, Trigger::Click))
}

/// The layers inside components that an instance somewhere gives one solid
/// color, itself or through the slot it fills.
fn repainted_layers(doc: &Doc) -> BTreeSet<NodeId> {
    let mut layers = BTreeSet::new();
    for id in doc
        .scene
        .roots()
        .iter()
        .flat_map(|root| doc.scene.descendants_of(*root))
    {
        let Some(NodeData::Instance(instance)) = doc.scene.get(id).map(|node| &node.data) else {
            continue;
        };
        layers.extend(
            instance
                .overrides
                .iter()
                .filter(|override_| one_color(&override_.value).is_some())
                .filter_map(|override_| override_.target_path.last().copied()),
        );
        let definition = resolved_component(&doc.components, instance)
            .and_then(|resolved| doc.components.def(resolved.resolved_component));
        let chosen = definition
            .into_iter()
            .flat_map(|definition| &definition.props)
            .filter(|prop| prop.kind == ComponentPropKind::InstanceSwap)
            .filter_map(|prop| match instance.prop_values.get(&prop.id)? {
                VarValue::String { value } => Some((prop, ComponentId::from_str(value).ok()?)),
                _ => None,
            })
            .flat_map(|(prop, component)| {
                prop.bindings
                    .iter()
                    .map(move |binding| (&binding.path, component))
            });
        let swapped = instance
            .overrides
            .iter()
            .filter_map(|override_| match &override_.value {
                OverrideValue::SwapInstance { component } => {
                    Some((&override_.target_path, *component))
                }
                _ => None,
            });
        for (path, component) in chosen.chain(swapped) {
            if path
                .last()
                .is_some_and(|slot| slot_color(doc, *slot).is_some())
            {
                layers.extend(sole_vector(doc, component));
            }
        }
    }
    layers
}

fn one_color(value: &OverrideValue) -> Option<Color> {
    match value {
        OverrideValue::Fills { fills } => match fills.as_slice() {
            [Fill::Solid { color, .. }] => Some(*color),
            _ => None,
        },
        _ => None,
    }
}

/// The color a component gives the icon in its slot. The canvas gives it to the
/// one shape of whatever icon takes the slot, too.
fn slot_color(doc: &Doc, slot: NodeId) -> Option<Color> {
    let NodeData::Instance(instance) = &doc.scene.get(slot)?.data else {
        return None;
    };
    instance
        .overrides
        .iter()
        .filter(|override_| override_.target_path.len() <= 1)
        .find_map(|override_| one_color(&override_.value))
}

fn sole_vector(doc: &Doc, component: ComponentId) -> Option<NodeId> {
    let root = doc.components.def(component)?.root;
    let mut vectors = doc.scene.descendants_of(root).filter(|id| {
        doc.scene
            .get(*id)
            .is_some_and(|node| matches!(node.data, NodeData::Vector(_)))
    });
    let only = vectors.next()?;
    vectors.next().is_none().then_some(only)
}

/// The classes that repaint `layer` in `color`.
fn repaint_class(doc: &Doc, layer: NodeId, color: Color) -> Option<String> {
    tailwind::declaration_class(&Declaration {
        property: repaint(doc.scene.get(layer)?)?,
        value: Value::Literal(css_color(color)),
    })
}

/// The class property that holds all of a node's fill, when one class can
/// replace it.
fn repaint(node: &CanvasNode) -> Option<Property> {
    let one_color = |fills: &[Fill]| matches!(fills, [] | [Fill::Solid { .. }]);
    match &node.data {
        NodeData::Text(text) => text.style_runs.is_empty().then_some(Property::Color),
        NodeData::Group(group) => {
            one_color(group.background.as_slice()).then_some(Property::BackgroundColor)
        }
        NodeData::Vector(vector) if vector.path.is_rect() => {
            one_color(&vector.fills).then_some(Property::BackgroundColor)
        }
        // Only a lone fill is drawn in the element's text color.
        NodeData::Vector(vector) => (vector.strokes.is_empty()
            && matches!(vector.fills.as_slice(), [Fill::Solid { .. }]))
        .then_some(Property::Color),
        _ => None,
    }
}

fn set_prop(props: &mut Vec<(String, PropValue)>, name: &str, value: PropValue) {
    match props.iter_mut().find(|(existing, _)| existing == name) {
        Some((_, existing)) => *existing = value,
        None => props.push((name.to_owned(), value)),
    }
}

fn own_size(node: &CanvasNode, [width, height]: [f64; 2]) -> [Size; 2] {
    let fixed = [Size::Px(round(width)), Size::Px(round(height))];
    match &node.data {
        NodeData::Group(group) => match &group.auto_layout {
            Some(auto_layout) => {
                let main = if auto_layout.mode == LayoutMode::Vertical {
                    1
                } else {
                    0
                };
                let mut size = fixed;
                if auto_layout.primary_sizing == AxisSizing::Hug {
                    size[main] = Size::Hug;
                }
                if auto_layout.counter_sizing == AxisSizing::Hug {
                    size[1 - main] = Size::Hug;
                }
                size
            }
            None => fixed,
        },
        NodeData::Text(text) => match text.auto_resize {
            TextAutoResize::WidthAndHeight => [Size::Hug, Size::Hug],
            TextAutoResize::Height => [Size::Px(round(width)), Size::Hug],
            TextAutoResize::None => fixed,
        },
        NodeData::Instance(_) => [Size::Auto, Size::Auto],
        _ => fixed,
    }
}

fn path_box(path: &PathData) -> ([f64; 2], [f64; 2]) {
    bounds_box(path.rough_bounds())
}

fn bounds_box(bounds: Option<Bounds>) -> ([f64; 2], [f64; 2]) {
    bounds.map_or(([0.0, 0.0], [0.0, 0.0]), |bounds| {
        (
            [bounds.min_x, bounds.min_y],
            [bounds.width(), bounds.height()],
        )
    })
}

fn alt_text(node: &CanvasNode) -> String {
    node.meta
        .get("alt")
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| node.name.clone(), str::to_owned)
}

fn meta_label(node: &CanvasNode) -> Option<String> {
    node.meta
        .get("label")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

fn text_decorations(code: &mut CodeNode, style: &TextStyle) {
    if style.italic {
        code.literal(Property::FontStyle, "italic");
    }
    match (style.underline, style.strikethrough) {
        (true, true) => code.literal(Property::TextDecoration, "underline line-through"),
        (true, false) => code.literal(Property::TextDecoration, "underline"),
        (false, true) => code.literal(Property::TextDecoration, "line-through"),
        (false, false) => {}
    }
}

/// A linear or radial gradient in node-local 0..1 space as CSS, mapped as
/// the renderer maps it onto the box; `None` for the kinds CSS lacks.
fn gradient_css(gradient: &Gradient, [width, height]: [f64; 2]) -> Option<String> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    match gradient {
        Gradient::Linear { start, end, stops } => {
            let start = [f64::from(start[0]) * width, f64::from(start[1]) * height];
            let end = [f64::from(end[0]) * width, f64::from(end[1]) * height];
            let (delta_x, delta_y) = (end[0] - start[0], end[1] - start[1]);
            let length = (delta_x * delta_x + delta_y * delta_y).sqrt();
            if length <= f64::EPSILON {
                return None;
            }
            // CSS measures from "to top", clockwise, over a line through the
            // center whose length covers the box at that angle.
            let angle = delta_x.atan2(-delta_y);
            let (sin, cos) = (angle.sin(), angle.cos());
            let css_length = (width * sin).abs() + (height * cos).abs();
            let from_center = (start[0] - width / 2.0) * sin - (start[1] - height / 2.0) * cos;
            let stops = css_stops(stops, |position| {
                (from_center + position * length) / css_length + 0.5
            });
            let degrees = round(angle.to_degrees().rem_euclid(360.0));
            Some(format!("linear-gradient({}deg, {stops})", number(degrees)))
        }
        Gradient::Radial {
            center,
            radius,
            handles: None,
            stops,
        } => {
            let stops = css_stops(stops, |position| position);
            Some(format!(
                "radial-gradient({} {} at {}% {}%, {stops})",
                px(f64::from(*radius) * width),
                px(f64::from(*radius) * height),
                number(round(f64::from(center[0]) * 100.0)),
                number(round(f64::from(center[1]) * 100.0)),
            ))
        }
        Gradient::Radial { .. } | Gradient::Angular { .. } | Gradient::Diamond { .. } => None,
    }
}

fn css_stops(stops: &[GradientStop], position: impl Fn(f64) -> f64) -> String {
    stops
        .iter()
        .map(|stop| {
            format!(
                "{} {}%",
                css_color(stop.color),
                number(round(position(f64::from(stop.position)) * 100.0))
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn composite(top: Color, bottom: Color) -> Color {
    let alpha = f64::from(top.a) / 255.0;
    let mix = |top: u8, bottom: u8| {
        (f64::from(top) * alpha + f64::from(bottom) * (1.0 - alpha)).round() as u8
    };
    Color::rgb(
        mix(top.r, bottom.r),
        mix(top.g, bottom.g),
        mix(top.b, bottom.b),
    )
}

fn contrast(first: Color, second: Color) -> f64 {
    let luminance = |color: Color| {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    };
    let (first, second) = (luminance(first), luminance(second));
    (first.max(second) + 0.05) / (first.min(second) + 0.05)
}

fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.windows(4).take(512).any(|window| window == b"<svg") {
        "svg"
    } else {
        "bin"
    }
}

/// What React Native cannot composite over `node`'s subtree (a blend mode,
/// a layer blur or filter), which the engine draws into one image there
/// (spec 0019 R7 and design, React Native). The node's own paint (fills,
/// strokes and shadows) has React Native forms and keeps its children live.
fn native_raster(node: &CanvasNode, code: &CodeNode) -> Option<&'static str> {
    if node.blend_mode != BlendMode::Normal {
        Some("On React Native, a layer with a blend mode")
    } else if code
        .declarations
        .iter()
        .any(|declaration| declaration.property == Property::Filter)
    {
        Some("On React Native, a blurred or filtered layer")
    } else {
        None
    }
}

fn upper_first(text: &str) -> String {
    let mut characters = text.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + characters.as_str())
        .unwrap_or_default()
}

/// Rounded to 1/100 px: enough for layout, short enough to read.
pub(crate) fn round(value: f64) -> f64 {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

pub(crate) fn px(value: f64) -> String {
    format!("{}px", number(round(value)))
}
