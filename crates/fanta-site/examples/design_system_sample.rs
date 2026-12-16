//! Writes `docs/samples/design-system`, the FNX project spec 0019's
//! `script/prove-design-flow` generates code from: light and dark tokens,
//! typography, atoms, a molecule, an organism, and two screens that navigate
//! to each other. Run from the repository root to regenerate it:
//!
//! ```sh
//! cargo run --locked -p fanta-site --example design_system_sample -- docs/samples/design-system
//! ```
//!
//! Layout is solved here with the engine's text shaper, as the editor solves
//! it before a save: a project's geometry is authoritative when it opens.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use fanta_doc::{
    Action, AnimationClip, AnimationClipId, AnimationTrack, AnimationTrackId, AutoLayout,
    AxisSizing, BoundProp, CanvasNode, Color, ComponentDef, ComponentId, ComponentPropDef,
    ComponentPropFormatter, ComponentPropId, ComponentPropKind, ComponentSet,
    ComponentSetMembership, CounterAlign, Doc, DocId, Easing, Fill, Flow, GroupNode, InstanceNode,
    Keyframe, KeyframeId, LayoutMode, Mode, ModeId, MotionProperty, MotionTarget, NodeData, NodeId,
    Operation, PrimaryAlign, PropBindingTarget, Reaction, ReactionId, ResolvedVarValue, Shadow,
    ShadowKind, Stroke, StrokeAlign, TextAutoResize, TextNode, TextStyle, Transform2D, Trigger,
    VarValue, Variable, VariableCollection, VariableCollectionId, VariableId, VariableScope,
    VariableType, VariantAxis,
};

const THEME: VariableCollectionId = VariableCollectionId::from_u128(17_001);
const LIGHT: ModeId = ModeId::from_u128(17_002);
const DARK: ModeId = ModeId::from_u128(17_003);

const BUTTON: u128 = 17_100;
const INPUT: u128 = 17_120;
// `variant_set` numbers each member after its set, in the order it gets them.
const PRIMARY_BUTTON: ComponentId = ComponentId::from_u128(BUTTON + 1);
const SECONDARY_BUTTON: ComponentId = ComponentId::from_u128(BUTTON + 5);
const DEFAULT_INPUT: ComponentId = ComponentId::from_u128(INPUT + 1);
const BADGE: ComponentId = ComponentId::from_u128(17_130);
const FORM_FIELD: ComponentId = ComponentId::from_u128(17_140);
const LOGIN_CARD: ComponentId = ComponentId::from_u128(17_150);

const BUTTON_LABEL: u128 = 17_200;
const INPUT_PLACEHOLDER: u128 = 17_210;
const BADGE_TEXT: ComponentPropId = ComponentPropId::from_u128(17_220);
const FIELD_LABEL: ComponentPropId = ComponentPropId::from_u128(17_230);
const FIELD_HINT: ComponentPropId = ComponentPropId::from_u128(17_231);

fn main() -> Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .context("usage: design_system_sample <project directory>")?;
    let doc = design_system()?;
    fanta_format::write_project_tree(&output, &doc, &BTreeMap::new())
        .with_context(|| format!("writing the sample to {}", output.display()))?;
    Ok(())
}

struct Tokens {
    primary: VariableId,
    on_primary: VariableId,
    surface: VariableId,
    on_surface: VariableId,
    muted: VariableId,
    border: VariableId,
    danger: VariableId,
    radius_small: VariableId,
    radius_medium: VariableId,
    heading: VariableId,
    body: VariableId,
    label: VariableId,
}

struct Sample {
    doc: Doc,
    next: u128,
}

impl Sample {
    fn add(
        &mut self,
        parent: Option<NodeId>,
        name: &str,
        data: NodeData,
        edit: impl FnOnce(&mut CanvasNode),
    ) -> Result<NodeId> {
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
            .with_context(|| format!("creating {name}"))?;
        Ok(id)
    }

