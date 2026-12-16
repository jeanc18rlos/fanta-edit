//! Spec 0019 T1: expected-output tests on a design system built in code.
//! The expected files under `tests/expected/` change only when
//! `FANTA_CODEGEN_BLESS=1` is set; check the diff before committing it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fanta_codegen::{
    APPROXIMATED, CONTRAST, FontFace, Generation, INSTANCE_INLINED, INTERACTION_UNSUPPORTED,
    NATIVE_STORIES_FILE, Options, PROPERTY_UNSUPPORTED, RASTERIZED, STORIES_FILE, TARGET_SIZE,
    TEXT_EMPTY, Target, VARIANT_SWITCH, generate,
};
use fanta_doc::{
    Action, AssetId, AutoLayout, AxisSizing, BitmapNode, BlendMode, BoundProp, Bounds, CanvasNode,
    Color, ComponentDef, ComponentId, ComponentPropDef, ComponentPropFormatter, ComponentPropId,
    ComponentPropKind, ComponentSet, ComponentSetMembership, ConstraintH, ConstraintV, Constraints,
    CounterAlign, Doc, EditingRules, Fill, Gradient, GradientStop, GridCell, GridLayout, GridTrack,
    GroupNode, ImageFitMode, InstanceNode, LayoutChild, LayoutMode, Mode, ModeId, NodeData, NodeId,
    Operation, Override, OverrideValue, PathData, Placeholder, PrimaryAlign, ProjectAsset,
    ProjectAssetKind, PropBindingTarget, Reaction, ReactionId, Shadow, ShadowKind, Stroke,
    StrokeAlign, TextAutoResize, TextNode, TextPathNode, TextStyle, Transform2D, Trigger, VarValue,
    Variable, VariableCollection, VariableCollectionId, VariableId, VariableType, VariantAxis,
    VectorNode,
};
use fanta_format::{WebRaster, WebRenderSource};

const BUTTON: ComponentId = ComponentId::from_u128(5000);
const ICON: ComponentId = ComponentId::from_u128(5010);
const CHECK: ComponentId = ComponentId::from_u128(5011);
const CARD: ComponentId = ComponentId::from_u128(5020);
const HEADER: ComponentId = ComponentId::from_u128(5030);
const PAGE_LAYOUT: ComponentId = ComponentId::from_u128(5040);
const BADGE: ComponentId = ComponentId::from_u128(5050);
const HERO: AssetId = AssetId::from_u128(7000);
const HERO_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nhero";

struct Design {
    doc: Doc,
    next: u128,
}

impl Design {
    fn add(
        &mut self,
        parent: Option<NodeId>,
        name: &str,
        data: NodeData,
        edit: impl FnOnce(&mut CanvasNode),
    ) -> NodeId {
        self.next += 1;
        let mut node = CanvasNode::new(data);
        node.id = NodeId::from_u128(self.next);
        node.name = name.to_owned();
        node.parent = parent;
        node.index = self.doc.scene.next_child_index(parent);
        edit(&mut node);
        let id = node.id;
        self.doc
            .apply(Operation::create_node(node))
            .expect("create a node");
        id
    }

    fn frame(
        &mut self,
        parent: Option<NodeId>,
        name: &str,
        group: GroupNode,
        edit: impl FnOnce(&mut CanvasNode),
    ) -> NodeId {
        self.add(parent, name, NodeData::Group(group), edit)
    }

    fn text(
        &mut self,
        parent: NodeId,
        name: &str,
        text: TextNode,
        edit: impl FnOnce(&mut CanvasNode),
    ) -> NodeId {
        self.add(Some(parent), name, NodeData::Text(text), edit)
    }

    fn instance(
        &mut self,
        parent: NodeId,
        name: &str,
        component: ComponentId,
        size: [f64; 2],
        edit: impl FnOnce(&mut CanvasNode, &mut InstanceNode),
    ) -> NodeId {
        let mut instance = InstanceNode {
            component,
            overrides: Vec::new(),
            prop_values: BTreeMap::new(),
            derived: Vec::new(),
            local_size: size,
        };
        self.add(
            Some(parent),
            name,
            NodeData::Group(GroupNode::default()),
            |node| {
                edit(node, &mut instance);
                node.data = NodeData::Instance(instance);
            },
        )
    }

    fn define(&mut self, def: ComponentDef) {
        self.doc
            .apply(Operation::DefineComponent { def: Box::new(def) })
            .expect("define a component");
    }

    fn new() -> Self {
        Self {
            doc: Doc::new(),
            next: 0,
        }
    }

    fn page(&mut self, name: &str, group: GroupNode) -> NodeId {
        let id = self.frame(None, name, group, |_| {});
        self.doc.add_page(id);
        id
    }

    fn collection(
        &mut self,
        id: u128,
        name: &str,
        modes: &[(u128, &str)],
    ) -> (VariableCollectionId, Vec<ModeId>) {
        let collection = VariableCollectionId::from_u128(id);
        let modes: Vec<Mode> = modes
            .iter()
            .map(|(id, name)| Mode {
                id: ModeId::from_u128(*id),
                name: (*name).into(),
            })
            .collect();
        let ids = modes.iter().map(|mode| mode.id).collect();
        self.doc
            .apply(Operation::CreateVariableCollection {
                collection: Box::new(VariableCollection {
                    id: collection,
                    name: name.into(),
                    default_mode: modes[0].id,
                    modes,
                    variable_order: Vec::new(),
                }),
            })
            .expect("create a collection");
        (collection, ids)
    }

    fn variable(
        &mut self,
        id: u128,
        collection: VariableCollectionId,
        name: &str,
        ty: VariableType,
        values: Vec<(ModeId, VarValue)>,
    ) -> VariableId {
        let id = VariableId::from_u128(id);
        self.doc
            .apply(Operation::CreateVariable {
                variable: Box::new(Variable {
                    id,
                    collection,
                    name: name.into(),
                    ty,
                    values_by_mode: values.into_iter().collect(),
                    scopes: Vec::new(),
                    options: Vec::new(),
                }),
            })
            .expect("create a variable");
        id
    }

    /// A component set in a frame `group` under `parent`: one member per
    /// entry of `values` (a value per axis), its root made by `member`.
    fn variant_set(
        &mut self,
        parent: NodeId,
        id: u128,
        name: &str,
        group: GroupNode,
        axes: &[&str],
        values: &[&[&str]],
        mut member: impl FnMut(&mut Design, NodeId, String, &[&str], usize) -> NodeId,
    ) -> Vec<ComponentId> {
        let set = ComponentId::from_u128(id);
        let frame = self.frame(Some(parent), name, group, |_| {});
        let mut members = Vec::new();
        for (index, member_values) in values.iter().enumerate() {
            let member_name = axes
                .iter()
                .zip(member_values.iter())
                .map(|(axis, value)| format!("{axis}={value}"))
                .collect::<Vec<_>>()
                .join(", ");
            let root = member(self, frame, member_name.clone(), member_values, index);
            let component = ComponentId::from_u128(id + 1 + index as u128);
            let mut def = ComponentDef::new(component, root, member_name);
            def.variant_of = Some(ComponentSetMembership {
                set,
                axis_values: axes
                    .iter()
                    .zip(member_values.iter())
                    .map(|(axis, value)| ((*axis).to_owned(), (*value).to_owned()))
                    .collect(),
            });
            self.define(def);
            members.push(component);
        }
        let axes = axes
            .iter()
            .enumerate()
            .map(|(axis, name)| {
                let mut axis_values: Vec<String> = Vec::new();
                for member_values in values {
                    let value = member_values[axis].to_owned();
                    if !axis_values.contains(&value) {
                        axis_values.push(value);
                    }
                }
                VariantAxis {
                    name: (*name).into(),
                    values: axis_values,
                }
            })
            .collect();
        self.doc
            .apply(Operation::DefineComponentSet {
                set: Box::new(ComponentSet {
                    id: set,
                    name: name.into(),
                    axes,
                    members: members.clone(),
                    default_variant: members[0],
                    root: Some(frame),
                }),
            })
            .expect("define a component set");
        members
    }
}

fn set_frame() -> GroupNode {
    GroupNode {
        clip_size: Some([600.0, 200.0]),
        ..GroupNode::default()
    }
}

fn screen_frame() -> GroupNode {
    GroupNode {
        clip_size: Some([390.0, 844.0]),
        background: Some(Fill::solid(Color::WHITE)),
        ..GroupNode::default()
    }
}