    fn frame(
        &mut self,
        parent: Option<NodeId>,
        name: &str,
        group: GroupNode,
        edit: impl FnOnce(&mut CanvasNode),
    ) -> Result<NodeId> {
        self.add(parent, name, NodeData::Group(group), edit)
    }

    fn text(
        &mut self,
        parent: NodeId,
        name: &str,
        content: &str,
        style: VariableId,
        color: VariableId,
    ) -> Result<NodeId> {
        // `settle` measures the text, so it starts with no size.
        let mut text = TextNode::new(content, 0.0, 0.0);
        text.style = self.text_style(style)?;
        text.auto_resize = TextAutoResize::WidthAndHeight;
        self.add(Some(parent), name, NodeData::Text(text), |node| {
            node.bindings.insert(BoundProp::TextStyle, style);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, color);
        })
    }

    fn instance(
        &mut self,
        parent: NodeId,
        name: &str,
        component: ComponentId,
        prop_values: &[(ComponentPropId, &str)],
        edit: impl FnOnce(&mut CanvasNode),
    ) -> Result<NodeId> {
        let local_size = self
            .doc
            .components
            .def(component)
            .and_then(|def| self.doc.scene.get(def.root))
            .and_then(|root| match &root.data {
                NodeData::Group(group) => group.clip_size,
                _ => None,
            })
            .unwrap_or([0.0, 0.0]);
        let mut instance = InstanceNode {
            component,
            overrides: Vec::new(),
            prop_values: prop_values
                .iter()
                .map(|(prop, value)| {
                    (
                        *prop,
                        VarValue::String {
                            value: (*value).to_owned(),
                        },
                    )
                })
                .collect(),
            derived: Vec::new(),
            local_size,
        };
        instance.local_size = self.instance_size(&instance).unwrap_or(local_size);
        self.add(Some(parent), name, NodeData::Instance(instance), edit)
    }

    /// Solve the auto layout and auto-sized text under `root`.
    fn settle(&mut self, root: NodeId) -> Result<()> {
        // Every node is named, so the solve measures each text rather than
        // keeping the size it was created with.
        let nodes: BTreeSet<NodeId> = std::iter::once(root)
            .chain(self.doc.scene.descendants_of(root))
            .collect();
        let operations = fanta_headless::layout::geometry_operations(&self.doc, &nodes);
        fanta_headless::layout::apply_without_history(&mut self.doc, operations)
            .context("solving the layout")?;
        Ok(())
    }

    /// The box an instance of a hugging master takes once its property
    /// values are in, as the renderer lays the expansion out.
    fn instance_size(&self, instance: &InstanceNode) -> Option<[f64; 2]> {
        let mut nodes = fanta_doc::expand_instance(&self.doc.scene, &self.doc.components, instance);
        fanta_doc::solve_expanded(&mut nodes, [false; 2], &mut fanta_render::measure_text_node);
        let root = nodes.iter().find(|node| node.def_path.is_empty())?;
        match &root.node.data {
            NodeData::Group(group) => group.clip_size.or(group.local_size),
            _ => None,
        }
    }

    /// Settle the master's layout before registering it, so that instances
    /// placed later take its solved size.
    fn define(&mut self, def: ComponentDef) -> Result<()> {
        self.settle(def.root)?;
        let name = def.name.clone();
        self.doc
            .apply(Operation::DefineComponent { def: Box::new(def) })
            .with_context(|| format!("defining {name}"))
    }

    fn variable(
        &mut self,
        id: u128,
        name: &str,
        ty: VariableType,
        scopes: Vec<VariableScope>,
        light: VarValue,
        dark: VarValue,
    ) -> Result<VariableId> {
        let id = VariableId::from_u128(id);
        self.doc
            .apply(Operation::CreateVariable {
                variable: Box::new(Variable {
                    id,
                    collection: THEME,
                    name: name.into(),
                    ty,
                    values_by_mode: BTreeMap::from([(LIGHT, light), (DARK, dark)]),
                    scopes,
                    options: Vec::new(),
                }),
            })
            .with_context(|| format!("creating the {name} variable"))?;
        Ok(id)
    }

    fn text_style(&self, variable: VariableId) -> Result<TextStyle> {
        match self
            .doc
            .variables
            .variables
            .get(&variable)
            .and_then(|variable| variable.values_by_mode.get(&LIGHT))
        {
            Some(VarValue::TextStyle { value }) => Ok(value.clone()),
            _ => anyhow::bail!("{variable} is not a typography variable"),
        }
    }

    /// A component set of one member per entry of `values` (a value per
    /// axis), each root made by `member` and given a text property `prop`
    /// over the text node `member` returns beside it.
    fn variant_set(
        &mut self,
        set: u128,
        name: &str,
        axes: &[(&str, &[&str])],
        values: &[&[&str]],
        prop: (u128, &str, &str),
        mut member: impl FnMut(&mut Sample, &str, &[&str], usize) -> Result<(NodeId, NodeId)>,
    ) -> Result<()> {
        let mut members = Vec::new();
        for (index, member_values) in values.iter().enumerate() {
            let member_name = axes
                .iter()
                .zip(member_values.iter())
                .map(|((axis, _), value)| format!("{axis}={value}"))
                .collect::<Vec<_>>()
                .join(", ");
            let (root, text) = member(self, &member_name, member_values, index)?;
            let component = ComponentId::from_u128(set + 1 + index as u128);
            let mut def = ComponentDef::new(component, root, member_name);
            def.variant_of = Some(ComponentSetMembership {
                set: ComponentId::from_u128(set),
                axis_values: axes
                    .iter()
                    .zip(member_values.iter())
                    .map(|((axis, _), value)| ((*axis).to_owned(), (*value).to_owned()))
                    .collect(),
            });
            def.props.push(text_prop(
                ComponentPropId::from_u128(prop.0),
                prop.1,
                prop.2,
                text,
            ));
            self.define(def)?;
            members.push(component);
        }
        let first = *members.first().context("a component set needs a member")?;
        self.doc
            .apply(Operation::DefineComponentSet {
                set: Box::new(ComponentSet {
                    id: ComponentId::from_u128(set),
                    name: name.into(),
                    axes: axes
                        .iter()
                        .map(|(axis, values)| VariantAxis {
                            name: (*axis).into(),
                            values: values.iter().map(|value| (*value).to_owned()).collect(),
                        })
                        .collect(),
                    members,
                    default_variant: first,
                    root: None,
                }),
            })
            .with_context(|| format!("defining the {name} set"))
    }
}