/// A member root: a hugging row with `fill`, placed by its index.
fn member_root(
    design: &mut Design,
    set: NodeId,
    name: String,
    index: usize,
    fill: Color,
) -> NodeId {
    design.frame(
        Some(set),
        &name,
        GroupNode {
            clip_size: Some([80.0, 40.0]),
            background: Some(Fill::solid(fill)),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(index as f64 * 100.0, 0.0),
    )
}

fn text(content: &str, size: [f64; 2], style: TextStyle, resize: TextAutoResize) -> TextNode {
    let mut text = TextNode::new(content, size[0], size[1]);
    text.style = style;
    text.auto_resize = resize;
    text
}

fn style(size: f64, weight: u16, color: Color) -> TextStyle {
    TextStyle {
        font_family: "Inter".into(),
        size_px: size,
        weight,
        color,
        line_height: 1.5,
        ..TextStyle::default()
    }
}

fn hex(value: &str) -> Color {
    Color::from_hex(value).expect("a hex color")
}

fn row(padding: [f64; 4], spacing: f64) -> AutoLayout {
    AutoLayout {
        mode: LayoutMode::Horizontal,
        spacing,
        padding,
        counter_align: CounterAlign::Center,
        primary_sizing: AxisSizing::Hug,
        counter_sizing: AxisSizing::Hug,
        ..AutoLayout::default()
    }
}

fn column(padding: [f64; 4], spacing: f64) -> AutoLayout {
    AutoLayout {
        mode: LayoutMode::Vertical,
        spacing,
        padding,
        counter_align: CounterAlign::Stretch,
        ..AutoLayout::default()
    }
}

fn click(to: NodeId, id: u128) -> Reaction {
    Reaction {
        id: ReactionId::from_u128(id),
        trigger: Trigger::Click,
        action: Action::Navigate { to },
        extra_actions: Vec::new(),
        transition: None,
        animation: None,
    }
}

fn stretch() -> Option<LayoutChild> {
    Some(LayoutChild {
        align_self: Some(CounterAlign::Stretch),
        ..LayoutChild::default()
    })
}

fn text_prop(id: u128, name: &str, default: &str, target: NodeId) -> ComponentPropDef {
    ComponentPropDef {
        id: ComponentPropId::from_u128(id),
        name: name.into(),
        kind: ComponentPropKind::Text,
        formatter: ComponentPropFormatter::Auto,
        default: VarValue::String {
            value: default.into(),
        },
        bindings: vec![PropBindingTarget {
            path: std::iter::once(target).collect(),
            prop: BoundProp::TextContent,
        }],
    }
}

/// Tokens in two collections (a theme with Light and Dark that aliases a
/// palette), atoms, a molecule, an organism, a template, a variant set whose
/// structures differ, and two screens with navigation between them.
fn design_system() -> Doc {
    let mut design = Design {
        doc: Doc::new(),
        next: 0,
    };

    let palette = VariableCollectionId::from_u128(1001);
    let theme = VariableCollectionId::from_u128(1002);
    let value = ModeId::from_u128(2001);
    let (light, dark) = (ModeId::from_u128(2002), ModeId::from_u128(2003));
    for (id, name, modes) in [
        (palette, "Palette", vec![(value, "Value")]),
        (theme, "Theme", vec![(light, "Light"), (dark, "Dark")]),
    ] {
        design
            .doc
            .apply(Operation::CreateVariableCollection {
                collection: Box::new(VariableCollection {
                    id,
                    name: name.into(),
                    modes: modes
                        .iter()
                        .map(|(id, name)| Mode {
                            id: *id,
                            name: (*name).into(),
                        })
                        .collect(),
                    default_mode: modes[0].0,
                    variable_order: Vec::new(),
                }),
            })
            .expect("create a collection");
    }
    let mut variable = |id: u128, collection, name: &str, ty, values: Vec<(ModeId, VarValue)>| {
        let id = VariableId::from_u128(id);
        design
            .doc
            .apply(Operation::CreateVariable {
                variable: Box::new(Variable {
                    id,
                    collection,
                    name: name.into(),
                    ty,
                    values_by_mode: values.into_iter().collect(),
                    scopes: Vec::new(),
                    options: Vec::new(),
                }),
            })
            .expect("create a variable");
        id
    };
    let color = |value: &str| VarValue::Color { value: hex(value) };
    let alias = |variable: VariableId| VarValue::Alias { variable };
    let blue = variable(
        3001,
        palette,
        "Blue/500",
        VariableType::Color,
        vec![(value, color("#2563EB"))],
    );
    let white = variable(
        3002,
        palette,
        "White",
        VariableType::Color,
        vec![(value, color("#FFFFFF"))],
    );
    let primary = variable(
        3003,
        theme,
        "Primary",
        VariableType::Color,
        vec![(light, alias(blue)), (dark, color("#60A5FA"))],
    );
    let surface = variable(
        3004,
        theme,
        "Surface",
        VariableType::Color,
        vec![(light, color("#FFFFFF")), (dark, color("#111827"))],
    );
    let ink = variable(
        3005,
        theme,
        "Ink",
        VariableType::Color,
        vec![(light, color("#111827")), (dark, color("#F9FAFB"))],
    );
    let on_primary = variable(
        3006,
        theme,
        "On Primary",
        VariableType::Color,
        vec![(light, alias(white)), (dark, alias(white))],
    );
    let body_style = style(16.0, 400, hex("#111827"));
    let body = variable(
        3007,
        theme,
        "Body",
        VariableType::Typography,
        vec![
            (
                light,
                VarValue::TextStyle {
                    value: body_style.clone(),
                },
            ),
            (
                dark,
                VarValue::TextStyle {
                    value: body_style.clone(),
                },
            ),
        ],
    );
    let radius = variable(
        3008,
        theme,
        "Radius",
        VariableType::Float,
        vec![
            (light, VarValue::Float { value: 8.0 }),
            (dark, VarValue::Float { value: 8.0 }),
        ],
    );
    variable(
        3009,
        theme,
        "Gap",
        VariableType::Float,
        vec![
            (light, VarValue::Float { value: 12.0 }),
            (dark, VarValue::Float { value: 12.0 }),
        ],
    );
    let muted = variable(
        3010,
        theme,
        "Muted",
        VariableType::Float,
        vec![
            (light, VarValue::Float { value: 0.8 }),
            (dark, VarValue::Float { value: 0.8 }),
        ],
    );
    design.doc.active_modes.insert(theme, light);

    let page = |design: &mut Design, name: &str| {
        let id = design.frame(None, name, GroupNode::default(), |_| {});
        design.doc.add_page(id);
        id
    };
    let components = page(&mut design, "Components");
    let app = page(&mut design, "App");
    let screen = GroupNode {
        clip_size: Some([390.0, 844.0]),
        background: Some(Fill::solid(Color::WHITE)),
        ..GroupNode::default()
    };
    let home = design.frame(
        Some(app),
        "Home",
        GroupNode {
            auto_layout: Some(AutoLayout {
                counter_align: CounterAlign::Start,
                ..column([24.0; 4], 16.0)
            }),
            ..screen.clone()
        },
        |node| {
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, surface);
        },
    );
    let about = design.frame(
        Some(app),
        "About",
        GroupNode {
            explicit_modes: BTreeMap::from([(theme, dark)]),
            ..screen
        },
        |node| {
            node.transform = Transform2D::translation(480.0, 0.0);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, surface);
        },
    );

    // Atoms/Button: Size × State on hugging auto layout, State an interaction axis.
    let button_set = design.frame(
        Some(components),
        "Button",
        GroupNode {
            clip_size: Some([260.0, 120.0]),
            ..GroupNode::default()
        },
        |_| {},
    );
    let mut members = Vec::new();
    let mut button_labels = Vec::new();
    for (index, (size, state)) in [
        ("Small", "Default"),
        ("Small", "Hover"),
        ("Large", "Default"),
        ("Large", "Hover"),
    ]
    .into_iter()
    .enumerate()
    {
        let small = size == "Small";
        let hover = state == "Hover";
        let padding = if small {
            [8.0, 12.0, 8.0, 12.0]
        } else {
            [12.0, 16.0, 12.0, 16.0]
        };
        let root = design.frame(
            Some(button_set),
            &format!("Size={size}, State={state}"),
            GroupNode {
                clip_size: Some(if small { [87.0, 40.0] } else { [95.0, 48.0] }),
                background: Some(Fill::solid(hex(if hover { "#1D4ED8" } else { "#2563EB" }))),
                corner_radius: Some(8.0),
                auto_layout: Some(AutoLayout {
                    primary_align: PrimaryAlign::Center,
                    ..row(padding, 8.0)
                }),
                ..GroupNode::default()
            },
            |node| {
                node.transform = Transform2D::translation(
                    if hover { 130.0 } else { 0.0 },
                    if small { 0.0 } else { 60.0 },
                );
                if !hover {
                    node.bindings
                        .insert(BoundProp::FillColor { index: 0 }, primary);
                }
                node.bindings.insert(BoundProp::CornerRadius, radius);
            },
        );
        let label = design.text(
            root,
            "Label",
            text(
                "Button",
                [63.0, 24.0],
                body_style.clone(),
                TextAutoResize::WidthAndHeight,
            ),
            |node| {
                node.transform = Transform2D::translation(padding[3], padding[0]);
                node.bindings.insert(BoundProp::TextStyle, body);
                node.bindings
                    .insert(BoundProp::FillColor { index: 0 }, on_primary);
            },
        );
        button_labels.push(label);
        let id = ComponentId::from_u128(5001 + index as u128);
        let mut def = ComponentDef::new(id, root, format!("Size={size}, State={state}"));
        def.variant_of = Some(ComponentSetMembership {
            set: BUTTON,
            axis_values: BTreeMap::from([
                ("Size".into(), size.into()),
                ("State".into(), state.into()),
            ]),
        });
        def.props
            .push(text_prop(6001 + index as u128, "Label", "Button", label));
        design.define(def);
        members.push(id);
    }
    design
        .doc
        .apply(Operation::DefineComponentSet {
            set: Box::new(ComponentSet {
                id: BUTTON,
                name: "Atoms/Button".into(),
                axes: vec![
                    VariantAxis {
                        name: "Size".into(),
                        values: vec!["Small".into(), "Large".into()],
                    },
                    VariantAxis {
                        name: "State".into(),
                        values: vec!["Default".into(), "Hover".into()],
                    },
                ],
                members: members.clone(),
                default_variant: members[0],
                root: Some(button_set),
            }),
        })
        .expect("define the button set");

    // Icon: a vector atom drawn as SVG.
    let icon_root = design.frame(
        Some(components),
        "Icon",
        GroupNode {
            clip_size: Some([24.0, 24.0]),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(0.0, 200.0),
    );
    design.add(
        Some(icon_root),
        "Star",
        NodeData::Vector(VectorNode {
            path: PathData::star(20.0, 20.0, 5, 0.5),
            fills: vec![Fill::solid(hex("#111827"))].into(),
            ..VectorNode::default()
        }),
        |node| {
            node.transform = Transform2D::translation(2.0, 2.0);
            node.bindings.insert(BoundProp::FillColor { index: 0 }, ink);
        },
    );
    design.define(ComponentDef::new(ICON, icon_root, "Icon"));
    let check_root = design.frame(
        Some(components),
        "Check",
        GroupNode {
            clip_size: Some([24.0, 24.0]),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(40.0, 200.0),
    );
    design.add(
        Some(check_root),
        "Mark",
        NodeData::Vector(VectorNode {
            path: PathData::from_svg_d("M 4 12 L 10 18 L 20 6").expect("a path"),
            strokes: vec![Stroke::solid(hex("#16A34A"), 2.0)].into(),
            ..VectorNode::default()
        }),
        |_| {},
    );
    design.define(ComponentDef::new(CHECK, check_root, "Check"));

    // Card: a molecule holding a Button, with a text property.
    let card_root = design.frame(
        Some(components),
        "Card",
        GroupNode {
            clip_size: Some([300.0, 160.0]),
            background: Some(Fill::solid(Color::WHITE)),
            corner_radius: Some(12.0),
            strokes: vec![Stroke {
                align: StrokeAlign::Inside,
                ..Stroke::solid(hex("#E5E7EB"), 1.0)
            }]
            .into(),
            auto_layout: Some(AutoLayout {
                counter_align: CounterAlign::Start,
                primary_sizing: AxisSizing::Hug,
                ..column([16.0; 4], 12.0)
            }),
            ..GroupNode::default()
        },
        |node| {
            node.transform = Transform2D::translation(0.0, 260.0);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, surface);
            node.effects.push(Shadow {
                kind: ShadowKind::Drop,
                color: Color::rgba(0, 0, 0, 31),
                blur: 12.0,
                spread: 0.0,
                offset: [0.0, 4.0],
                show_behind_node: false,
            });
        },
    );
    let glyph = design.instance(card_root, "Glyph", ICON, [24.0, 24.0], |_, _| {});
    let card_title = design.text(
        card_root,
        "Title",
        text(
            "Card title",
            [268.0, 27.0],
            style(18.0, 700, hex("#111827")),
            TextAutoResize::Height,
        ),
        |node| {
            node.layout_child = stretch();
            node.bindings.insert(BoundProp::FillColor { index: 0 }, ink);
        },
    );
    let card_body = design.text(
        card_root,
        "Body",
        text(
            "Supporting text & details.",
            [268.0, 24.0],
            style(14.0, 400, hex("#4B5563")),
            TextAutoResize::Height,
        ),
        |node| node.layout_child = stretch(),
    );
    design.instance(card_root, "Action", BUTTON, [87.0, 40.0], |_, instance| {
        instance.prop_values.insert(
            ComponentPropId::from_u128(6001),
            VarValue::String {
                value: "Open".into(),
            },
        );
    });
    let mut card = ComponentDef::new(CARD, card_root, "Card");
    card.props
        .push(text_prop(6010, "Title", "Card title", card_title));
    card.props.push(ComponentPropDef {
        id: ComponentPropId::from_u128(6011),
        name: "Show Glyph".into(),
        kind: ComponentPropKind::Bool,
        formatter: ComponentPropFormatter::Auto,
        default: VarValue::Boolean { value: true },
        bindings: vec![PropBindingTarget {
            path: std::iter::once(glyph).collect(),
            prop: BoundProp::Visible,
        }],
    });
    card.props.push(ComponentPropDef {
        id: ComponentPropId::from_u128(6012),
        name: "Glyph".into(),
        kind: ComponentPropKind::InstanceSwap,
        formatter: ComponentPropFormatter::Auto,
        default: VarValue::String {
            value: ICON.to_string(),
        },
        bindings: Vec::new(),
    });
    design.define(card);

    // Header: an organism, since it holds a molecule; its link navigates.
    let header_root = design.frame(
        Some(components),
        "Header",
        GroupNode {
            clip_size: Some([390.0, 64.0]),
            background: Some(Fill::solid(Color::WHITE)),
            auto_layout: Some(AutoLayout {
                primary_align: PrimaryAlign::SpaceBetween,
                primary_sizing: AxisSizing::Fixed,
                counter_sizing: AxisSizing::Fixed,
                ..row([12.0, 24.0, 12.0, 24.0], 0.0)
            }),
            ..GroupNode::default()
        },
        |node| {
            node.transform = Transform2D::translation(0.0, 460.0);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, surface);
        },
    );
    design.text(
        header_root,
        "Logo",
        text(
            "Fanta",
            [56.0, 30.0],
            style(20.0, 700, hex("#111827")),
            TextAutoResize::WidthAndHeight,
        ),
        |node| {
            node.bindings.insert(BoundProp::FillColor { index: 0 }, ink);
        },
    );
    design.text(
        header_root,
        "Nav",
        text(
            "About",
            [44.0, 24.0],
            style(16.0, 500, hex("#2563EB")),
            TextAutoResize::WidthAndHeight,
        ),
        |node| node.reactions.push(click(about, 8001)),
    );
    design.instance(header_root, "Promo", CARD, [300.0, 160.0], |_, instance| {
        instance.prop_values.insert(
            ComponentPropId::from_u128(6011),
            VarValue::Boolean { value: false },
        );
    });
    design.define(ComponentDef::new(HEADER, header_root, "Header"));

    // Page Layout: a template, because it holds a placeholder.
    let layout_root = design.frame(
        Some(components),
        "Page Layout",
        GroupNode {
            clip_size: Some([390.0, 600.0]),
            auto_layout: Some(column([0.0; 4], 0.0)),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(0.0, 560.0),
    );
    design.instance(layout_root, "Header", HEADER, [390.0, 64.0], |node, _| {
        node.layout_child = stretch();
    });
    let content = design.frame(
        Some(layout_root),
        "Content",
        GroupNode {
            clip_size: Some([390.0, 536.0]),
            auto_layout: Some(column([24.0; 4], 0.0)),
            ..GroupNode::default()
        },
        |node| {
            node.layout_child = Some(LayoutChild {
                grow: 1.0,
                ..LayoutChild::default()
            });
            node.editing = Some(Box::new(EditingRules {
                disabled_scopes: BTreeSet::new(),
                placeholder: Some(Placeholder {
                    show_overlay: true,
                    show_button: false,
                }),
            }));
        },
    );
    design.text(
        content,
        "Placeholder",
        text(
            "Page content",
            [342.0, 24.0],
            body_style,
            TextAutoResize::Height,
        ),
        |_| {},
    );
    design.define(ComponentDef::new(
        PAGE_LAYOUT,
        layout_root,
        "Templates/Page Layout",
    ));

    // Badge: Warning has an icon Info lacks, so the members do not align.
    let badge_set = design.frame(
        Some(components),
        "Badge",
        GroupNode {
            clip_size: Some([200.0, 40.0]),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(0.0, 1200.0),
    );
    let mut badge_members = Vec::new();
    for (index, kind) in ["Info", "Warning"].into_iter().enumerate() {
        let warning = kind == "Warning";
        let root = design.frame(
            Some(badge_set),
            &format!("Kind={kind}"),
            GroupNode {
                clip_size: Some([if warning { 90.0 } else { 44.0 }, 26.0]),
                background: Some(Fill::solid(hex(if warning {
                    "#FEF3C7"
                } else {
                    "#DBEAFE"
                }))),
                corner_radius: Some(13.0),
                auto_layout: Some(row([4.0, 10.0, 4.0, 10.0], 4.0)),
                ..GroupNode::default()
            },
            |node| node.transform = Transform2D::translation(index as f64 * 100.0, 0.0),
        );
        if warning {
            design.add(
                Some(root),
                "Dot",
                NodeData::Vector(VectorNode {
                    path: PathData::ellipse(4.0, 4.0, 4.0, 4.0),
                    fills: vec![Fill::solid(hex("#B45309"))].into(),
                    ..VectorNode::default()
                }),
                |_| {},
            );
        }
        design.text(
            root,
            "Text",
            text(
                kind,
                [24.0, 18.0],
                style(12.0, 600, hex(if warning { "#92400E" } else { "#1E40AF" })),
                TextAutoResize::WidthAndHeight,
            ),
            |_| {},
        );
        let id = ComponentId::from_u128(5051 + index as u128);
        let mut def = ComponentDef::new(id, root, format!("Kind={kind}"));
        def.variant_of = Some(ComponentSetMembership {
            set: BADGE,
            axis_values: BTreeMap::from([("Kind".into(), kind.into())]),
        });
        design.define(def);
        badge_members.push(id);
    }
    design
        .doc
        .apply(Operation::DefineComponentSet {
            set: Box::new(ComponentSet {
                id: BADGE,
                name: "Badge".into(),
                axes: vec![VariantAxis {
                    name: "Kind".into(),
                    values: vec!["Info".into(), "Warning".into()],
                }],
                members: badge_members.clone(),
                default_variant: badge_members[0],
                root: Some(badge_set),
            }),
        })
        .expect("define the badge set");

    // Home: flow children, an absolutely positioned badge, navigation.
    design.instance(home, "Header", HEADER, [342.0, 64.0], |node, _| {
        node.layout_child = stretch();
    });
    design.instance(home, "Welcome", CARD, [342.0, 160.0], |node, instance| {
        node.layout_child = stretch();
        instance.prop_values.insert(
            ComponentPropId::from_u128(6010),
            VarValue::String {
                value: "Welcome".into(),
            },
        );
        instance.overrides.push(Override {
            target_path: std::iter::once(glyph).collect(),
            target_prop: BoundProp::Visible,
            value: OverrideValue::SwapInstance { component: CHECK },
        });
    });
    design.instance(home, "Offer", CARD, [342.0, 160.0], |node, instance| {
        node.layout_child = stretch();
        instance.overrides.push(Override {
            target_path: std::iter::once(card_body).collect(),
            target_prop: BoundProp::TextContent,
            value: OverrideValue::Text {
                value: "Limited offer".into(),
            },
        });
    });
    design.instance(home, "Start", members[2], [95.0, 48.0], |node, instance| {
        node.reactions.push(click(about, 8002));
        instance.overrides.push(Override {
            target_path: std::iter::once(button_labels[2]).collect(),
            target_prop: BoundProp::TextContent,
            value: OverrideValue::Text {
                value: "Get started".into(),
            },
        });
    });
    design.text(
        home,
        "Fine print",
        text(
            "Terms apply.",
            [342.0, 18.0],
            style(12.0, 400, hex("#9CA3AF")),
            TextAutoResize::Height,
        ),
        |node| {
            node.layout_child = stretch();
            node.bindings.insert(BoundProp::Opacity, muted);
        },
    );
    design.instance(home, "Help", ICON, [16.0, 16.0], |node, _| {
        node.reactions.push(click(about, 8003));
    });
    design.instance(home, "Status", BADGE, [90.0, 26.0], |node, instance| {
        node.transform = Transform2D::translation(276.0, 24.0);
        node.constraints = Some(Constraints {
            horizontal: ConstraintH::Right,
            vertical: ConstraintV::Top,
        });
        node.layout_child = Some(LayoutChild {
            absolute: true,
            ..LayoutChild::default()
        });
        instance.component = badge_members[1];
    });

    // About: a free frame pinned to Dark, with an image and a gradient.
    design.text(
        about,
        "Title",
        text(
            "About Fanta",
            [200.0, 36.0],
            style(24.0, 700, hex("#111827")),
            TextAutoResize::None,
        ),
        |node| {
            node.transform = Transform2D::translation(95.0, 40.0);
            node.constraints = Some(Constraints {
                horizontal: ConstraintH::Center,
                vertical: ConstraintV::Top,
            });
            node.bindings.insert(BoundProp::FillColor { index: 0 }, ink);
        },
    );
    design.instance(about, "Back", members[0], [87.0, 40.0], |node, instance| {
        node.transform = Transform2D::translation(24.0, 120.0);
        node.reactions.push(click(home, 8004));
        instance.overrides.push(Override {
            target_path: std::iter::once(button_labels[0]).collect(),
            target_prop: BoundProp::TextContent,
            value: OverrideValue::Text {
                value: "Back".into(),
            },
        });
    });
    design.doc.asset_library.insert(
        HERO,
        ProjectAsset {
            name: "hero.png".into(),
            kind: ProjectAssetKind::Image,
            path: None,
        },
    );
    design.add(
        Some(about),
        "Hero",
        NodeData::Bitmap(BitmapNode {
            asset: HERO,
            natural_size: [684, 400],
            local_size: [342.0, 200.0],
            crop: None,
            fit: ImageFitMode::Fill,
            tint: None,
        }),
        |node| {
            node.transform = Transform2D::translation(24.0, 200.0);
            node.constraints = Some(Constraints {
                horizontal: ConstraintH::LeftRight,
                vertical: ConstraintV::Top,
            });
        },
    );
    design.add(
        Some(about),
        "Glow",
        NodeData::Vector(VectorNode {
            path: PathData::rect(0.0, 0.0, 342.0, 120.0),
            fills: vec![Fill::Gradient {
                gradient: Gradient::Linear {
                    start: [0.0, 0.5],
                    end: [1.0, 0.5],
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: hex("#2563EB"),
                        },
                        GradientStop {
                            position: 1.0,
                            color: hex("#9333EA"),
                        },
                    ],
                },
                blend: BlendMode::Normal,
            }]
            .into(),
            corner_radii: Some([16.0, 16.0, 0.0, 0.0]),
            ..VectorNode::default()
        }),
        |node| {
            node.transform = Transform2D::translation(24.0, 420.0);
            node.constraints = Some(Constraints {
                horizontal: ConstraintH::Left,
                vertical: ConstraintV::Bottom,
            });
        },
    );
    design.doc
}

fn options() -> Options {
    Options {
        targets: BTreeSet::from([Target::Web, Target::Native]),
        project_name: "Design System".into(),
        fonts: Vec::new(),
    }
}

fn assets() -> BTreeMap<AssetId, Vec<u8>> {
    BTreeMap::from([(HERO, HERO_BYTES.to_vec())])
}

fn expected_directory(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/expected")
        .join(name)
}

fn read_tree(root: &Path, directory: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            read_tree(root, &path, out);
        } else {
            let relative = path
                .strip_prefix(root)
                .expect("inside the expected directory")
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(
                relative,
                std::fs::read(&path).expect("read an expected file"),
            );
        }
    }
}

/// Compares the generation with `tests/expected/<name>`, or rewrites that
/// directory when `FANTA_CODEGEN_BLESS=1`.
fn check_expected(name: &str, generation: &Generation) {
    let directory = expected_directory(name);
    if std::env::var_os("FANTA_CODEGEN_BLESS").is_some_and(|value| value == "1") {
        if directory.exists() {
            std::fs::remove_dir_all(&directory).expect("clear the expected directory");
        }
        for (path, bytes) in &generation.files {
            let file = directory.join(path);
            std::fs::create_dir_all(file.parent().expect("a parent directory"))
                .expect("create the expected directories");
            std::fs::write(&file, bytes).expect("write an expected file");
        }
        return;
    }
    let mut expected = BTreeMap::new();
    read_tree(&directory, &directory, &mut expected);
    let generated: Vec<&String> = generation.files.keys().collect();
    let stored: Vec<&String> = expected.keys().collect();
    assert_eq!(
        generated, stored,
        "the generated file list differs from tests/expected/{name}; rerun with FANTA_CODEGEN_BLESS=1 once the change is intended"
    );
    for (path, bytes) in &generation.files {
        let stored = &expected[path];
        if bytes == stored {
            continue;
        }
        let generated = String::from_utf8_lossy(bytes);
        let stored = String::from_utf8_lossy(stored);
        let line = generated
            .lines()
            .zip(stored.lines())
            .position(|(left, right)| left != right)
            .unwrap_or_else(|| generated.lines().count().min(stored.lines().count()));
        panic!(
            "{path} differs from tests/expected/{name} at line {}:\n  generated: {:?}\n  expected:  {:?}\nrerun with FANTA_CODEGEN_BLESS=1 once the change is intended",
            line + 1,
            generated.lines().nth(line),
            stored.lines().nth(line)
        );
    }
}

fn file<'a>(generation: &'a Generation, path: &str) -> &'a str {
    std::str::from_utf8(
        generation
            .files
            .get(path)
            .unwrap_or_else(|| panic!("{path} was not generated")),
    )
    .expect("a text file")
}

#[test]
fn the_design_system_generates_the_expected_files() {
    let generation = generate(&design_system(), &assets(), &options(), None).expect("generate");
    check_expected("design-system", &generation);
}

/// R2: the same document gives the same bytes, and nothing depends on the
/// document's own identity or timestamps.
#[test]
fn generation_is_deterministic() {
    let first = generate(&design_system(), &assets(), &options(), None).expect("generate");
    let second = generate(&design_system(), &assets(), &options(), None).expect("generate again");
    assert_eq!(first.files, second.files);
    assert_eq!(first.goldens, second.goldens);
    assert_eq!(first.manifest, second.manifest);
}

/// R3 to R5 (A2, A3): tokens, levels, typed props and pseudo-class styles.
#[test]
fn components_follow_the_design_system() {
    let generation = generate(&design_system(), &assets(), &options(), None).expect("generate");
    let tokens = file(&generation, "theme/tokens.css");
    assert!(
        tokens.contains("--theme-primary: var(--palette-blue-500);"),
        "{tokens}"
    );
    assert!(
        tokens.contains(".theme--dark {\n  --theme-primary: #60A5FA;"),
        "{tokens}"
    );
    assert!(tokens.contains("--theme-body-size: 16px;"), "{tokens}");
    assert!(tokens.contains("--theme-gap: 12px;"), "{tokens}");
    let tailwind = file(&generation, "theme/tailwind.theme.cjs");
    assert!(
        tailwind.contains("\"theme-primary\": \"var(--theme-primary)\""),
        "{tailwind}"
    );
    assert!(
        tailwind.contains("\"theme-radius\": \"var(--theme-radius)\""),
        "{tailwind}"
    );

    let button = file(&generation, "web/src/components/atoms/Button/Button.tsx");
    assert!(button.contains("size?: \"Small\" | \"Large\";"), "{button}");
    assert!(
        button.contains("state?: \"Default\" | \"Hover\";"),
        "{button}"
    );
    assert!(button.contains("label?: string;"), "{button}");
    assert!(button.contains("bg-theme-primary"), "{button}");
    assert!(button.contains("rounded-theme-radius"), "{button}");
    assert!(button.contains("hover:bg-[#1D4ED8]"), "{button}");
    assert!(button.contains("<button"), "{button}");
    let card = file(&generation, "web/src/components/molecules/Card/Card.tsx");
    assert!(card.contains("showGlyph?: boolean;"), "{card}");
    assert!(card.contains("glyph?: ReactNode;"), "{card}");
    assert!(
        card.contains("{showGlyph && (\n        glyph ?? ("),
        "{card}"
    );
    let home = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(home.contains("glyph={<Check />}"), "{home}");
    let header = file(
        &generation,
        "web/src/components/organisms/Header/Header.tsx",
    );
    assert!(header.contains("showGlyph={false}"), "{header}");
    for level in [
        "web/src/components/molecules/Card/Card.tsx",
        "web/src/components/organisms/Header/Header.tsx",
        "web/src/components/templates/PageLayout/PageLayout.tsx",
        "web/src/components/atoms/Icon/Icon.tsx",
        "web/src/components/atoms/Badge/Badge.tsx",
    ] {
        file(&generation, level);
    }
    let stories = file(
        &generation,
        "web/src/components/atoms/Button/Button.stories.tsx",
    );
    for export in [
        "SizeSmallStateDefault",
        "SizeSmallStateHover",
        "SizeLargeStateDefault",
        "SizeLargeStateHover",
        "SizeSmallStateDefaultThemeDark",
    ] {
        assert!(
            stories.contains(&format!("export const {export}: Story")),
            "{export}"
        );
    }
    let golden = generation
        .goldens
        .iter()
        .find(|golden| golden.story == "atoms-button--size-small-state-default-theme-dark")
        .expect("the dark golden of the default button");
    assert_eq!(golden.modes.len(), 1);
    assert_eq!(golden.scale, 1.0);
}