fn text_prop(id: ComponentPropId, name: &str, default: &str, target: NodeId) -> ComponentPropDef {
    ComponentPropDef {
        id,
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

fn hex(value: &str) -> Result<Color> {
    Color::from_hex(value).with_context(|| format!("{value} is not a hex color"))
}

fn color(value: &str) -> Result<VarValue> {
    Ok(VarValue::Color { value: hex(value)? })
}

fn typography(size: f64, weight: u16, line_height: f64) -> VarValue {
    VarValue::TextStyle {
        value: TextStyle {
            font_family: "Inter".into(),
            size_px: size,
            weight,
            line_height,
            ..TextStyle::default()
        },
    }
}

/// Auto layout that hugs its content on both axes.
fn hug(mode: LayoutMode, padding: [f64; 4], spacing: f64) -> AutoLayout {
    AutoLayout {
        mode,
        spacing,
        padding,
        primary_align: PrimaryAlign::Start,
        counter_align: CounterAlign::Start,
        primary_sizing: AxisSizing::Hug,
        counter_sizing: AxisSizing::Hug,
        ..AutoLayout::default()
    }
}

fn inside_stroke(color: Color, width: f64) -> Stroke {
    Stroke {
        align: StrokeAlign::Inside,
        ..Stroke::solid(color, width)
    }
}

fn shadow(blur: f64, offset_y: f64, alpha: u8) -> Shadow {
    Shadow {
        kind: ShadowKind::Drop,
        color: Color::rgba(15, 23, 42, alpha),
        blur,
        spread: 0.0,
        offset: [0.0, offset_y],
        show_behind_node: false,
    }
}

fn navigate(id: u128, to: NodeId) -> Reaction {
    Reaction {
        id: ReactionId::from_u128(id),
        trigger: Trigger::Click,
        action: Action::Navigate { to },
        extra_actions: Vec::new(),
        transition: None,
        animation: None,
    }
}

fn tokens(sample: &mut Sample) -> Result<Tokens> {
    sample
        .doc
        .apply(Operation::CreateVariableCollection {
            collection: Box::new(VariableCollection {
                id: THEME,
                name: "Theme".into(),
                modes: vec![
                    Mode {
                        id: LIGHT,
                        name: "Light".into(),
                    },
                    Mode {
                        id: DARK,
                        name: "Dark".into(),
                    },
                ],
                default_mode: LIGHT,
                variable_order: Vec::new(),
            }),
        })
        .context("creating the Theme collection")?;
    sample.doc.active_modes.insert(THEME, LIGHT);
    let mut color_variable = |id, name, light, dark| -> Result<VariableId> {
        sample.variable(
            id,
            name,
            VariableType::Color,
            Vec::new(),
            color(light)?,
            color(dark)?,
        )
    };
    // Every text color clears WCAG AA (4.5:1) on its background in both modes.
    let primary = color_variable(17_010, "primary", "#2563EB", "#60A5FA")?;
    let on_primary = color_variable(17_011, "on-primary", "#FFFFFF", "#0F172A")?;
    let surface = color_variable(17_012, "surface", "#FFFFFF", "#111827")?;
    let on_surface = color_variable(17_013, "on-surface", "#111827", "#F9FAFB")?;
    let muted = color_variable(17_014, "muted", "#4B5563", "#9CA3AF")?;
    let border = color_variable(17_015, "border", "#D1D5DB", "#374151")?;
    let danger = color_variable(17_016, "danger", "#B91C1C", "#F87171")?;
    let mut number_variable = |id, name, scopes: Vec<VariableScope>, value: f64| {
        sample.variable(
            id,
            name,
            VariableType::Float,
            scopes,
            VarValue::Float { value },
            VarValue::Float { value },
        )
    };
    let radius_small =
        number_variable(17_020, "radius/sm", vec![VariableScope::CornerRadius], 6.0)?;
    let radius_medium =
        number_variable(17_021, "radius/md", vec![VariableScope::CornerRadius], 10.0)?;
    number_variable(17_022, "spacing", Vec::new(), 16.0)?;
    let mut typography_variable = |id, name, size, weight, line_height| {
        sample.variable(
            id,
            name,
            VariableType::Typography,
            Vec::new(),
            typography(size, weight, line_height),
            typography(size, weight, line_height),
        )
    };
    let heading = typography_variable(17_030, "heading", 24.0, 600, 1.25)?;
    let body = typography_variable(17_031, "body", 16.0, 400, 1.5)?;
    let label = typography_variable(17_032, "label", 14.0, 500, 1.5)?;
    Ok(Tokens {
        primary,
        on_primary,
        surface,
        on_surface,
        muted,
        border,
        danger,
        radius_small,
        radius_medium,
        heading,
        body,
        label,
    })
}

fn design_system() -> Result<Doc> {
    let mut sample = Sample {
        doc: Doc::new(),
        next: 18_000,
    };
    sample.doc.id = DocId::from_u128(17_000);
    sample.doc.metadata.title = "Design system".into();
    let tokens = tokens(&mut sample)?;
    let border = hex("#D1D5DB")?;

    let page = sample.frame(None, "App", GroupNode::default(), |_| {})?;
    sample.doc.add_page(page);
    let screen = |x: f64| {
        move |node: &mut CanvasNode| {
            node.transform = Transform2D::translation(x, 0.0);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, tokens.surface);
        }
    };
    let screen_frame = GroupNode {
        clip_size: Some([390.0, 844.0]),
        background: Some(Fill::solid(Color::WHITE)),
        auto_layout: Some(AutoLayout {
            primary_sizing: AxisSizing::Fixed,
            counter_sizing: AxisSizing::Fixed,
            ..hug(LayoutMode::Vertical, [96.0, 24.0, 24.0, 24.0], 16.0)
        }),
        ..GroupNode::default()
    };
    let login = sample.frame(Some(page), "Login", screen_frame.clone(), screen(0.0))?;
    let welcome = sample.frame(Some(page), "Welcome", screen_frame, screen(480.0))?;

    // Masters sit on the components canvas, left of the screens.
    let at = |x: f64, y: f64| {
        move |node: &mut CanvasNode| node.transform = Transform2D::translation(x, y)
    };

    sample.variant_set(
        BUTTON,
        "Atoms/Button",
        &[
            ("Variant", &["Primary", "Secondary"]),
            ("State", &["Default", "Hover", "Pressed", "Disabled"]),
        ],
        &[
            &["Primary", "Default"],
            &["Primary", "Hover"],
            &["Primary", "Pressed"],
            &["Primary", "Disabled"],
            &["Secondary", "Default"],
            &["Secondary", "Hover"],
            &["Secondary", "Pressed"],
            &["Secondary", "Disabled"],
        ],
        (BUTTON_LABEL, "Label", "Button"),
        |sample, name, values, index| {
            let &[variant, state] = values else {
                anyhow::bail!("a button member names a variant and a state");
            };
            let primary = variant == "Primary";
            let disabled = state == "Disabled";
            let (fill, ink) = match (primary, disabled) {
                (_, true) => (tokens.border, tokens.muted),
                (true, false) => (tokens.primary, tokens.on_primary),
                (false, false) => (tokens.surface, tokens.on_surface),
            };
            let strokes = if primary {
                Vec::new()
            } else {
                vec![inside_stroke(border, 1.0)]
            };
            let root = sample.frame(
                None,
                name,
                GroupNode {
                    clip_size: Some([96.0, 40.0]),
                    background: Some(Fill::solid(Color::WHITE)),
                    corner_radius: Some(10.0),
                    strokes: strokes.into(),
                    auto_layout: Some(AutoLayout {
                        primary_align: PrimaryAlign::Center,
                        counter_align: CounterAlign::Center,
                        ..hug(LayoutMode::Horizontal, [12.0, 16.0, 12.0, 16.0], 8.0)
                    }),
                    ..GroupNode::default()
                },
                |node| {
                    at(
                        -1200.0 + (index % 4) as f64 * 140.0,
                        (index / 4) as f64 * 80.0,
                    )(node);
                    node.bindings
                        .insert(BoundProp::FillColor { index: 0 }, fill);
                    node.bindings
                        .insert(BoundProp::CornerRadius, tokens.radius_medium);
                    if !primary {
                        node.bindings
                            .insert(BoundProp::StrokeColor { index: 0 }, tokens.border);
                    }
                    // Hover lifts the button; pressing sets it back down.
                    match state {
                        "Hover" => node.effects.push(shadow(8.0, 2.0, 64)),
                        "Pressed" => node.effects.push(shadow(2.0, 1.0, 64)),
                        _ => {}
                    }
                },
            )?;
            let label = sample.text(root, "Label", "Button", tokens.label, ink)?;
            Ok((root, label))
        },
    )?;

    sample.variant_set(
        INPUT,
        "Atoms/Input",
        &[("State", &["Default", "Focused", "Error"])],
        &[&["Default"], &["Focused"], &["Error"]],
        (INPUT_PLACEHOLDER, "Placeholder", "you@example.com"),
        |sample, name, values, index| {
            let (outline, width) = match values {
                ["Focused"] => (tokens.primary, 2.0),
                ["Error"] => (tokens.danger, 2.0),
                _ => (tokens.border, 1.0),
            };
            let root = sample.frame(
                None,
                name,
                GroupNode {
                    clip_size: Some([294.0, 44.0]),
                    background: Some(Fill::solid(Color::WHITE)),
                    corner_radius: Some(6.0),
                    strokes: vec![inside_stroke(border, width)].into(),
                    auto_layout: Some(AutoLayout {
                        counter_align: CounterAlign::Center,
                        primary_sizing: AxisSizing::Fixed,
                        ..hug(LayoutMode::Horizontal, [10.0, 12.0, 10.0, 12.0], 8.0)
                    }),
                    ..GroupNode::default()
                },
                |node| {
                    at(-1200.0 + index as f64 * 320.0, 200.0)(node);
                    node.bindings
                        .insert(BoundProp::FillColor { index: 0 }, tokens.surface);
                    node.bindings
                        .insert(BoundProp::StrokeColor { index: 0 }, outline);
                    node.bindings
                        .insert(BoundProp::CornerRadius, tokens.radius_small);
                },
            )?;
            let placeholder = sample.text(
                root,
                "Placeholder",
                "you@example.com",
                tokens.body,
                tokens.muted,
            )?;
            Ok((root, placeholder))
        },
    )?;

    let badge_root = sample.frame(
        None,
        "Atoms/Badge",
        GroupNode {
            clip_size: Some([60.0, 25.0]),
            background: Some(Fill::solid(Color::WHITE)),
            corner_radius: Some(6.0),
            auto_layout: Some(hug(LayoutMode::Horizontal, [2.0, 10.0, 2.0, 10.0], 4.0)),
            ..GroupNode::default()
        },
        |node| {
            at(-1200.0, 280.0)(node);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, tokens.primary);
            node.bindings
                .insert(BoundProp::CornerRadius, tokens.radius_small);
        },
    )?;
    let badge_text = sample.text(badge_root, "Text", "New", tokens.label, tokens.on_primary)?;
    let mut badge = ComponentDef::new(BADGE, badge_root, "Atoms/Badge");
    badge
        .props
        .push(text_prop(BADGE_TEXT, "Text", "New", badge_text));
    sample.define(badge)?;

    let field_root = sample.frame(
        None,
        "Molecules/FormField",
        GroupNode {
            clip_size: Some([294.0, 100.0]),
            // Its own surface keeps the label readable in a story of its own,
            // where nothing sits behind it.
            background: Some(Fill::solid(Color::WHITE)),
            auto_layout: Some(AutoLayout {
                primary_sizing: AxisSizing::Hug,
                counter_sizing: AxisSizing::Fixed,
                ..hug(LayoutMode::Vertical, [0.0; 4], 6.0)
            }),
            ..GroupNode::default()
        },
        |node| {
            at(-1200.0, 340.0)(node);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, tokens.surface);
        },
    )?;
    let field_label = sample.text(
        field_root,
        "Label",
        "Email",
        tokens.label,
        tokens.on_surface,
    )?;
    sample.instance(field_root, "Input", DEFAULT_INPUT, &[], |_| {})?;
    let field_hint = sample.text(
        field_root,
        "Hint",
        "We never share your email.",
        tokens.label,
        tokens.muted,
    )?;
    let mut field = ComponentDef::new(FORM_FIELD, field_root, "Molecules/FormField");
    field
        .props
        .push(text_prop(FIELD_LABEL, "Label", "Email", field_label));
    field.props.push(text_prop(
        FIELD_HINT,
        "Hint",
        "We never share your email.",
        field_hint,
    ));
    sample.define(field)?;

    let card_root = sample.frame(
        None,
        "Organisms/LoginCard",
        GroupNode {
            clip_size: Some([342.0, 360.0]),
            background: Some(Fill::solid(Color::WHITE)),
            corner_radius: Some(10.0),
            strokes: vec![inside_stroke(border, 1.0)].into(),
            auto_layout: Some(AutoLayout {
                primary_sizing: AxisSizing::Hug,
                counter_sizing: AxisSizing::Fixed,
                ..hug(LayoutMode::Vertical, [24.0; 4], 16.0)
            }),
            ..GroupNode::default()
        },
        |node| {
            at(-1200.0, 480.0)(node);
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, tokens.surface);
            node.bindings
                .insert(BoundProp::StrokeColor { index: 0 }, tokens.border);
            node.bindings
                .insert(BoundProp::CornerRadius, tokens.radius_medium);
        },
    )?;
    sample.text(
        card_root,
        "Title",
        "Sign in",
        tokens.heading,
        tokens.on_surface,
    )?;
    sample.instance(
        card_root,
        "Email",
        FORM_FIELD,
        &[
            (FIELD_LABEL, "Email"),
            (FIELD_HINT, "We never share your email."),
        ],
        |_| {},
    )?;
    sample.instance(
        card_root,
        "Password",
        FORM_FIELD,
        &[
            (FIELD_LABEL, "Password"),
            (FIELD_HINT, "At least 8 characters."),
        ],
        |_| {},
    )?;
    // A reaction inside a component navigates wherever the component is
    // placed, so every login card signs in.
    sample.instance(
        card_root,
        "Submit",
        PRIMARY_BUTTON,
        &[(ComponentPropId::from_u128(BUTTON_LABEL), "Sign in")],
        |node| node.reactions.push(navigate(17_300, welcome)),
    )?;
    sample.define(ComponentDef::new(
        LOGIN_CARD,
        card_root,
        "Organisms/LoginCard",
    ))?;

    sample.instance(login, "Login card", LOGIN_CARD, &[], |_| {})?;
    sample.instance(
        welcome,
        "Status",
        BADGE,
        &[(BADGE_TEXT, "Signed in")],
        |_| {},
    )?;
    let heading = sample.text(
        welcome,
        "Heading",
        "Welcome back",
        tokens.heading,
        tokens.on_surface,
    )?;
    sample.text(
        welcome,
        "Message",
        "You are signed in.",
        tokens.body,
        tokens.muted,
    )?;
    sample.instance(
        welcome,
        "Sign out",
        SECONDARY_BUTTON,
        &[(ComponentPropId::from_u128(BUTTON_LABEL), "Sign out")],
        |node| node.reactions.push(navigate(17_301, login)),
    )?;

    sample.settle(login)?;
    sample.settle(welcome)?;
    sample.doc.flow_start = Some(login);
    sample.doc.flows = vec![Flow {
        name: "Sign in".into(),
        start: login,
    }];

    let mut fade = AnimationTrack::new(
        AnimationTrackId::from_u128(17_401),
        MotionTarget::new(heading, MotionProperty::bound(BoundProp::Opacity)),
    );
    for (id, time_ms, value) in [(17_402, 0, 0.0), (17_403, 400, 1.0)] {
        let mut keyframe = Keyframe::new(
            KeyframeId::from_u128(id),
            time_ms,
            ResolvedVarValue::Float { value },
        );
        keyframe.easing = Easing::EaseOut;
        fade.keyframes.insert(keyframe.id, keyframe);
    }
    let mut clip = AnimationClip::new(AnimationClipId::from_u128(17_400), "Welcome in", 400);
    clip.settings.scope = Some(welcome);
    clip.tracks.insert(fade.id, fade);
    sample
        .doc
        .apply(Operation::CreateAnimationClip {
            clip: Box::new(clip),
        })
        .context("creating the Welcome in clip")?;
    // Every edit stamps the clock; a fixed time keeps the files the same on
    // every run.
    sample.doc.metadata.created_at = 0;
    sample.doc.metadata.modified_at = 0;
    Ok(sample.doc)
}