/// R9: screens compose components, and navigation becomes routes.
#[test]
fn screens_link_their_routes() {
    let generation = generate(&design_system(), &assets(), &options(), None).expect("generate");
    let home = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(
        home.contains("onClick={() => navigate(\"/about\")}"),
        "{home}"
    );
    assert!(home.contains("<Header"), "{home}");
    let routes = file(&generation, "web/src/app/routes.ts");
    assert!(
        routes.contains("{ path: \"/\", screen: \"Home\" }"),
        "{routes}"
    );
    assert!(
        routes.contains("{ path: \"/about\", screen: \"About\" }"),
        "{routes}"
    );
    let screen = generation
        .manifest
        .screens
        .iter()
        .find(|screen| screen.name == "Home")
        .expect("the Home screen");
    assert_eq!(screen.route, "/");
    assert!(screen.links.iter().all(|link| link.to == "/about"));
    assert_eq!(screen.links.len(), 3, "two of its own and the header's");
    // The header's link is inside the component, so the flow test clicks the
    // element the component renders.
    let header = file(
        &generation,
        "web/src/components/organisms/Header/Header.tsx",
    );
    let inherited = &screen.links[2].node;
    assert!(
        header.contains(&format!("data-fanta-id=\"{inherited}\"")),
        "{header}"
    );
}

/// A click on a component's root is clicked where the screen shows it: the
/// instance's `data-fanta-id` replaces the root's, whether the instance
/// renders the component or is written out in place.
#[test]
fn links_on_a_component_root_name_the_instance() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let settings = design.frame(Some(app), "Settings", screen_frame(), |node| {
        node.transform = Transform2D::translation(500.0, 0.0)
    });
    let root = design.frame(
        Some(components),
        "Back",
        GroupNode {
            clip_size: Some([80.0, 40.0]),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| node.reactions.push(click(home, 9200)),
    );
    let label = design.text(
        root,
        "Label",
        text(
            "Back",
            [40.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let back = ComponentId::from_u128(5100);
    design.define(ComponentDef::new(back, root, "Back"));
    let rendered = design.instance(settings, "Back", back, [80.0, 40.0], |_, _| {});
    // An override no property exposes writes this one out in place, and it
    // repeats the root's reaction, as an imported instance can.
    let inlined = design.instance(settings, "Close", back, [80.0, 40.0], |node, instance| {
        node.transform = Transform2D::translation(0.0, 60.0);
        node.reactions.push(click(home, 9201));
        instance.overrides.push(Override {
            target_path: std::iter::once(label).collect(),
            target_prop: BoundProp::TextContent,
            value: OverrideValue::Text {
                value: "Close".into(),
            },
        });
    });
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    assert!(
        generation
            .findings
            .iter()
            .any(|finding| finding.code == INSTANCE_INLINED
                && finding.node == Some(inlined.to_string())),
        "{:?}",
        generation.findings
    );
    let screen = generation
        .manifest
        .screens
        .iter()
        .find(|screen| screen.name == "Settings")
        .expect("the Settings screen");
    let links: Vec<(&str, &str)> = screen
        .links
        .iter()
        .map(|link| (link.node.as_str(), link.to.as_str()))
        .collect();
    let (rendered, inlined) = (rendered.to_string(), inlined.to_string());
    assert_eq!(
        links.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([(rendered.as_str(), "/"), (inlined.as_str(), "/")]),
        "each instance once, never the master's root {root}"
    );
    assert_eq!(links.len(), 2, "{links:?}");
    let settings = file(&generation, "web/src/screens/Settings/Settings.tsx");
    for (node, _) in links {
        assert!(
            settings.contains(&format!("data-fanta-id=\"{node}\"")),
            "{settings}"
        );
    }
}

/// R13 (A9) and the findings that explain what code cannot match.
#[test]
fn findings_name_the_nodes() {
    let generation = generate(&design_system(), &assets(), &options(), None).expect("generate");
    let codes: BTreeSet<&str> = generation
        .findings
        .iter()
        .map(|finding| finding.code.as_str())
        .collect();
    for code in [CONTRAST, TARGET_SIZE, VARIANT_SWITCH, INSTANCE_INLINED] {
        assert!(codes.contains(code), "{code} in {:#?}", generation.findings);
    }
    let contrast = generation
        .findings
        .iter()
        .find(|finding| finding.code == CONTRAST)
        .expect("a contrast finding");
    assert!(contrast.message.contains("4.5:1"), "{contrast:?}");
    assert_eq!(generation.manifest.findings, generation.findings);
}

#[test]
fn a_text_set_to_nothing_is_a_finding() {
    let mut doc = design_system();
    let instances: Vec<NodeId> = doc
        .scene
        .roots()
        .iter()
        .flat_map(|root| doc.scene.descendants_of(*root))
        .collect();
    let mut emptied = Vec::new();
    for id in instances {
        if let Some(node) = doc.scene.get_mut(id)
            && let NodeData::Instance(instance) = &mut node.data
        {
            for value in instance.prop_values.values_mut() {
                if let VarValue::String { value } = value {
                    value.clear();
                    emptied.push(id.to_string());
                }
            }
        }
    }
    let findings = generate(&doc, &assets(), &options(), None)
        .expect("generate")
        .findings;
    assert!(
        findings.iter().any(|finding| finding.code == TEXT_EMPTY
            && finding
                .node
                .as_ref()
                .is_some_and(|node| emptied.contains(node))),
        "{emptied:?}: {findings:#?}"
    );
}

struct StubRender;

impl WebRenderSource for StubRender {
    fn design_bounds(&self, _root: NodeId) -> Option<Bounds> {
        None
    }

    fn raster(&self, _node: NodeId) -> Option<WebRaster> {
        Some(WebRaster {
            bytes: b"\x89PNG\r\n\x1a\nraster".to_vec(),
            bounds: Bounds::from_xywh(-2.0, -2.0, 104.0, 24.0),
        })
    }

    fn outline(&self, _node: NodeId) -> Option<PathData> {
        None
    }
}

/// R7: what Tailwind cannot express is the engine's image, with a finding.
#[test]
fn text_on_a_path_is_rasterized() {
    let mut doc = design_system();
    let about = doc
        .scene
        .roots()
        .iter()
        .flat_map(|root| doc.scene.descendants_of(*root))
        .find(|id| doc.scene.get(*id).is_some_and(|node| node.name == "About"))
        .expect("the About screen");
    let mut node = CanvasNode::new(NodeData::TextPath(TextPathNode::new(
        PathData::rect(0.0, 0.0, 100.0, 20.0),
        "Curved",
    )));
    node.id = NodeId::from_u128(9000);
    node.name = "Curve".into();
    node.parent = Some(about);
    node.index = doc.scene.next_child_index(Some(about));
    doc.apply(Operation::create_node(node))
        .expect("add the text path");

    let generation = generate(&doc, &assets(), &options(), Some(&StubRender)).expect("generate");
    assert!(
        generation
            .files
            .contains_key("web/src/assets/raster-curve.png")
    );
    let about = file(&generation, "web/src/screens/About/About.tsx");
    assert!(
        about.contains("import rasterCurveImage from \"../../assets/raster-curve.png\";"),
        "{about}"
    );
    assert!(about.contains("src={rasterCurveImage}"), "{about}");
    let curve = NodeId::from_u128(9000).to_string();
    assert!(
        generation
            .findings
            .iter()
            .any(|finding| finding.code == RASTERIZED
                && finding.node.as_deref() == Some(curve.as_str())),
        "{:#?}",
        generation.findings
    );
}

/// R8: each face the caller supplies is copied under `theme/fonts/`, hashed
/// in the manifest and declared with `@font-face` in `tokens.css`.
#[test]
fn supplied_fonts_are_copied_and_declared() {
    let options = Options {
        fonts: vec![FontFace {
            family: "Brand Sans".into(),
            weight: 700,
            italic: true,
            file: "brand-sans.ttf".into(),
            bytes: b"font bytes".to_vec(),
        }],
        ..options()
    };
    let generation = generate(&design_system(), &assets(), &options, None).expect("generate");
    assert_eq!(
        generation.files.get("theme/fonts/brand-sans.ttf"),
        Some(&b"font bytes".to_vec())
    );
    assert!(
        generation
            .manifest
            .files
            .contains_key("theme/fonts/brand-sans.ttf")
    );
    let css = String::from_utf8_lossy(&generation.files["theme/tokens.css"]).into_owned();
    assert!(
        css.contains(
            "@font-face {\n  font-family: 'Brand Sans';\n  src: url(\"fonts/brand-sans.ttf\");\n  font-weight: 700;\n  font-style: italic;\n}\n"
        ),
        "{css}"
    );
}

/// ADR 0040: the workspace installs with `npm ci`, which refuses a lockfile
/// out of step with the manifests, so the lockfile names the generated
/// packages and locks every version they pin.
#[test]
fn the_lockfile_locks_the_pinned_versions() {
    let options = Options {
        project_name: "Acme App".into(),
        ..options()
    };
    let generation = generate(&design_system(), &assets(), &options, None).expect("generate");
    let json = |path: &str| -> serde_json::Value {
        serde_json::from_str(file(&generation, path)).expect("a JSON file")
    };
    let (root, lock) = (json("package.json"), json("package-lock.json"));
    assert_eq!(lock["name"], root["name"]);
    let packages = &lock["packages"];
    assert_eq!(packages[""]["name"], root["name"]);
    assert_eq!(packages[""]["workspaces"], root["workspaces"]);
    for (folder, name) in [("web", "acme-app-web"), ("native", "acme-app-native")] {
        let package = json(&format!("{folder}/package.json"));
        assert_eq!(package["name"], name);
        assert_eq!(packages[folder]["name"], name);
        assert_eq!(
            packages[format!("node_modules/{name}").as_str()]["resolved"],
            folder
        );
        for group in ["dependencies", "devDependencies"] {
            assert_eq!(packages[folder][group], package[group], "{folder} {group}");
            let pins = package[group].as_object().expect("pinned versions");
            assert!(!pins.is_empty(), "{folder} {group}");
            for (dependency, version) in pins {
                // npm hoists a dependency unless another version is in the way.
                let locked = packages
                    .get(format!("{folder}/node_modules/{dependency}").as_str())
                    .or_else(|| packages.get(format!("node_modules/{dependency}").as_str()));
                assert_eq!(
                    locked.map(|entry| &entry["version"]),
                    Some(version),
                    "{folder}: {dependency}"
                );
            }
        }
    }
}

/// A workspace with one package lists only it. The lockfile of both still
/// installs it: `npm ci` skips a package the workspace does not have.
#[test]
fn a_single_target_workspace_lists_its_package() {
    for (target, kept, left_out) in [
        (Target::Web, "web", "native"),
        (Target::Native, "native", "web"),
    ] {
        let options = Options {
            targets: BTreeSet::from([target]),
            ..options()
        };
        let generation = generate(&design_system(), &assets(), &options, None).expect("generate");
        let root: serde_json::Value =
            serde_json::from_str(file(&generation, "package.json")).expect("a JSON file");
        assert_eq!(root["workspaces"], serde_json::json!([kept]));
        assert_eq!(
            root["scripts"]["storybook"],
            format!("npm run storybook --workspace={kept}")
        );
        let prefix = |folder: &str| format!("{folder}/");
        assert!(
            generation
                .files
                .keys()
                .any(|path| path.starts_with(&prefix(kept)))
        );
        assert!(
            !generation
                .files
                .keys()
                .any(|path| path.starts_with(&prefix(left_out))),
            "nothing under {left_out}/"
        );
        assert!(generation.files.contains_key("package-lock.json"));
    }
}

/// R16 (T4): the React Native package has the web package's components and
/// screens as React Native elements: pressables with a role, test ids, links
/// that push Expo Router routes, a route per screen, and NativeWind's
/// stylesheet with the theme's variables and mode classes.
#[test]
fn native_code_uses_react_native_elements() {
    let generation = generate(&design_system(), &assets(), &options(), None).expect("generate");
    let button = file(&generation, "native/src/components/atoms/Button/Button.tsx");
    for expected in [
        "import { Pressable, Text } from \"react-native\";",
        "ComponentPropsWithoutRef<typeof Pressable>",
        "<Pressable\n      role=\"button\"\n      testID={ids[0]}\n      {...props}",
        "<Text\n        testID={ids[1]}",
    ] {
        assert!(button.contains(expected), "{expected} in {button}");
    }
    assert!(!button.contains("data-fanta-id"), "{button}");
    let home = file(&generation, "native/src/screens/Home/Home.tsx");
    assert!(
        home.contains("import { router } from \"expo-router\";"),
        "{home}"
    );
    assert!(
        home.contains("onPress={() => router.push(\"/about\")}"),
        "{home}"
    );
    let header = file(
        &generation,
        "native/src/components/organisms/Header/Header.tsx",
    );
    assert!(
        header.contains("role=\"button\"") && header.contains("onPress="),
        "a clickable text presses: {header}"
    );
    assert_eq!(
        file(&generation, "native/app/index.tsx"),
        "import { Home } from \"../src/screens/Home/Home\";\n\nexport default Home;\n"
    );
    assert_eq!(
        file(&generation, "native/app/about.tsx"),
        "import { About } from \"../src/screens/About/About\";\n\nexport default About;\n"
    );
    let icon = file(&generation, "native/src/components/atoms/Icon/Icon.tsx");
    assert!(
        icon.contains("import { Path, Svg } from \"../../../lib/svg\";"),
        "{icon}"
    );
    let about = file(&generation, "native/src/screens/About/About.tsx");
    for expected in [
        "source={heroImage}",
        "resizeMode=\"cover\"",
        "role=\"img\"",
        "aria-label=\"Hero\"",
    ] {
        assert!(about.contains(expected), "{expected} in {about}");
    }
    let css = file(&generation, "native/global.css");
    assert!(
        css.starts_with("@tailwind base;\n@tailwind components;\n@tailwind utilities;\n"),
        "{css}"
    );
    assert!(css.contains(".theme--dark {"), "{css}");
    assert!(css.contains("--theme-body-line-height: 1.5em;"), "{css}");
    assert!(!css.contains("@font-face"), "{css}");
    assert!(
        file(&generation, "theme/tokens.css").contains("--theme-body-line-height: 1.5;"),
        "the web keeps the unitless line height"
    );
    let stories = file(
        &generation,
        "native/src/components/atoms/Button/Button.stories.tsx",
    );
    assert!(
        stories.starts_with(
            "import type { Meta, StoryObj } from \"@storybook/react-native-web-vite\";"
        ),
        "{stories}"
    );
    assert_eq!(
        generation.files[NATIVE_STORIES_FILE],
        generation.files[STORIES_FILE]
    );
    let entry = generation
        .manifest
        .components
        .iter()
        .find(|component| component.name == "Button")
        .expect("the Button component");
    for path in [
        "web/src/components/atoms/Button/Button.tsx",
        "native/src/components/atoms/Button/Button.tsx",
    ] {
        assert!(entry.files.iter().any(|file| file == path), "{entry:?}");
    }
}

/// The React Native fallbacks (spec 0019 design and R7): what React Native
/// cannot composite, here a blend mode, is the engine's image there, with a
/// finding, while the web keeps its classes; a gradient is React Native's own
/// `backgroundImage`. A clickable image stays a named pressable that
/// navigates.
#[test]
fn native_draws_what_nativewind_cannot_as_images() {
    let mut doc = design_system();
    let screen = |name: &str| {
        doc.scene
            .roots()
            .iter()
            .flat_map(|root| doc.scene.descendants_of(*root))
            .find(|id| doc.scene.get(*id).is_some_and(|node| node.name == name))
            .expect("a screen")
    };
    let (about, home) = (screen("About"), screen("Home"));
    let mut node = CanvasNode::new(NodeData::Group(GroupNode {
        clip_size: Some([100.0, 20.0]),
        background: Some(Fill::solid(Color::BLACK)),
        ..GroupNode::default()
    }));
    node.id = NodeId::from_u128(9100);
    node.name = "Shade".into();
    node.blend_mode = BlendMode::Multiply;
    node.reactions.push(click(home, 9101));
    node.parent = Some(about);
    node.index = doc.scene.next_child_index(Some(about));
    doc.apply(Operation::create_node(node))
        .expect("add the blended layer");

    let generation = generate(&doc, &assets(), &options(), Some(&StubRender)).expect("generate");
    let web = file(&generation, "web/src/screens/About/About.tsx");
    assert!(web.contains("mix-blend-multiply"), "{web}");
    assert!(web.contains("linear-gradient"), "{web}");
    assert!(
        !generation
            .files
            .contains_key("web/src/assets/raster-shade.png")
    );
    assert!(
        web.contains("type=\"button\"\n        aria-label=\"Shade\""),
        "{web}"
    );
    let native = file(&generation, "native/src/screens/About/About.tsx");
    assert!(!native.contains("mix-blend"), "{native}");
    assert!(
        native.contains("<Pressable\n        role=\"button\"\n        aria-label=\"Shade\""),
        "{native}"
    );
    assert!(
        native.contains("onPress={() => router.push(\"/\")}"),
        "{native}"
    );
    assert!(
        native.contains(
            "style={{ backgroundImage: \"linear-gradient(90deg, #2563EB 0%, #9333EA 100%)\" }}"
        ),
        "{native}"
    );
    assert!(
        native.contains("import rasterShadeImage from \"../../assets/raster-shade.png\";"),
        "{native}"
    );
    assert!(
        generation
            .files
            .contains_key("native/src/assets/raster-shade.png")
    );
    let shade = NodeId::from_u128(9100).to_string();
    assert!(
        generation
            .findings
            .iter()
            .any(|finding| finding.code == RASTERIZED
                && finding.node.as_deref() == Some(shade.as_str())
                && finding.message.starts_with("On React Native")),
        "{:#?}",
        generation.findings
    );
}

/// React Native has no grid: on React Native a grid frame is a column of flex
/// rows with each child in its row, while the web keeps CSS grid.
#[test]
fn native_grids_become_rows_of_flex_boxes() {
    let mut design = Design::new();
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let tiles = design.frame(
        Some(home),
        "Tiles",
        GroupNode {
            clip_size: Some([108.0, 58.0]),
            auto_layout: Some(AutoLayout {
                mode: LayoutMode::Grid,
                ..AutoLayout::default()
            }),
            grid: Some(GridLayout {
                columns: vec![GridTrack::Fixed { size: 50.0 }; 2],
                rows: vec![GridTrack::Fixed { size: 25.0 }; 2],
                column_gap: 8.0,
                row_gap: 8.0,
            }),
            ..GroupNode::default()
        },
        |_| {},
    );
    for (index, (column, row)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
        design.frame(
            Some(tiles),
            &format!("Tile {index}"),
            GroupNode {
                clip_size: Some([50.0, 25.0]),
                background: Some(Fill::solid(Color::BLACK)),
                ..GroupNode::default()
            },
            |node| {
                node.layout_child = Some(LayoutChild {
                    grid: Some(GridCell {
                        column,
                        row,
                        ..GridCell::default()
                    }),
                    ..LayoutChild::default()
                })
            },
        );
    }
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");
    let web = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(web.contains("grid grid-cols-[50px_50px]"), "{web}");
    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    assert!(!native.contains("grid"), "{native}");
    assert!(native.contains("flex-col gap-y-[8px]"), "{native}");
    assert_eq!(
        native.matches("flex-row gap-x-[8px]").count(),
        2,
        "two rows: {native}"
    );
    assert!(
        !generation
            .findings
            .iter()
            .any(|finding| finding.message.contains("rows of flex boxes")),
        "a full grid of single cells keeps its layout: {:#?}",
        generation.findings
    );
}

fn blue_to_purple() -> Fill {
    Fill::Gradient {
        gradient: Gradient::Linear {
            start: [0.0, 0.5],
            end: [1.0, 0.5],
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: hex("#2563EB"),
                },
                GradientStop {
                    position: 1.0,
                    color: hex("#9333EA"),
                },
            ],
        },
        blend: BlendMode::Normal,
    }
}

fn shadow(kind: ShadowKind, color: Color, blur: f64, offset_y: f64) -> Shadow {
    Shadow {
        kind,
        color,
        blur,
        spread: 0.0,
        offset: [0.0, offset_y],
        show_behind_node: false,
    }
}

/// A node's own paint that NativeWind cannot map onto a device (a gradient,
/// an inner shadow) is drawn by React Native from its CSS text, so the node
/// keeps its children: the instance with its prop, the link and the text
/// under a gradient stay code, and nothing becomes the engine's image.
#[test]
fn native_paint_keeps_the_content_under_it_live() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let app = design.page("App", GroupNode::default());
    let home = design.frame(
        Some(app),
        "Home",
        GroupNode {
            clip_size: Some([390.0, 844.0]),
            background: Some(blue_to_purple()),
            ..GroupNode::default()
        },
        |_| {},
    );
    let about = design.frame(Some(app), "About", screen_frame(), |node| {
        node.transform = Transform2D::translation(500.0, 0.0)
    });
    let promo_root = design.frame(
        Some(components),
        "Promo",
        GroupNode {
            clip_size: Some([200.0, 60.0]),
            background: Some(blue_to_purple()),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |_| {},
    );
    let promo_title = design.text(
        promo_root,
        "Title",
        text(
            "Promo title",
            [100.0, 24.0],
            style(16.0, 500, Color::WHITE),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let promo = ComponentId::from_u128(5400);
    let mut def = ComponentDef::new(promo, promo_root, "Promo");
    def.props
        .push(text_prop(9400, "Title", "Promo title", promo_title));
    design.define(def);
    design.instance(home, "Promo", promo, [200.0, 60.0], |_, instance| {
        instance.prop_values.insert(
            ComponentPropId::from_u128(9400),
            VarValue::String {
                value: "Big sale".into(),
            },
        );
    });
    let panel = design.frame(
        Some(home),
        "Panel",
        GroupNode {
            clip_size: Some([200.0, 48.0]),
            background: Some(Fill::solid(Color::WHITE)),
            auto_layout: Some(row([12.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| {
            node.transform = Transform2D::translation(0.0, 200.0);
            node.reactions.push(click(about, 9401));
            node.effects
                .push(shadow(ShadowKind::Inner, Color::rgba(0, 0, 0, 64), 4.0, 2.0));
        },
    );
    design.text(
        panel,
        "Label",
        text(
            "Continue",
            [80.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let generation =
        generate(&design.doc, &BTreeMap::new(), &options(), Some(&StubRender)).expect("generate");

    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    for expected in [
        "style={{ backgroundImage: \"linear-gradient(90deg, #2563EB 0%, #9333EA 100%)\" }}",
        "<Promo",
        "title=\"Big sale\"",
        "onPress={() => router.push(\"/about\")}",
        "style={{ boxShadow: \"inset 0px 2px 4px 0px rgba(0, 0, 0, 0.251)\" }}",
        "Continue",
    ] {
        assert!(native.contains(expected), "{expected} in {native}");
    }
    let promo = file(&generation, "native/src/components/atoms/Promo/Promo.tsx");
    assert!(promo.contains("{title}"), "{promo}");
    assert!(promo.contains("backgroundImage: "), "{promo}");
    assert!(
        !generation.files.keys().any(|path| path.contains("raster-")),
        "nothing is the engine's image"
    );
    assert!(
        !generation
            .findings
            .iter()
            .any(|finding| finding.code == RASTERIZED),
        "{:#?}",
        generation.findings
    );
    let web = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(
        web.contains("[background-image:linear-gradient(90deg,_#2563EB_0%,_#9333EA_100%)]"),
        "{web}"
    );
    assert!(
        web.contains("shadow-[inset_0px_2px_4px_0px_rgba(0,_0,_0,_0.251)]"),
        "{web}"
    );
}

/// What React Native cannot composite over a subtree (a blend mode) is one
/// engine image there. The image keeps the box the canvas gives it, a button
/// drawn so reads the text it shows, and every link and component property
/// inside it is listed as lost.
#[test]
fn native_images_of_a_subtree_list_what_they_lose() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let about = design.frame(Some(app), "About", screen_frame(), |node| {
        node.transform = Transform2D::translation(500.0, 0.0)
    });
    let tag_root = design.frame(
        Some(components),
        "Tag",
        GroupNode {
            clip_size: Some([120.0, 40.0]),
            background: Some(Fill::solid(Color::WHITE)),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| node.blend_mode = BlendMode::Multiply,
    );
    let tag_label = design.text(
        tag_root,
        "Label",
        text(
            "Sale",
            [40.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let more = design.text(
        tag_root,
        "More",
        text(
            "More",
            [40.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |node| node.reactions.push(click(about, 9501)),
    );
    let tag = ComponentId::from_u128(5500);
    let mut def = ComponentDef::new(tag, tag_root, "Tag");
    def.props.push(text_prop(9500, "Label", "Sale", tag_label));
    design.define(def);
    let cta = design.frame(
        Some(home),
        "Call to action",
        GroupNode {
            clip_size: Some([120.0, 48.0]),
            background: Some(Fill::solid(Color::BLACK)),
            auto_layout: Some(row([12.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| {
            node.blend_mode = BlendMode::Multiply;
            node.reactions.push(click(about, 9502));
        },
    );
    design.text(
        cta,
        "Label",
        text(
            "Continue",
            [80.0, 24.0],
            style(16.0, 500, Color::WHITE),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let generation =
        generate(&design.doc, &BTreeMap::new(), &options(), Some(&StubRender)).expect("generate");

    let native_tag = file(&generation, "native/src/components/atoms/Tag/Tag.tsx");
    assert!(
        native_tag.contains("cn(\"relative w-[120px] h-[40px]\", className)"),
        "the hugging root keeps its box: {native_tag}"
    );
    let native_home = file(&generation, "native/src/screens/Home/Home.tsx");
    assert!(
        native_home.contains("role=\"button\"\n        aria-label=\"Continue\""),
        "{native_home}"
    );
    let lost = |node: NodeId, code: &str| {
        generation.findings.iter().any(|finding| {
            finding.node == Some(node.to_string())
                && finding.code == code
                && finding.message.starts_with("On React Native")
                && finding.message.contains("\"Tag\"")
        })
    };
    assert!(
        lost(tag_label, PROPERTY_UNSUPPORTED),
        "{:#?}",
        generation.findings
    );
    assert!(
        lost(more, INTERACTION_UNSUPPORTED),
        "{:#?}",
        generation.findings
    );
    let web_tag = file(&generation, "web/src/components/atoms/Tag/Tag.tsx");
    assert!(web_tag.contains("{label}"), "the web keeps them: {web_tag}");
}

struct RecordingRender(std::cell::RefCell<Vec<NodeId>>);

impl WebRenderSource for RecordingRender {
    fn design_bounds(&self, _root: NodeId) -> Option<Bounds> {
        None
    }

    fn raster(&self, node: NodeId) -> Option<WebRaster> {
        self.0.borrow_mut().push(node);
        Some(WebRaster {
            bytes: b"\x89PNG\r\n\x1a\nraster".to_vec(),
            bounds: Bounds::from_xywh(0.0, 0.0, 60.0, 24.0),
        })
    }

    fn outline(&self, _node: NodeId) -> Option<PathData> {
        None
    }
}

/// The engine draws scene nodes: inside an instance written out in place it
/// would draw the master, without the instance's overrides. So there React
/// Native keeps the classes, and the finding names the instance.
#[test]
fn native_images_never_stand_in_for_an_inlined_instance() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let root = design.frame(
        Some(components),
        "Back",
        GroupNode {
            clip_size: Some([80.0, 40.0]),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |_| {},
    );
    let label_box = design.frame(
        Some(root),
        "Label box",
        GroupNode {
            clip_size: Some([60.0, 24.0]),
            auto_layout: Some(row([0.0; 4], 0.0)),
            ..GroupNode::default()
        },
        |node| node.blend_mode = BlendMode::Multiply,
    );
    let label = design.text(
        label_box,
        "Label",
        text(
            "Back",
            [40.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let back = ComponentId::from_u128(5600);
    design.define(ComponentDef::new(back, root, "Back"));
    let inlined = design.instance(home, "Close", back, [80.0, 40.0], |_, instance| {
        instance.overrides.push(Override {
            target_path: [label_box, label].into_iter().collect(),
            target_prop: BoundProp::TextContent,
            value: OverrideValue::Text {
                value: "Close".into(),
            },
        });
    });
    let render = RecordingRender(std::cell::RefCell::new(Vec::new()));
    let generation =
        generate(&design.doc, &BTreeMap::new(), &options(), Some(&render)).expect("generate");

    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    assert!(native.contains("Close"), "{native}");
    assert!(!native.contains("raster"), "{native}");
    assert_eq!(
        render
            .0
            .borrow()
            .iter()
            .filter(|node| **node == label_box)
            .count(),
        1,
        "only the component's own tree is drawn by the engine"
    );
    assert!(
        generation.findings.iter().any(|finding| {
            finding.node == Some(inlined.to_string())
                && finding.code == APPROXIMATED
                && finding.message.contains("written out in place")
        }),
        "{:#?}",
        generation.findings
    );
}

/// A device draws no box-shadow ring and one outer shadow at most through
/// NativeWind. So on React Native a stroke is a border, which the padding
/// and the positioned children make room for, and a shadow list NativeWind
/// cannot map is React Native's own `boxShadow`, while the web keeps rings.
#[test]
fn native_strokes_are_borders_and_shadows_are_react_native_styles() {
    let mut design = Design::new();
    let (theme, modes) = design.collection(8000, "Theme", &[(8001, "Light"), (8002, "Dark")]);
    let line = design.variable(
        8010,
        theme,
        "Line",
        VariableType::Color,
        vec![
            (
                modes[0],
                VarValue::Color {
                    value: hex("#E5E7EB"),
                },
            ),
            (
                modes[1],
                VarValue::Color {
                    value: hex("#374151"),
                },
            ),
        ],
    );
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let field = design.frame(
        Some(home),
        "Field",
        GroupNode {
            clip_size: Some([200.0, 48.0]),
            strokes: vec![Stroke {
                align: StrokeAlign::Inside,
                ..Stroke::solid(hex("#E5E7EB"), 2.0)
            }]
            .into(),
            auto_layout: Some(row([12.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |node| {
            node.bindings
                .insert(BoundProp::StrokeColor { index: 0 }, line);
        },
    );
    design.text(
        field,
        "Value",
        text(
            "Value",
            [60.0, 24.0],
            style(16.0, 400, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let panel = design.frame(
        Some(home),
        "Panel",
        GroupNode {
            clip_size: Some([200.0, 100.0]),
            strokes: vec![Stroke::solid(Color::BLACK, 4.0)].into(),
            ..GroupNode::default()
        },
        |node| {
            node.transform = Transform2D::translation(0.0, 100.0);
            node.effects.extend([
                shadow(ShadowKind::Inner, Color::rgba(0, 0, 0, 64), 4.0, 2.0),
                shadow(ShadowKind::Drop, Color::rgba(0, 0, 0, 31), 2.0, 1.0),
                shadow(ShadowKind::Drop, Color::BLACK, 8.0, 4.0),
            ]);
        },
    );
    design.text(
        panel,
        "Note",
        text(
            "Note",
            [40.0, 24.0],
            style(16.0, 400, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |node| node.transform = Transform2D::translation(10.0, 20.0),
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let web = file(&generation, "web/src/screens/Home/Home.tsx");
    for expected in [
        "p-[12px]",
        "shadow-[inset_0_0_0_2px_var(--theme-line)]",
        "left-[10px] top-[20px]",
    ] {
        assert!(web.contains(expected), "{expected} in {web}");
    }
    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    for expected in [
        "p-[10px]",
        "border-[2px] border-theme-line",
        "border-[4px] border-[#000000]",
        // Inside the panel's 4 px border.
        "left-[6px] top-[16px]",
        "style={{ boxShadow: \"inset 0px 2px 4px 0px rgba(0, 0, 0, 0.251), 0px 1px 2px 0px rgba(0, 0, 0, 0.122), 0px 4px 8px 0px #000000\" }}",
    ] {
        assert!(native.contains(expected), "{expected} in {native}");
    }
    assert!(!native.contains("shadow-["), "{native}");
    assert!(
        generation.findings.iter().any(|finding| {
            finding.node == Some(panel.to_string())
                && finding.code == APPROXIMATED
                && finding.message.contains("centered or outside stroke")
        }),
        "{:#?}",
        generation.findings
    );
}

fn grid(columns: Vec<GridTrack>, rows: Vec<GridTrack>) -> GroupNode {
    GroupNode {
        clip_size: Some([108.0, 91.0]),
        auto_layout: Some(AutoLayout {
            mode: LayoutMode::Grid,
            ..AutoLayout::default()
        }),
        grid: Some(GridLayout {
            columns,
            rows,
            column_gap: 8.0,
            row_gap: 8.0,
        }),
        ..GroupNode::default()
    }
}

/// On React Native each row track is a row, and each row holding a child has
/// a box per column track: a narrow child leaves the next cell in its
/// column, an empty row keeps its height, the engine's cell holds a child
/// that names none, and only the grid's own element carries its test id.
/// Auto-sized columns over several rows cannot line up there, with a finding.
#[test]
fn native_grid_cells_keep_their_tracks() {
    let mut design = Design::new();
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let tiles = design.frame(
        Some(home),
        "Tiles",
        grid(
            vec![GridTrack::Fixed { size: 50.0 }; 2],
            vec![GridTrack::Fixed { size: 25.0 }; 3],
        ),
        |_| {},
    );
    for (index, (column, row, width)) in [(0, 0, 30.0), (1, 0, 50.0), (0, 2, 50.0), (1, 2, 50.0)]
        .into_iter()
        .enumerate()
    {
        design.frame(
            Some(tiles),
            &format!("Tile {index}"),
            GroupNode {
                clip_size: Some([width, 25.0]),
                background: Some(Fill::solid(Color::BLACK)),
                ..GroupNode::default()
            },
            |node| {
                node.layout_child = Some(LayoutChild {
                    grid: Some(GridCell {
                        column,
                        row,
                        ..GridCell::default()
                    }),
                    ..LayoutChild::default()
                })
            },
        );
    }
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");
    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    assert_eq!(
        native.matches(&format!("testID=\"{tiles}\"")).count(),
        1,
        "{native}"
    );
    assert_eq!(
        native
            .matches("\"flex-row gap-x-[8px] items-stretch shrink-0 h-[25px]\"")
            .count(),
        3,
        "a row per track, the empty one too: {native}"
    );
    assert_eq!(
        native
            .matches("\"flex-col items-start shrink-0 w-[50px]\"")
            .count(),
        4,
        "a box per column in the two rows with children: {native}"
    );
    assert!(
        !generation
            .findings
            .iter()
            .any(|finding| finding.message.contains("rows of boxes")),
        "fixed tracks keep the layout: {:#?}",
        generation.findings
    );

    let mut design = Design::new();
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let list = design.frame(
        Some(home),
        "List",
        grid(
            vec![GridTrack::Hug, GridTrack::Fixed { size: 40.0 }],
            vec![GridTrack::Hug],
        ),
        |_| {},
    );
    let mut items = Vec::new();
    for index in 0..3 {
        items.push(design.frame(
            Some(list),
            &format!("Item {index}"),
            GroupNode {
                clip_size: Some([20.0 + 10.0 * f64::from(index), 20.0]),
                background: Some(Fill::solid(Color::BLACK)),
                ..GroupNode::default()
            },
            |_| {},
        ));
    }
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");
    let native = file(&generation, "native/src/screens/Home/Home.tsx");
    let item = |id: NodeId| {
        native
            .find(&format!("testID=\"{id}\""))
            .unwrap_or_else(|| panic!("{id} in {native}"))
    };
    let second_row = native
        .rfind("\"flex-row gap-x-[8px] items-stretch shrink-0 h-fit\"")
        .expect("a second row");
    assert!(
        item(items[1]) < second_row && item(items[2]) > second_row,
        "auto-placed row by row: {native}"
    );
    assert!(
        generation.findings.iter().any(|finding| {
            finding.node == Some(list.to_string()) && finding.message.contains("rows of boxes")
        }),
        "{:#?}",
        generation.findings
    );
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a JSON string")
}

/// Design names reach the code only as string literals: an axis name with
/// template-literal syntax, and a layer name with a double quote.
#[test]
fn design_names_stay_string_literals() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let axis = "$${{globalThis.pwned=1}`\\";
    design.variant_set(
        components,
        900,
        "Chip",
        set_frame(),
        &[axis],
        &[&["A"], &["B"]],
        |design, set, name, _, index| {
            let fill = if index == 0 {
                Color::WHITE
            } else {
                Color::BLACK
            };
            member_root(design, set, name, index, fill)
        },
    );
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let photo = AssetId::from_u128(7100);
    design.add(
        Some(home),
        "MacBook 16\" hero",
        NodeData::Bitmap(BitmapNode {
            asset: photo,
            natural_size: [10, 10],
            local_size: [100.0, 100.0],
            crop: None,
            fit: ImageFitMode::Fill,
            tint: None,
        }),
        |_| {},
    );
    let assets = BTreeMap::from([(photo, HERO_BYTES.to_vec())]);
    let generation = generate(&design.doc, &assets, &options(), None).expect("generate");

    let chip = file(&generation, "web/src/components/atoms/Chip/Chip.tsx");
    let outside_literals = [format!("{axis}="), format!("{axis}=A"), format!("{axis}=B")]
        .iter()
        .fold(chip.to_owned(), |source, literal| {
            source.replace(&quoted(literal), "")
        });
    assert!(!outside_literals.contains("pwned="), "{chip}");
    let key = format!(
        "fantaMembers[{} + globalThisPwned1] ?? 0",
        quoted(&format!("{axis}="))
    );
    assert!(chip.contains(&key), "{key} in {chip}");
    let home = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(home.contains(r#"alt={"MacBook 16\" hero"}"#), "{home}");
}

/// Names that differ only in case, and names the generated files declare
/// themselves, get folders, story ids and identifiers of their own.
#[test]
fn names_never_collide() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    for (index, name) in ["Button", "BUTTON", "Meta"].into_iter().enumerate() {
        let root = design.frame(
            Some(components),
            name,
            GroupNode {
                clip_size: Some([40.0, 40.0]),
                ..GroupNode::default()
            },
            |node| node.transform = Transform2D::translation(index as f64 * 50.0, 0.0),
        );
        design.define(ComponentDef::new(
            ComponentId::from_u128(600 + index as u128),
            root,
            name,
        ));
    }
    design.variant_set(
        components,
        700,
        "Toggle",
        set_frame(),
        &["State"],
        &[&["ON"], &["On"]],
        |design, set, name, _, index| {
            let fill = if index == 0 {
                Color::WHITE
            } else {
                Color::BLACK
            };
            member_root(design, set, name, index, fill)
        },
    );
    let app = design.page("App", GroupNode::default());
    for (index, name) in ["App", "Default"].into_iter().enumerate() {
        design.frame(Some(app), name, screen_frame(), |node| {
            node.transform = Transform2D::translation(index as f64 * 500.0, 0.0)
        });
    }
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let paths: Vec<String> = generation
        .files
        .keys()
        .map(|path| path.to_lowercase())
        .collect();
    let distinct: BTreeSet<&String> = paths.iter().collect();
    assert_eq!(distinct.len(), paths.len(), "{paths:#?}");
    let ids: Vec<&str> = generation
        .goldens
        .iter()
        .map(|golden| golden.story.as_str())
        .collect();
    let distinct: BTreeSet<&str> = ids.iter().copied().collect();
    assert_eq!(distinct.len(), ids.len(), "{ids:#?}");
    for id in ["atoms-toggle--state-on", "atoms-toggle--state-on-2"] {
        assert!(ids.contains(&id), "{id} in {ids:#?}");
    }
    for path in [
        "web/src/components/atoms/Button/Button.tsx",
        "web/src/components/atoms/BUTTON2/BUTTON2.tsx",
        "web/src/components/atoms/Meta2/Meta2.tsx",
        "web/src/screens/App2/App2.tsx",
        "web/src/screens/Default2/Default2.tsx",
    ] {
        file(&generation, path);
    }
    let app = file(&generation, "web/src/app/App.tsx");
    assert!(
        app.contains("import { App2 } from \"../screens/App2/App2\";"),
        "{app}"
    );
    assert!(!app.contains("import { App }"), "{app}");
    let stories = file(&generation, "web/src/screens/Default2/Default2.stories.tsx");
    assert!(
        stories.contains("import { Default2 } from \"./Default2\";"),
        "{stories}"
    );
    assert!(stories.contains("export const Default: Story"), "{stories}");
}

/// Modes a page or a component set's frame pins reach the code as the
/// canvas resolves them, and those collections get no mode stories.
#[test]
fn modes_pinned_around_a_story_apply_to_it() {
    let mut design = Design::new();
    let (theme, modes) = design.collection(10, "Theme", &[(11, "Light"), (12, "Dark")]);
    let (light, dark) = (modes[0], modes[1]);
    let surface = design.variable(
        20,
        theme,
        "Surface",
        VariableType::Color,
        vec![
            (
                light,
                VarValue::Color {
                    value: Color::WHITE,
                },
            ),
            (
                dark,
                VarValue::Color {
                    value: hex("#111827"),
                },
            ),
        ],
    );
    design.doc.active_modes.insert(theme, light);
    let pinned = GroupNode {
        explicit_modes: BTreeMap::from([(theme, dark)]),
        ..GroupNode::default()
    };
    let components = design.page("Components", GroupNode::default());
    design.variant_set(
        components,
        800,
        "Swatch",
        GroupNode {
            explicit_modes: BTreeMap::from([(theme, dark)]),
            ..set_frame()
        },
        &["Size"],
        &[&["Small"], &["Large"]],
        |design, set, name, _, index| {
            let side = if index == 0 { 16.0 } else { 24.0 };
            design.frame(
                Some(set),
                &name,
                GroupNode {
                    clip_size: Some([side, side]),
                    background: Some(Fill::solid(Color::WHITE)),
                    ..GroupNode::default()
                },
                |node| {
                    node.transform = Transform2D::translation(index as f64 * 40.0, 0.0);
                    node.bindings
                        .insert(BoundProp::FillColor { index: 0 }, surface);
                },
            )
        },
    );
    let dark_screens = design.page("Dark screens", pinned);
    design.frame(Some(dark_screens), "Home", screen_frame(), |node| {
        node.bindings
            .insert(BoundProp::FillColor { index: 0 }, surface);
    });
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let home = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(home.contains("className=\"theme--dark "), "{home}");
    let ids: Vec<&str> = generation
        .goldens
        .iter()
        .map(|golden| golden.story.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "atoms-swatch--size-large",
            "atoms-swatch--size-small",
            "screens-home--default"
        ]
    );
    for golden in &generation.goldens {
        let expected = if golden.story.starts_with("atoms-") {
            BTreeMap::from([(theme, dark)])
        } else {
            BTreeMap::new()
        };
        assert_eq!(golden.modes, expected, "{golden:?}");
    }
    let stories = file(
        &generation,
        "web/src/components/atoms/Swatch/Swatch.stories.tsx",
    );
    assert!(stories.contains("modes: [\"theme--dark\"]"), "{stories}");
    let swatch = file(&generation, "web/src/components/atoms/Swatch/Swatch.tsx");
    assert!(!swatch.contains("theme--dark"), "{swatch}");
}

/// Text content and visibility bound to a variable are written as the
/// value the canvas shows, so no story claims a mode the code cannot show,
/// and a finding says so.
#[test]
fn values_written_into_the_code_get_no_mode_stories() {
    let mut design = Design::new();
    let (locale, modes) = design.collection(30, "Locale", &[(31, "EN"), (32, "ES")]);
    let greeting = design.variable(
        40,
        locale,
        "Greeting",
        VariableType::String,
        vec![
            (
                modes[0],
                VarValue::String {
                    value: "Hello".into(),
                },
            ),
            (
                modes[1],
                VarValue::String {
                    value: "Hola".into(),
                },
            ),
        ],
    );
    let promo = design.variable(
        41,
        locale,
        "Promo",
        VariableType::Boolean,
        vec![
            (modes[0], VarValue::Boolean { value: false }),
            (modes[1], VarValue::Boolean { value: true }),
        ],
    );
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let text_node = design.text(
        home,
        "Greeting",
        text(
            "Hello",
            [200.0, 24.0],
            style(16.0, 400, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |node| {
            node.bindings.insert(BoundProp::TextContent, greeting);
        },
    );
    let banner = design.frame(
        Some(home),
        "Banner",
        GroupNode {
            clip_size: Some([200.0, 40.0]),
            background: Some(Fill::solid(hex("#FDE68A"))),
            ..GroupNode::default()
        },
        |node| {
            node.transform = Transform2D::translation(0.0, 100.0);
            node.bindings.insert(BoundProp::Visible, promo);
        },
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let stories = file(&generation, "web/src/screens/Home/Home.stories.tsx");
    assert!(!stories.contains("Locale"), "{stories}");
    let source = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(source.contains("Hello"), "{source}");
    assert!(!source.contains(&banner.to_string()), "{source}");
    for (node, variable) in [(text_node, "Greeting"), (banner, "Promo")] {
        assert!(
            generation
                .findings
                .iter()
                .any(|finding| finding.code == APPROXIMATED
                    && finding.node.as_deref() == Some(node.to_string().as_str())
                    && finding.message.contains(variable)),
            "{variable} in {:#?}",
            generation.findings
        );
    }
}

/// Variant values `true` and `false` reach cva as booleans, as its types
/// require.
#[test]
fn boolean_variant_values_are_passed_as_booleans() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    design.variant_set(
        components,
        1000,
        "Checkbox",
        set_frame(),
        &["Checked", "Size"],
        &[
            &["false", "Small"],
            &["true", "Small"],
            &["false", "Large"],
            &["true", "Large"],
        ],
        |design, set, name, values, index| {
            let checked = values[0] == "true";
            let large = values[1] == "Large";
            let side = if large { 24.0 } else { 16.0 };
            design.frame(
                Some(set),
                &name,
                GroupNode {
                    clip_size: Some([side, side]),
                    background: Some(Fill::solid(if checked {
                        hex("#2563EB")
                    } else {
                        Color::WHITE
                    })),
                    corner_radius: (checked && large).then_some(4.0),
                    ..GroupNode::default()
                },
                |node| node.transform = Transform2D::translation(index as f64 * 40.0, 0.0),
            )
        },
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let checkbox = file(
        &generation,
        "web/src/components/atoms/Checkbox/Checkbox.tsx",
    );
    assert!(
        checkbox.contains("rootStyles({ checked: checked === \"true\", size })"),
        "{checkbox}"
    );
    assert!(
        checkbox.contains("{ checked: true, size: \"Large\", class: \"rounded-[4px]\" }"),
        "{checkbox}"
    );
    assert!(
        checkbox.contains("checked?: \"false\" | \"true\";"),
        "{checkbox}"
    );
}

/// Variants with the same kinds of layers in the same order share one tree:
/// an icon's color, a nested instance's props and a label's text are picked
/// per member, and the interaction state keeps its pseudo-classes.
#[test]
fn variants_align_by_structure() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let glyphs = design.variant_set(
        components,
        1100,
        "Glyph",
        set_frame(),
        &["Size"],
        &[&["Small"], &["Large"]],
        |design, set, name, _, index| member_root(design, set, name, index, Color::WHITE),
    );
    design.variant_set(
        components,
        1200,
        "Button",
        set_frame(),
        &["Size", "State"],
        &[
            &["Small", "Default"],
            &["Small", "Hover"],
            &["Large", "Default"],
            &["Large", "Hover"],
        ],
        |design, set, name, values, index| {
            let large = values[0] == "Large";
            let hover = values[1] == "Hover";
            let root = member_root(
                design,
                set,
                name,
                index,
                hex(if hover { "#1D4ED8" } else { "#2563EB" }),
            );
            design.add(
                Some(root),
                "Icon",
                NodeData::Vector(VectorNode {
                    path: PathData::ellipse(8.0, 8.0, 8.0, 8.0),
                    fills: vec![Fill::solid(hex(if hover { "#BFDBFE" } else { "#FFFFFF" }))].into(),
                    ..VectorNode::default()
                }),
                |_| {},
            );
            design.instance(
                root,
                "Glyph",
                glyphs[usize::from(large)],
                [80.0, 40.0],
                |_, _| {},
            );
            design.text(
                root,
                "Label",
                text(
                    if large { "Save changes" } else { "Save" },
                    [60.0, 24.0],
                    style(16.0, 600, Color::WHITE),
                    TextAutoResize::WidthAndHeight,
                ),
                |_| {},
            );
            root
        },
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    assert!(
        !generation
            .findings
            .iter()
            .any(|finding| finding.code == VARIANT_SWITCH
                || finding.message.contains("interaction states of Button")),
        "{:#?}",
        generation.findings
    );
    let button = file(
        &generation,
        "web/src/components/molecules/Button/Button.tsx",
    );
    for expected in [
        "group-hover:text-[#BFDBFE]",
        "fill=\"currentColor\"",
        "size={([undefined, undefined, \"Large\", \"Large\"] as const)[member]}",
        "{([\"Save\", \"Save\", \"Save changes\", \"Save changes\"] as const)[member]}",
        "const member = fantaMembers[\"Size=\" + size + \", State=\" + state] ?? 0;",
    ] {
        assert!(button.contains(expected), "{expected} in {button}");
    }
}

/// A swap to one member of a component set passes that member's axis values,
/// and text in a box wider than it keeps its left alignment in a `<button>`,
/// which browsers center.
#[test]
fn a_swapped_variant_keeps_its_axes_and_button_text_its_alignment() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let glyphs = design.variant_set(
        components,
        1100,
        "Glyph",
        set_frame(),
        &["Size"],
        &[&["Small"], &["Large"]],
        |design, set, name, _, index| member_root(design, set, name, index, Color::WHITE),
    );
    let mut nested = Vec::new();
    let rows = design.variant_set(
        components,
        1200,
        "Row",
        set_frame(),
        &["State"],
        &[&["Default"], &["Hover"]],
        |design, set, name, _, index| {
            let root = member_root(design, set, name, index, Color::WHITE);
            nested.push(design.instance(root, "Glyph", glyphs[0], [80.0, 40.0], |_, _| {}));
            for (name, resize) in [
                ("Wide", TextAutoResize::Height),
                ("Hug", TextAutoResize::WidthAndHeight),
            ] {
                design.text(
                    root,
                    name,
                    text(name, [200.0, 24.0], style(16.0, 400, hex("#111827")), resize),
                    |_| {},
                );
            }
            root
        },
    );
    for row in &rows {
        let mut def = design.doc.components.def(*row).expect("the row").clone();
        def.props.push(ComponentPropDef {
            id: ComponentPropId::from_u128(6100),
            name: "Glyph".into(),
            kind: ComponentPropKind::InstanceSwap,
            formatter: ComponentPropFormatter::Auto,
            default: VarValue::String {
                value: glyphs[0].to_string(),
            },
            bindings: Vec::new(),
        });
        design.define(def);
    }
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    design.instance(home, "Row", rows[0], [80.0, 40.0], |_, instance| {
        instance.overrides.push(Override {
            target_path: std::iter::once(nested[0]).collect(),
            target_prop: BoundProp::Visible,
            value: OverrideValue::SwapInstance {
                component: glyphs[1],
            },
        });
    });
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let screen = file(&generation, "web/src/screens/Home/Home.tsx");
    assert!(
        screen.contains("glyph={<Glyph size=\"Large\" />}"),
        "{screen}"
    );
    let row = file(&generation, "web/src/components/molecules/Row/Row.tsx");
    assert_eq!(row.matches("text-left").count(), 1, "{row}");
    let native = file(&generation, "native/src/components/molecules/Row/Row.tsx");
    assert!(!native.contains("text-left"), "{native}");
}

/// Text, an on/off layer, one of two icon slots and a repainted icon, all of
/// it on one instance, and the instance is still the component.
#[test]
fn an_instance_set_through_properties_stays_a_component() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    let mut glyph = |name: &str, id: u128| {
        let root = design.frame(
            Some(components),
            name,
            GroupNode {
                clip_size: Some([18.0, 18.0]),
                ..GroupNode::default()
            },
            |_| {},
        );
        let shape = design.add(
            Some(root),
            "Vector",
            NodeData::Vector(VectorNode {
                path: PathData::ellipse(0.0, 0.0, 18.0, 18.0),
                fills: std::iter::once(Fill::solid(Color::BLACK)).collect(),
                ..VectorNode::default()
            }),
            |_| {},
        );
        let component = ComponentId::from_u128(id);
        design.define(ComponentDef::new(component, root, name));
        (component, shape)
    };
    let (placeholder, placeholder_shape) = glyph("Placeholder", 7100);
    let (add, add_shape) = glyph("Add", 7101);
    let root = design.frame(
        Some(components),
        "Action",
        GroupNode {
            clip_size: Some([120.0, 32.0]),
            auto_layout: Some(row([8.0; 4], 8.0)),
            ..GroupNode::default()
        },
        |_| {},
    );
    let leading = design.instance(root, "Leading", placeholder, [18.0, 18.0], |_, _| {});
    let label = design.text(
        root,
        "Label",
        text(
            "Action",
            [40.0, 24.0],
            style(16.0, 500, Color::BLACK),
            TextAutoResize::WidthAndHeight,
        ),
        |_| {},
    );
    let repaint = |layer: Option<NodeId>, color: &str| Override {
        target_path: layer.into_iter().collect(),
        target_prop: BoundProp::FillColor { index: 0 },
        value: OverrideValue::Fills {
            fills: std::iter::once(Fill::solid(hex(color))).collect(),
        },
    };
    let trailing = design.instance(
        root,
        "Trailing",
        placeholder,
        [18.0, 18.0],
        |_, instance| {
            instance
                .overrides
                .push(repaint(Some(placeholder_shape), "#D0D0D0"));
        },
    );
    let property = |id: u128, name: &str, kind, default, layer, prop| ComponentPropDef {
        id: ComponentPropId::from_u128(id),
        name: name.into(),
        kind,
        formatter: ComponentPropFormatter::Auto,
        default,
        bindings: vec![PropBindingTarget {
            path: std::iter::once(layer).collect(),
            prop,
        }],
    };
    let string = |value: &str| VarValue::String {
        value: value.into(),
    };
    let mut action = ComponentDef::new(ComponentId::from_u128(7102), root, "Action");
    action.props = vec![
        text_prop(7200, "Label", "Action", label),
        property(
            7201,
            "Leading ?",
            ComponentPropKind::Bool,
            VarValue::Boolean { value: true },
            leading,
            BoundProp::Visible,
        ),
        property(
            7202,
            "Trailing",
            ComponentPropKind::InstanceSwap,
            string(&placeholder.to_string()),
            trailing,
            BoundProp::Component,
        ),
    ];
    let action_id = action.id;
    design.define(action);
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    design.instance(home, "Share", action_id, [120.0, 32.0], |_, instance| {
        instance.prop_values = BTreeMap::from([
            (ComponentPropId::from_u128(7200), string("Share")),
            (
                ComponentPropId::from_u128(7201),
                VarValue::Boolean { value: false },
            ),
            (
                ComponentPropId::from_u128(7202),
                string(&add.to_string()),
            ),
        ]);
    });
    design.instance(home, "Add layer", add, [18.0, 18.0], |_, instance| {
        instance.overrides.push(repaint(Some(add_shape), "#EBEBEB"));
        instance.overrides.push(repaint(None, "#1D1D1D"));
    });
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    assert!(
        generation
            .findings
            .iter()
            .all(|finding| finding.code != INSTANCE_INLINED),
        "{:#?}",
        generation.findings
    );
    for package in ["web", "native"] {
        let home = file(&generation, &format!("{package}/src/screens/Home/Home.tsx"));
        for expected in [
            "leading={false}",
            "label=\"Share\"",
            // The slot's color, which the canvas gives any icon that takes it.
            "trailing={<Add vectorClassName=\"text-[#D0D0D0]\" />}",
            "vectorClassName=\"text-[#EBEBEB]\"",
            "bg-[#1D1D1D]",
        ] {
            assert!(home.contains(expected), "{expected} in {home}");
        }
        let action = file(
            &generation,
            &format!("{package}/src/components/molecules/Action/Action.tsx"),
        );
        assert_eq!(action.matches("{trailing ?? (").count(), 1, "{action}");
        let add = file(
            &generation,
            &format!("{package}/src/components/atoms/Add/Add.tsx"),
        );
        assert!(
            add.contains("text-[#000000] overflow-visible\", vectorClassName)}"),
            "{add}"
        );
    }
}

/// R13 checks text against the solid paint behind it: not on a gradient,
/// and a translucent fill over what lies under it.
#[test]
fn contrast_needs_a_solid_background() {
    let mut design = Design::new();
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let hero = design.frame(
        Some(home),
        "Hero",
        GroupNode {
            clip_size: Some([390.0, 200.0]),
            background: Some(Fill::Gradient {
                gradient: Gradient::Linear {
                    start: [0.0, 0.0],
                    end: [1.0, 1.0],
                    stops: vec![
                        GradientStop {
                            position: 0.0,
                            color: hex("#0F172A"),
                        },
                        GradientStop {
                            position: 1.0,
                            color: hex("#1E293B"),
                        },
                    ],
                },
                blend: BlendMode::Normal,
            }),
            ..GroupNode::default()
        },
        |_| {},
    );
    let panel = design.frame(
        Some(home),
        "Panel",
        GroupNode {
            clip_size: Some([390.0, 200.0]),
            background: Some(Fill::solid(hex("#111827"))),
            ..GroupNode::default()
        },
        |node| node.transform = Transform2D::translation(0.0, 300.0),
    );
    let veil = design.frame(
        Some(panel),
        "Veil",
        GroupNode {
            clip_size: Some([390.0, 200.0]),
            background: Some(Fill::solid(Color::rgba(255, 255, 255, 26))),
            ..GroupNode::default()
        },
        |_| {},
    );
    let light = |content: &str| {
        text(
            content,
            [200.0, 24.0],
            style(16.0, 400, Color::WHITE),
            TextAutoResize::WidthAndHeight,
        )
    };
    design.text(hero, "On gradient", light("Welcome back"), |_| {});
    design.text(veil, "On veil", light("Settings"), |_| {});
    let faint = design.text(
        home,
        "Faint",
        text(
            "Terms apply.",
            [200.0, 18.0],
            style(12.0, 400, hex("#D1D5DB")),
            TextAutoResize::WidthAndHeight,
        ),
        |node| node.transform = Transform2D::translation(0.0, 600.0),
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let flagged: Vec<&str> = generation
        .findings
        .iter()
        .filter(|finding| finding.code == CONTRAST)
        .filter_map(|finding| finding.node.as_deref())
        .collect();
    assert_eq!(
        flagged,
        [faint.to_string().as_str()],
        "{:#?}",
        generation.findings
    );
}

/// A button with nothing to read gets an accessible name: the component's
/// name, or the layer's `label` metadata.
#[test]
fn icon_only_buttons_are_named() {
    let mut design = Design::new();
    let components = design.page("Components", GroupNode::default());
    design.variant_set(
        components,
        1300,
        "Icons/Close",
        set_frame(),
        &["State"],
        &[&["Default"], &["Hover"]],
        |design, set, name, _, index| {
            let fill = if index == 0 {
                Color::WHITE
            } else {
                hex("#F3F4F6")
            };
            let root = member_root(design, set, name, index, fill);
            design.add(
                Some(root),
                "X",
                NodeData::Vector(VectorNode {
                    path: PathData::from_svg_d("M 4 4 L 20 20 M 20 4 L 4 20").expect("a path"),
                    strokes: vec![Stroke::solid(Color::BLACK, 2.0)].into(),
                    ..VectorNode::default()
                }),
                |_| {},
            );
            root
        },
    );
    let app = design.page("App", GroupNode::default());
    let home = design.frame(Some(app), "Home", screen_frame(), |_| {});
    let settings = design.frame(Some(app), "Settings", screen_frame(), |node| {
        node.transform = Transform2D::translation(500.0, 0.0)
    });
    let back = design.frame(
        Some(settings),
        "Arrow",
        GroupNode {
            clip_size: Some([44.0, 44.0]),
            ..GroupNode::default()
        },
        |node| {
            node.reactions.push(click(home, 9100));
            node.meta = serde_json::json!({ "label": "Go back" });
        },
    );
    design.add(
        Some(back),
        "Chevron",
        NodeData::Vector(VectorNode {
            path: PathData::from_svg_d("M 28 8 L 14 22 L 28 36").expect("a path"),
            strokes: vec![Stroke::solid(Color::BLACK, 2.0)].into(),
            ..VectorNode::default()
        }),
        |_| {},
    );
    let generation = generate(&design.doc, &BTreeMap::new(), &options(), None).expect("generate");

    let close = file(&generation, "web/src/components/atoms/Close/Close.tsx");
    assert!(
        close.contains("type=\"button\"\n      aria-label=\"Close\""),
        "{close}"
    );
    let settings = file(&generation, "web/src/screens/Settings/Settings.tsx");
    assert!(settings.contains("aria-label=\"Go back\""), "{settings}");
}
