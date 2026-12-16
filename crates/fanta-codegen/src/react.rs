//! The React components of both targets: a file per component (cva
//! variants, typed props), a file per screen, their stories and the package
//! index, as DOM elements on the web and as React Native elements that
//! NativeWind styles on native. The web's hash router lives here too.

use std::collections::{BTreeMap, BTreeSet};

use crate::ir::{
    BackgroundImage, CodeAxis, CodeComponent, CodeModule, CodeNode, Element, InstanceUse,
    NodeAction, PropKind, PropValue, Property, PseudoState, Slot, SvgPath, TextContent, TextRun,
    Value, camel_case, px,
};
use crate::tailwind::{self, Class};
use crate::theme::{Theme, TokenGroup};
use crate::{APPROXIMATED, Finding, INTERACTION_UNSUPPORTED, Target};

const GOLDEN_FRAME: &str = include_str!("../assets/web/src/lib/golden-frame.tsx");
/// Opening tags longer than this break one attribute per line.
const LINE_WIDTH: usize = 100;

/// The web package: [`emit_package`], the hash router and the story
/// decorator.
pub(crate) fn emit(
    module: &CodeModule,
    theme: &Theme,
    files: &mut BTreeMap<String, Vec<u8>>,
    findings: &mut Vec<Finding>,
) {
    emit_package(Target::Web, module, theme, files, findings);
    files.insert(
        "web/src/app/routes.ts".to_owned(),
        routes_file(module).into_bytes(),
    );
    files.insert(
        "web/src/app/App.tsx".to_owned(),
        app_file(module).into_bytes(),
    );
    files.insert(
        "web/src/lib/golden-frame.tsx".to_owned(),
        GOLDEN_FRAME.as_bytes().to_vec(),
    );
}

/// What both packages hold under `<package>/src/`: images, components,
/// screens, their stories, the package index and `cn`.
pub(crate) fn emit_package(
    target: Target,
    module: &CodeModule,
    theme: &Theme,
    files: &mut BTreeMap<String, Vec<u8>>,
    findings: &mut Vec<Finding>,
) {
    let package = target.package();
    for (file, bytes) in &module.assets {
        files.insert(format!("{package}/src/assets/{file}"), bytes.clone());
    }
    for component in &module.components {
        let directory = format!("{package}/src/{}", component.directory());
        let name = &component.name;
        files.insert(
            format!("{directory}/{name}.tsx"),
            component_file(target, module, component, findings).into_bytes(),
        );
        files.insert(
            format!("{directory}/{name}.stories.tsx"),
            stories_file(
                target,
                component.title(),
                name,
                &component.stories,
                |story| {
                    story
                        .member
                        .and_then(|member| component.members.get(member))
                        .map(|member| {
                            component
                                .axes
                                .iter()
                                .zip(&member.values)
                                .map(|(axis, value)| format!("{}: {}", axis.prop, quote(value)))
                                .collect()
                        })
                },
            )
            .into_bytes(),
        );
        files.insert(
            format!("{directory}/index.ts"),
            format!("export {{ {name} }} from \"./{name}\";\nexport type {{ {name}Props }} from \"./{name}\";\n")
                .into_bytes(),
        );
    }
    for screen in &module.screens {
        let directory = format!("{package}/src/screens/{}", screen.name);
        let mut file = TsFile::new("../../");
        let mut attributes = Vec::new();
        number_nodes(&screen.root, &mut attributes, &mut |node| NodeAttributes {
            class: ClassExpression::Static(class_names(&tailwind::classes(node, target))),
            id: quote(&node.id.to_string()),
            skip: node.hidden && node.visible_prop.is_none(),
            across: Vec::new(),
        });
        let body = Emitter {
            target,
            module,
            file: &mut file,
            attributes: &attributes,
            root_class_prop: false,
            findings: &mut *findings,
        }
        .tree(&screen.root, &mut 0, true)
        .map(|jsx| render(&jsx, 2))
        .unwrap_or_else(|| "    null".to_owned());
        let mut source = file.imports();
        source.push_str(&format!(
            "\nexport function {}() {{\n  return (\n{body}\n  );\n}}\n",
            screen.name
        ));
        files.insert(
            format!("{directory}/{}.tsx", screen.name),
            source.into_bytes(),
        );
        files.insert(
            format!("{directory}/{}.stories.tsx", screen.name),
            stories_file(
                target,
                format!("Screens/{}", screen.name),
                &screen.name,
                &screen.stories,
                |_| None,
            )
            .into_bytes(),
        );
    }
    let mut index = String::new();
    let mut exports: Vec<String> = module
        .components
        .iter()
        .map(|component| format!("export * from \"./{}\";\n", component.directory()))
        .collect();
    exports.sort();
    for line in exports {
        index.push_str(&line);
    }
    files.insert(format!("{package}/src/index.ts"), index.into_bytes());
    files.insert(
        format!("{package}/src/lib/cn.ts"),
        cn_file(theme).into_bytes(),
    );
}

fn component_file(
    target: Target,
    module: &CodeModule,
    component: &CodeComponent,
    findings: &mut Vec<Finding>,
) -> String {
    let name = &component.name;
    let mut file = TsFile::new("../../../");
    let Some(default) = component.members.get(component.default_member) else {
        return format!("export function {name}() {{\n  return null;\n}}\n");
    };
    // A parameter would shadow a module name it shares.
    file.identifiers.extend(
        component
            .axes
            .iter()
            .map(|axis| axis.prop.clone())
            .chain(component.props.iter().map(|prop| prop.name.clone())),
    );
    file.add("react", "ComponentPropsWithoutRef", true);
    file.add("../../../lib/cn", "cn", false);

    let mut prelude = String::new();
    let body = if component.aligned {
        aligned_body(target, module, component, &mut file, &mut prelude, findings)
    } else {
        switch_body(target, module, component, &mut file, findings)
    };

    let inner = match &default.root.element {
        Element::Instance(instance) => module.components.get(instance.component),
        _ => None,
    };
    let root_type = match (inner, target) {
        (Some(inner), _) => format!("typeof {}", inner.name),
        (None, Target::Web) => quote(element_tag(target, &default.root)),
        (None, Target::Native) => format!(
            "typeof {}",
            file.native_element(module, element_tag(target, &default.root))
        ),
    };
    let own: Vec<String> = component
        .axes
        .iter()
        .map(|axis| axis.prop.clone())
        .chain(component.props.iter().map(|prop| prop.name.clone()))
        .collect();
    let omitted: Vec<String> = std::iter::once("children".to_owned())
        .chain(own.iter().filter(|prop| *prop != "children").cloned())
        .map(|prop| quote(&prop))
        .collect();
    let mut fields = String::new();
    let mut defaults = Vec::new();
    for axis in &component.axes {
        let union: Vec<String> = axis.values.iter().map(|value| quote(value)).collect();
        fields.push_str(&format!("  {}?: {};\n", axis.prop, union.join(" | ")));
        defaults.push(format!("{} = {}", axis.prop, quote(&axis.default)));
    }
    for prop in &component.props {
        match &prop.kind {
            PropKind::Text(default) => {
                fields.push_str(&format!("  {}?: string;\n", prop.name));
                defaults.push(format!("{} = {}", prop.name, quote(default)));
            }
            PropKind::Bool(default) => {
                fields.push_str(&format!("  {}?: boolean;\n", prop.name));
                defaults.push(format!("{} = {default}", prop.name));
            }
            PropKind::Slot => {
                file.add("react", "ReactNode", true);
                fields.push_str(&format!("  {}?: ReactNode;\n", prop.name));
                defaults.push(prop.name.clone());
            }
        }
    }
    defaults.push("className".to_owned());
    defaults.push("...props".to_owned());
    let mut source = file.imports();
    source.push_str(&prelude);
    let own_fields = if fields.is_empty() {
        String::new()
    } else {
        format!(" & {{\n{fields}}}")
    };
    source.push_str(&format!(
        "\nexport type {name}Props = Omit<ComponentPropsWithoutRef<{root_type}>, {}>{own_fields};\n",
        omitted.join(" | ")
    ));
    // `...props` comes last, and JavaScript rejects a comma after it.
    source.push_str(&format!(
        "\nexport function {name}({{\n  {}\n}}: {name}Props) {{\n{body}}}\n",
        defaults.join(",\n  ")
    ));
    source
}

/// One tree for every member: classes through `cva`, ids through a table.
fn aligned_body(
    target: Target,
    module: &CodeModule,
    component: &CodeComponent,
    file: &mut TsFile,
    prelude: &mut String,
    findings: &mut Vec<Finding>,
) -> String {
    let members = &component.members;
    let default = &members[component.default_member].root;
    let flat: Vec<Vec<&CodeNode>> = members
        .iter()
        .map(|member| {
            let mut nodes = Vec::new();
            flatten(&member.root, &mut nodes);
            nodes
        })
        .collect();
    let positions = flat.first().map_or(0, Vec::len);
    let mut classes: Vec<Vec<Vec<Class>>> = (0..members.len())
        .map(|member| {
            (0..positions)
                .map(|position| tailwind::classes(flat[member][position], target))
                .collect()
        })
        .collect();
    let mut extra: Vec<Vec<Vec<String>>> = vec![vec![Vec::new(); positions]; members.len()];

    if let Some(interaction) = &component.interaction {
        let mut unexpressed = false;
        for (rest, rest_member) in members.iter().enumerate() {
            if rest_member.values.get(interaction.axis) != Some(&interaction.rest) {
                continue;
            }
            for (value, state) in &interaction.states {
                let Some(target) = members.iter().position(|member| {
                    member
                        .values
                        .iter()
                        .enumerate()
                        .all(|(axis, member_value)| {
                            if axis == interaction.axis {
                                member_value == value
                            } else {
                                Some(member_value) == rest_member.values.get(axis)
                            }
                        })
                }) else {
                    continue;
                };
                for position in 0..positions {
                    if !same_payload(flat[rest][position], flat[target][position]) {
                        unexpressed = true;
                    }
                    let variant = state.variant(position == 0);
                    let (from, to) = (&classes[rest][position], &classes[target][position]);
                    for class in to {
                        if !from.contains(class) {
                            extra[rest][position].push(format!("{variant}:{}", class.name));
                        }
                    }
                    for class in from {
                        if to.iter().any(|other| other.group == class.group) {
                            continue;
                        }
                        match tailwind::reset(&class.group, flat[target][position]) {
                            Some(reset) => extra[rest][position].push(format!("{variant}:{reset}")),
                            None => unexpressed = true,
                        }
                    }
                }
            }
        }
        if unexpressed {
            findings.push(Finding::new(
                Some(component.design),
                APPROXIMATED,
                format!(
                    "Some differences between the interaction states of {} have no pseudo-class form; the explicit state prop still renders them",
                    component.name
                ),
            ));
        }
        let grouped = extra
            .iter()
            .flatten()
            .flatten()
            .any(|class| class.starts_with("group-"));
        if grouped {
            for member_classes in &mut classes {
                if let Some(root) = member_classes.first_mut() {
                    root.insert(
                        0,
                        Class {
                            group: "group".to_owned(),
                            name: "group".to_owned(),
                        },
                    );
                }
            }
        }
    }

    let keys: Vec<String> = members
        .iter()
        .map(|member| component.member_key(member))
        .collect();
    let multiple = members.len() > 1;
    // The props are parameters, which would shadow a style of their name.
    let mut style_names: BTreeSet<String> = file.identifiers.clone();
    let mut uses_cva = false;
    let mut attributes = Vec::new();
    let mut position = 0;
    number_nodes(default, &mut attributes, &mut |node| {
        let here = position;
        position += 1;
        let lists: Vec<Vec<String>> = (0..members.len())
            .map(|member| {
                classes[member][here]
                    .iter()
                    .map(|class| class.name.clone())
                    .chain(extra[member][here].iter().cloned())
                    .collect()
            })
            .collect();
        let class = if lists.iter().all(|list| *list == lists[0]) {
            ClassExpression::Static(lists[0].join(" "))
        } else {
            let base = if here == 0 {
                "root".to_owned()
            } else {
                camel_case(&node.name, "layer")
            };
            let style = first_name(&mut style_names, &format!("{base}Styles"));
            let (definition, call) = cva(component, &style, &lists);
            prelude.push_str(&definition);
            uses_cva = true;
            ClassExpression::Call(call)
        };
        let id = if multiple {
            format!("{{ids[{here}]}}")
        } else {
            quote(&node.id.to_string())
        };
        NodeAttributes {
            class,
            id,
            skip: flat.iter().all(|nodes| nodes[here].hidden) && node.visible_prop.is_none(),
            across: flat.iter().map(|nodes| nodes[here]).collect(),
        }
    });
    if uses_cva {
        file.add("class-variance-authority", "cva", false);
    }
    if multiple {
        let mut table =
            String::from("\nconst fantaMembers: Record<string, number | undefined> = {\n");
        let mut seen = BTreeSet::new();
        for (index, key) in keys.iter().enumerate() {
            // A later member with the same values is unreachable.
            if seen.insert(key) {
                table.push_str(&format!("  {}: {index},\n", quote(key)));
            }
        }
        table.push_str("};\n\nconst fantaIds = [\n");
        for nodes in &flat {
            let ids: Vec<String> = nodes
                .iter()
                .map(|node| quote(&node.id.to_string()))
                .collect();
            table.push_str(&format!("  [{}],\n", ids.join(", ")));
        }
        table.push_str("];\n");
        prelude.insert_str(0, &table);
    }
    let jsx = Emitter {
        target,
        module,
        file,
        attributes: &attributes,
        root_class_prop: true,
        findings,
    }
    .component_root(component, default);
    let mut body = String::new();
    if multiple {
        body.push_str(&format!(
            "  const member = fantaMembers[{}] ?? {};\n  const ids = fantaIds[member] ?? [];\n",
            key_expression(component),
            component.default_member
        ));
    }
    body.push_str(&format!("  return (\n{}\n  );\n", render(&jsx, 2)));
    body
}

/// Members that do not share a structure: one whole tree per member.
fn switch_body(
    target: Target,
    module: &CodeModule,
    component: &CodeComponent,
    file: &mut TsFile,
    findings: &mut Vec<Finding>,
) -> String {
    let mut body = format!("  switch ({}) {{\n", key_expression(component));
    let mut seen = BTreeSet::new();
    let order: Vec<usize> = (0..component.members.len())
        .filter(|index| *index != component.default_member)
        .chain(std::iter::once(component.default_member))
        .collect();
    for index in order {
        let member = &component.members[index];
        let key = component.member_key(member);
        if index != component.default_member && !seen.insert(key.clone()) {
            continue;
        }
        let mut attributes = Vec::new();
        number_nodes(&member.root, &mut attributes, &mut |node| NodeAttributes {
            class: ClassExpression::Static(class_names(&tailwind::classes(node, target))),
            id: quote(&node.id.to_string()),
            skip: node.hidden && node.visible_prop.is_none(),
            across: Vec::new(),
        });
        let jsx = Emitter {
            target,
            module,
            file: &mut *file,
            attributes: &attributes,
            root_class_prop: true,
            findings: &mut *findings,
        }
        .component_root(component, &member.root);
        if index == component.default_member {
            body.push_str("    default:\n");
        } else {
            body.push_str(&format!("    case {}:\n", quote(&key)));
        }
        body.push_str(&format!("      return (\n{}\n      );\n", render(&jsx, 4)));
    }
    body.push_str("  }\n");
    body
}

/// A `cva` definition for one node and the call that applies it: classes
/// every member shares are the base, a class that exactly the members with
/// one axis value share goes under that value, and the rest go to compound
/// variants per member.
fn cva(component: &CodeComponent, name: &str, lists: &[Vec<String>]) -> (String, String) {
    let members = &component.members;
    let base: Vec<&String> = lists[component.default_member]
        .iter()
        .filter(|class| lists.iter().all(|list| list.contains(class)))
        .collect();
    let mut remaining: Vec<&String> = Vec::new();
    for list in lists {
        for class in list {
            if !base.contains(&class) && !remaining.contains(&class) {
                remaining.push(class);
            }
        }
    }
    let mut by_value: BTreeMap<(usize, usize), Vec<&String>> = BTreeMap::new();
    let mut compounds: Vec<Vec<&String>> = vec![Vec::new(); members.len()];
    for class in remaining {
        let holders: Vec<usize> = (0..members.len())
            .filter(|member| lists[*member].contains(class))
            .collect();
        let axis_value = component
            .axes
            .iter()
            .enumerate()
            .find_map(|(axis, code_axis)| {
                let value = members[holders[0]].values.get(axis)?;
                let with_value: Vec<usize> = (0..members.len())
                    .filter(|member| members[*member].values.get(axis) == Some(value))
                    .collect();
                (with_value == holders).then(|| {
                    (
                        axis,
                        code_axis
                            .values
                            .iter()
                            .position(|known| known == value)
                            .unwrap_or(0),
                    )
                })
            });
        match axis_value {
            Some(key) => by_value.entry(key).or_default().push(class),
            None => {
                for holder in holders {
                    compounds[holder].push(class);
                }
            }
        }
    }
    let compound = compounds.iter().any(|classes| !classes.is_empty());
    let used: Vec<usize> = (0..component.axes.len())
        .filter(|axis| compound || by_value.keys().any(|(used, _)| used == axis))
        .collect();
    let join = |classes: &[&String]| {
        classes
            .iter()
            .map(|class| class.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut definition = format!("\nconst {name} = cva({}", quote(&join(&base)));
    if !used.is_empty() {
        definition.push_str(", {\n  variants: {\n");
        for axis in &used {
            let code_axis = &component.axes[*axis];
            definition.push_str(&format!("    {}: {{\n", code_axis.prop));
            for (index, value) in code_axis.values.iter().enumerate() {
                let classes = by_value
                    .get(&(*axis, index))
                    .map(|classes| join(classes))
                    .unwrap_or_default();
                definition.push_str(&format!(
                    "      {}: {},\n",
                    object_key(value),
                    quote(&classes)
                ));
            }
            definition.push_str("    },\n");
        }
        definition.push_str("  },\n");
        if compound {
            definition.push_str("  compoundVariants: [\n");
            for (member, classes) in members.iter().zip(&compounds) {
                if classes.is_empty() {
                    continue;
                }
                let selectors: Vec<String> = component
                    .axes
                    .iter()
                    .zip(&member.values)
                    .map(|(axis, value)| format!("{}: {}", axis.prop, cva_value(value)))
                    .collect();
                definition.push_str(&format!(
                    "    {{ {}, class: {} }},\n",
                    selectors.join(", "),
                    quote(&join(classes))
                ));
            }
            definition.push_str("  ],\n");
        }
        definition.push('}');
    }
    definition.push_str(");\n");
    let arguments: Vec<String> = used
        .iter()
        .map(|axis| cva_argument(&component.axes[*axis]))
        .collect();
    let call = if arguments.is_empty() {
        format!("{name}()")
    } else {
        format!("{name}({{ {} }})", arguments.join(", "))
    };
    (definition, call)
}

/// The key a member is selected by, `"Size=" + size + ", State=" + state`:
/// design names enter the code only as string literals.
fn key_expression(component: &CodeComponent) -> String {
    let parts: Vec<String> = component
        .axes
        .iter()
        .enumerate()
        .map(|(index, axis)| {
            let separator = if index == 0 { "" } else { ", " };
            format!(
                "{} + {}",
                quote(&format!("{separator}{}=", axis.name)),
                axis.prop
            )
        })
        .collect();
    if parts.is_empty() {
        "\"\"".to_owned()
    } else {
        parts.join(" + ")
    }
}

/// cva types the variant keys `true` and `false` as booleans, so an axis
/// with those values is passed as one.
fn cva_argument(axis: &CodeAxis) -> String {
    let prop = &axis.prop;
    let booleans = axis
        .values
        .iter()
        .filter(|value| is_boolean_key(value))
        .count();
    if booleans == 0 {
        prop.clone()
    } else if booleans == axis.values.len() {
        format!("{prop}: {prop} === \"true\"")
    } else {
        format!("{prop}: {prop} === \"true\" ? true : {prop} === \"false\" ? false : {prop}")
    }
}

fn cva_value(value: &str) -> String {
    if is_boolean_key(value) {
        value.to_owned()
    } else {
        quote(value)
    }
}

fn is_boolean_key(value: &str) -> bool {
    value == "true" || value == "false"
}

/// Whether two members' nodes render the same element, so only their
/// classes differ: a style prop has no pseudo-class form.
fn same_payload(left: &CodeNode, right: &CodeNode) -> bool {
    let element = match (&left.element, &right.element) {
        (Element::Text(left), Element::Text(right)) if left.prop.is_some() => {
            left.prop == right.prop
        }
        (left, right) => left == right,
    };
    element && left.background_image == right.background_image && left.style == right.style
}

enum ClassExpression {
    Static(String),
    Call(String),
}

struct NodeAttributes<'a> {
    class: ClassExpression,
    /// The `data-fanta-id` attribute value, quoted or in braces.
    id: String,
    /// Hidden in every member and driven by no property.
    skip: bool,
    /// The node in every member of an aligned component, for the values
    /// picked per member; empty for one tree.
    across: Vec<&'a CodeNode>,
}

/// `attributes` gets one entry per node of `root`, in pre-order.
fn number_nodes<'a>(
    root: &'a CodeNode,
    attributes: &mut Vec<NodeAttributes<'a>>,
    make: &mut dyn FnMut(&'a CodeNode) -> NodeAttributes<'a>,
) {
    attributes.push(make(root));
    for child in &root.children {
        number_nodes(child, attributes, make);
    }
}

fn flatten<'a>(node: &'a CodeNode, out: &mut Vec<&'a CodeNode>) {
    out.push(node);
    for child in &node.children {
        flatten(child, out);
    }
}

fn subtree_size(node: &CodeNode) -> usize {
    1 + node.children.iter().map(subtree_size).sum::<usize>()
}

enum Jsx {
    Element {
        tag: String,
        attributes: Vec<String>,
        children: Vec<Jsx>,
    },
    Text(String),
    Expression(String),
    /// `{condition && (child)}` or `{value ?? (child)}`.
    Guarded {
        prefix: String,
        child: Box<Jsx>,
    },
}

struct Emitter<'a> {
    target: Target,
    module: &'a CodeModule,
    file: &'a mut TsFile,
    attributes: &'a [NodeAttributes<'a>],
    /// The root merges the component's `className` prop.
    root_class_prop: bool,
    findings: &'a mut Vec<Finding>,
}

impl Emitter<'_> {
    fn component_root(&mut self, component: &CodeComponent, root: &CodeNode) -> Jsx {
        let mut jsx = self
            .tree(root, &mut 0, true)
            .unwrap_or_else(|| Jsx::Expression("null".to_owned()));
        if let Jsx::Element { attributes, .. } = &mut jsx {
            let id = format!("{}=", id_attribute(self.target));
            let at = attributes
                .iter()
                .position(|attribute| attribute.starts_with(&id))
                .map_or(0, |index| index + 1);
            attributes.insert(at, "{...props}".to_owned());
            let disabled = component.interaction.as_ref().and_then(|interaction| {
                interaction
                    .states
                    .iter()
                    .find(|(_, state)| *state == PseudoState::Disabled)
                    .map(|(value, _)| {
                        (component.axes[interaction.axis].prop.clone(), value.clone())
                    })
            });
            if component.interactive
                && (self.target == Target::Web || self.pressable(root))
                && let Some((prop, value)) = disabled
            {
                attributes.insert(
                    at + 1,
                    format!(
                        "disabled={{{prop} === {} || props.disabled}}",
                        quote(&value)
                    ),
                );
            }
        }
        jsx
    }

    fn tree(&mut self, node: &CodeNode, position: &mut usize, root: bool) -> Option<Jsx> {
        let here = *position;
        let table = self.attributes;
        let Some(attributes) = table.get(here) else {
            *position += subtree_size(node);
            return None;
        };
        if attributes.skip && !root {
            *position += subtree_size(node);
            return None;
        }
        *position += 1;
        let across: &[&CodeNode] = if attributes.across.is_empty() {
            std::slice::from_ref(&node)
        } else {
            &attributes.across
        };
        let base = element_tag(self.target, node);
        let mut tag = match (&node.element, self.target) {
            // The component's name, below.
            (Element::Instance(_), _) => String::new(),
            (_, Target::Web) => base.to_owned(),
            (_, Target::Native) => self.file.native_element(self.module, base),
        };
        let mut list = Vec::new();
        if node.button {
            list.push(
                match self.target {
                    Target::Web => "type=\"button\"",
                    Target::Native => "role=\"button\"",
                }
                .to_owned(),
            );
            if let Some(label) = &node.label {
                list.push(format!("aria-label={}", attribute_string(label)));
            }
        }
        if !node.synthesized {
            list.push(format!("{}={}", id_attribute(self.target), attributes.id));
        }
        let mut classes = match &attributes.class {
            ClassExpression::Static(classes) if classes.is_empty() => None,
            ClassExpression::Static(classes) => Some(ClassValue::Literal(classes.clone())),
            ClassExpression::Call(call) => Some(ClassValue::Expression(call.clone())),
        };
        if node.background_image.is_some() {
            let images: Vec<String> = across
                .iter()
                .filter_map(|member| member.background_image.as_ref())
                .map(|image| self.file.asset(&image.import))
                .collect();
            match self.target {
                Target::Web => list.push(format!(
                    "style={{{{ backgroundImage: `url(${{{}}})` }}}}",
                    choose(&images)
                )),
                Target::Native if base != "ImageBackground" => self.findings.push(Finding::new(
                    Some(node.id),
                    APPROXIMATED,
                    "On React Native a pressable layer draws no image fill, so it is left out",
                )),
                Target::Native => {
                    list.push(format!("source={{{}}}", choose(&images)));
                    let modes: Vec<Option<String>> = across
                        .iter()
                        .map(|member| {
                            member
                                .background_image
                                .as_ref()
                                .map(|image| background_resize_mode(image).to_owned())
                        })
                        .collect();
                    list.extend(attribute("resizeMode", &modes));
                }
            }
        }
        let mut children = Vec::new();
        match &node.element {
            Element::Instance(instance) => {
                let Some(component) = self.module.components.get(instance.component) else {
                    *position += subtree_size(node) - 1;
                    return None;
                };
                tag = component.name.clone();
                self.file.component(component);
                let uses: Vec<&InstanceUse> = across
                    .iter()
                    .filter_map(|member| match &member.element {
                        Element::Instance(instance) => Some(instance),
                        _ => None,
                    })
                    .collect();
                let mut names: Vec<&str> = Vec::new();
                for instance in &uses {
                    for (name, _) in &instance.props {
                        if !names.contains(&name.as_str()) {
                            names.push(name);
                        }
                    }
                }
                for name in names {
                    let values: Vec<Option<&PropValue>> = uses
                        .iter()
                        .map(|instance| {
                            instance
                                .props
                                .iter()
                                .find(|(prop, _)| prop == name)
                                .map(|(_, value)| value)
                        })
                        .collect();
                    match values.as_slice() {
                        [first, rest @ ..] if rest.iter().all(|value| value == first) => {
                            if let Some(value) = first {
                                list.push(self.prop(name, value));
                            }
                        }
                        _ => {
                            let options: Vec<String> = values
                                .iter()
                                .map(|value| match value {
                                    Some(value) => self.prop_expression(value),
                                    None => "undefined".to_owned(),
                                })
                                .collect();
                            list.push(format!("{name}={{{}}}", choose(&options)));
                        }
                    }
                }
            }
            Element::Text(text) => match &text.prop {
                Some(prop) => children.push(Jsx::Expression(prop.clone())),
                None => {
                    let texts: Vec<&TextContent> = across
                        .iter()
                        .filter_map(|member| match &member.element {
                            Element::Text(text) => Some(text),
                            _ => None,
                        })
                        .collect();
                    if texts.iter().all(|other| other.runs == text.runs) {
                        let span = if text.runs.iter().any(|run| !run.declarations.is_empty()) {
                            self.inline_tag()
                        } else {
                            String::new()
                        };
                        children.extend(text.runs.iter().map(|text_run| run(text_run, &span)));
                    } else {
                        let options: Vec<String> =
                            texts.iter().map(|text| quote(&text.text())).collect();
                        children.push(Jsx::Expression(choose(&options)));
                    }
                }
            },
            Element::Image { .. } => {
                let mut sources = Vec::new();
                let mut alts = Vec::new();
                let mut fits = Vec::new();
                for member in across {
                    if let Element::Image { import, alt } = &member.element {
                        sources.push(self.file.asset(import));
                        alts.push(Some(alt.clone()));
                        fits.push(resize_mode(member));
                    }
                }
                match self.target {
                    Target::Web => {
                        list.push(format!("src={{{}}}", choose(&sources)));
                        list.extend(attribute("alt", &alts));
                    }
                    Target::Native => {
                        list.push(format!("source={{{}}}", choose(&sources)));
                        list.extend(attribute("resizeMode", &fits));
                        let labels: Vec<Option<String>> = alts
                            .into_iter()
                            .map(|alt| alt.filter(|alt| !alt.is_empty()))
                            .collect();
                        if labels.iter().any(Option::is_some) {
                            list.push("role=\"img\"".to_owned());
                            list.extend(attribute("aria-label", &labels));
                        }
                    }
                }
            }
            Element::Svg { paths, .. } => {
                let svgs: Vec<(&[f64; 4], &[SvgPath])> = across
                    .iter()
                    .filter_map(|member| match &member.element {
                        Element::Svg { view_box, paths } => Some((view_box, paths.as_slice())),
                        _ => None,
                    })
                    .collect();
                let view_boxes: Vec<Option<String>> = svgs
                    .iter()
                    .map(|(view_box, _)| {
                        Some(view_box.map(|value| fanta_format::number(value)).join(" "))
                    })
                    .collect();
                list.extend(attribute("viewBox", &view_boxes));
                list.push("fill=\"none\"".to_owned());
                list.push(
                    match self.target {
                        Target::Web => "aria-hidden=\"true\"",
                        Target::Native => "aria-hidden",
                    }
                    .to_owned(),
                );
                let path = match self.target {
                    Target::Web => "path".to_owned(),
                    Target::Native => self.file.native_element(self.module, "Path"),
                };
                for index in 0..paths.len() {
                    let column: Vec<&SvgPath> = svgs
                        .iter()
                        .filter_map(|(_, paths)| paths.get(index))
                        .collect();
                    children.push(Jsx::Element {
                        tag: path.clone(),
                        attributes: path_attributes(&column),
                        children: Vec::new(),
                    });
                }
            }
            Element::Raster { .. } => {
                let mut sources = Vec::new();
                let mut alts = Vec::new();
                let mut boxes = Vec::new();
                for member in across {
                    if let Element::Raster {
                        import,
                        alt,
                        offset,
                        size,
                    } = &member.element
                    {
                        sources.push(self.file.asset(import));
                        alts.push(Some(alt.clone()));
                        // Preflight caps a web image at its container's width.
                        let uncapped = match self.target {
                            Target::Web => " max-w-none",
                            Target::Native => "",
                        };
                        boxes.push(Some(format!(
                            "absolute {} {} w-[{}] h-[{}]{uncapped}",
                            inset("left", offset[0]),
                            inset("top", offset[1]),
                            px(size[0]),
                            px(size[1])
                        )));
                    }
                }
                let (image, mut image_attributes) = match self.target {
                    Target::Web => {
                        let mut image = vec![format!("src={{{}}}", choose(&sources))];
                        image.extend(attribute("alt", &alts));
                        ("img".to_owned(), image)
                    }
                    Target::Native => (
                        self.file.native_element(self.module, "Image"),
                        vec![format!("source={{{}}}", choose(&sources))],
                    ),
                };
                image_attributes.extend(attribute("className", &boxes));
                children.push(Jsx::Element {
                    tag: image,
                    attributes: image_attributes,
                    children: Vec::new(),
                });
            }
            Element::Box => {}
        }
        let passed = if root && self.root_class_prop {
            Some("className")
        } else {
            node.class_prop.as_deref()
        };
        if let Some(passed) = passed {
            classes = Some(ClassValue::Expression(match classes {
                None => passed.to_owned(),
                Some(ClassValue::Literal(literal)) => format!("cn({}, {passed})", quote(&literal)),
                Some(ClassValue::Expression(expression)) => format!("cn({expression}, {passed})"),
            }));
        }
        match classes {
            Some(ClassValue::Literal(literal)) => {
                list.push(format!("className={}", attribute_string(&literal)))
            }
            Some(ClassValue::Expression(expression)) => {
                list.push(format!("className={{{expression}}}"))
            }
            None => {}
        }
        if self.target == Target::Native {
            list.extend(native_style(across));
        }
        if let Some(NodeAction::Navigate(route)) = &node.action {
            match self.target {
                Target::Web => {
                    self.file.add(
                        &format!("{}app/routes", self.file.to_src),
                        "navigate",
                        false,
                    );
                    list.push(format!("onClick={{() => navigate({})}}", quote(route)));
                }
                Target::Native if self.pressable(node) => {
                    self.file.add("expo-router", "router", false);
                    list.push(format!("onPress={{() => router.push({})}}", quote(route)));
                }
                Target::Native => self.findings.push(Finding::new(
                    Some(node.id),
                    INTERACTION_UNSUPPORTED,
                    "On React Native this click target cannot be pressed, so its navigation is left out",
                )),
            }
        }
        if !matches!(
            node.element,
            Element::Text(_) | Element::Svg { .. } | Element::Raster { .. }
        ) {
            for child in &node.children {
                if let Some(child) = self.tree(child, position, false) {
                    children.push(child);
                }
            }
        } else {
            *position += subtree_size(node) - 1;
        }
        if let Some(Slot::Children(prop)) = &node.slot {
            let fallback = std::mem::take(&mut children);
            children.push(guard(format!("{prop} ??"), fallback));
        }
        let mut jsx = Jsx::Element {
            tag,
            attributes: list,
            children,
        };
        if let Some(Slot::Replace(prop)) = &node.slot
            && !root
        {
            jsx = guard(format!("{prop} ??"), vec![jsx]);
        }
        if let Some(prop) = &node.visible_prop
            && !root
        {
            jsx = guard(format!("{prop} &&"), vec![jsx]);
        }
        Some(jsx)
    }

    /// The element of a styled run inside text.
    fn inline_tag(&mut self) -> String {
        match self.target {
            Target::Web => "span".to_owned(),
            Target::Native => self.file.native_element(self.module, "Text"),
        }
    }

    /// Whether the native element takes `onPress`: a pressable, text, an SVG,
    /// or a component whose root is a button.
    fn pressable(&self, node: &CodeNode) -> bool {
        match &node.element {
            Element::Instance(instance) => self
                .module
                .components
                .get(instance.component)
                .is_some_and(|component| component.interactive),
            _ => matches!(
                element_tag(Target::Native, node),
                "Pressable" | "Text" | "Svg"
            ),
        }
    }

    fn prop(&mut self, name: &str, value: &PropValue) -> String {
        match value {
            PropValue::Text(text) | PropValue::Variant(text) => {
                format!("{name}={}", attribute_string(text))
            }
            PropValue::Bool(_) | PropValue::Slot(_) => {
                format!("{name}={{{}}}", self.prop_expression(value))
            }
        }
    }

    /// A property value as a JavaScript expression.
    fn prop_expression(&mut self, value: &PropValue) -> String {
        match value {
            PropValue::Text(text) | PropValue::Variant(text) => quote(text),
            PropValue::Bool(value) => value.to_string(),
            PropValue::Slot(instance) => {
                let Some(component) = self.module.components.get(instance.component) else {
                    return "null".to_owned();
                };
                self.file.component(component);
                let props: Vec<String> = instance
                    .props
                    .iter()
                    .map(|(name, value)| self.prop(name, value))
                    .collect();
                let mut element = format!("<{}", component.name);
                for prop in props {
                    element.push(' ');
                    element.push_str(&prop);
                }
                element.push_str(" />");
                element
            }
        }
    }
}

/// The React Native `style` prop of what NativeWind cannot map, from each
/// member's values.
fn native_style(across: &[&CodeNode]) -> Option<String> {
    let keys: BTreeSet<&str> = across
        .iter()
        .flat_map(|member| member.style.keys().copied())
        .collect();
    if keys.is_empty() {
        return None;
    }
    let entries: Vec<String> = keys
        .into_iter()
        .map(|key| {
            let values: Vec<String> = across
                .iter()
                .map(|member| {
                    member
                        .style
                        .get(key)
                        .map_or_else(|| "undefined".to_owned(), |value| quote(value))
                })
                .collect();
            format!("{key}: {}", choose(&values))
        })
        .collect();
    Some(format!("style={{{{ {} }}}}", entries.join(", ")))
}

/// The value every member shares, or each member's own, picked by `member`.
fn choose(options: &[String]) -> String {
    match options {
        [first, rest @ ..] if rest.iter().all(|option| option == first) => first.clone(),
        _ => format!("([{}] as const)[member]", options.join(", ")),
    }
}

/// A JSX attribute from one string per member, absent where a member has
/// none.
fn attribute(name: &str, values: &[Option<String>]) -> Option<String> {
    match values {
        [] => None,
        [first, rest @ ..] if rest.iter().all(|value| value == first) => first
            .as_ref()
            .map(|value| format!("{name}={}", attribute_string(value))),
        _ => {
            let options: Vec<String> = values
                .iter()
                .map(|value| {
                    value
                        .as_deref()
                        .map_or_else(|| "undefined".to_owned(), quote)
                })
                .collect();
            Some(format!("{name}={{{}}}", choose(&options)))
        }
    }
}

/// A JSX attribute from one JavaScript expression per member.
fn expression_attribute(name: &str, values: &[Option<String>]) -> Option<String> {
    match values {
        [] => None,
        [first, rest @ ..] if rest.iter().all(|value| value == first) => {
            first.as_ref().map(|value| format!("{name}={{{value}}}"))
        }
        _ => {
            let options: Vec<String> = values
                .iter()
                .map(|value| value.clone().unwrap_or_else(|| "undefined".to_owned()))
                .collect();
            Some(format!("{name}={{{}}}", choose(&options)))
        }
    }
}

/// The attributes of one path of an SVG, from that path in every member.
fn path_attributes(column: &[&SvgPath]) -> Vec<String> {
    let values = |value: &dyn Fn(&SvgPath) -> Option<String>| -> Vec<Option<String>> {
        column.iter().map(|path| value(path)).collect()
    };
    let mut attributes = Vec::new();
    attributes.extend(attribute("d", &values(&|path| Some(path.d.clone()))));
    attributes.extend(attribute("fill", &values(&|path| path.fill.clone())));
    attributes.extend(attribute(
        "fillRule",
        &values(&|path| (path.fill.is_some() && path.even_odd).then(|| "evenodd".to_owned())),
    ));
    attributes.extend(attribute(
        "stroke",
        &values(&|path| path.stroke.as_ref().map(|stroke| stroke.color.clone())),
    ));
    attributes.extend(expression_attribute(
        "strokeWidth",
        &values(&|path| {
            path.stroke
                .as_ref()
                .map(|stroke| fanta_format::number(stroke.width))
        }),
    ));
    attributes.extend(attribute(
        "strokeLinecap",
        &values(&|path| {
            path.stroke
                .as_ref()
                .filter(|stroke| stroke.cap != "butt")
                .map(|stroke| stroke.cap.to_owned())
        }),
    ));
    attributes.extend(attribute(
        "strokeLinejoin",
        &values(&|path| {
            path.stroke
                .as_ref()
                .filter(|stroke| stroke.join != "miter")
                .map(|stroke| stroke.join.to_owned())
        }),
    ));
    attributes.extend(attribute(
        "strokeDasharray",
        &values(&|path| {
            path.stroke
                .as_ref()
                .filter(|stroke| !stroke.dash.is_empty())
                .map(|stroke| {
                    stroke
                        .dash
                        .iter()
                        .map(|value| fanta_format::number(*value))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
        }),
    ));
    attributes
}

enum ClassValue {
    Literal(String),
    Expression(String),
}

fn guard(prefix: String, mut children: Vec<Jsx>) -> Jsx {
    let child = if children.len() == 1 {
        children.remove(0)
    } else {
        Jsx::Element {
            tag: String::new(),
            attributes: Vec::new(),
            children,
        }
    };
    Jsx::Guarded {
        prefix,
        child: Box::new(child),
    }
}

/// A text run: plain, or in `span` (a nested `Text` on native) with its
/// classes.
fn run(run: &TextRun, span: &str) -> Jsx {
    if run.declarations.is_empty() {
        return Jsx::Text(run.text.clone());
    }
    let classes: Vec<String> = run
        .declarations
        .iter()
        .filter_map(tailwind::declaration_class)
        .collect();
    Jsx::Element {
        tag: span.to_owned(),
        attributes: vec![format!(
            "className={}",
            attribute_string(&classes.join(" "))
        )],
        children: vec![Jsx::Text(run.text.clone())],
    }
}

/// The element a node renders as: a DOM tag on the web; on native a React
/// Native component (all text inside `Text`) or react-native-svg's `Svg`.
fn element_tag(target: Target, node: &CodeNode) -> &'static str {
    match target {
        Target::Web if node.button => "button",
        Target::Web => match node.element {
            Element::Box | Element::Raster { .. } | Element::Instance(_) => "div",
            Element::Text(_) => "p",
            Element::Image { .. } => "img",
            Element::Svg { .. } => "svg",
        },
        Target::Native => match node.element {
            Element::Box | Element::Raster { .. } if node.button || node.action.is_some() => {
                "Pressable"
            }
            Element::Box if node.background_image.is_some() => "ImageBackground",
            Element::Box | Element::Raster { .. } | Element::Instance(_) => "View",
            Element::Text(_) => "Text",
            Element::Image { .. } => "Image",
            Element::Svg { .. } => "Svg",
        },
    }
}

/// The attribute that carries the design node id: React Native's `testID`
/// is `data-testid` in a browser.
fn id_attribute(target: Target) -> &'static str {
    match target {
        Target::Web => "data-fanta-id",
        Target::Native => "testID",
    }
}

/// React Native's `resizeMode` for an image's `object-fit`.
fn resize_mode(node: &CodeNode) -> Option<String> {
    node.declarations
        .iter()
        .find(|declaration| declaration.property == Property::ObjectFit)
        .and_then(|declaration| match &declaration.value {
            Value::Literal(fit) if fit == "contain" => Some("contain".to_owned()),
            Value::Literal(fit) if fit == "fill" => Some("stretch".to_owned()),
            Value::Literal(_) => Some("cover".to_owned()),
            Value::Token(_) => None,
        })
}

/// React Native's `resizeMode` for an image fill's CSS `background-size`.
fn background_resize_mode(image: &BackgroundImage) -> &'static str {
    match image.size {
        _ if image.repeat => "repeat",
        "contain" => "contain",
        "100% 100%" => "stretch",
        _ => "cover",
    }
}

fn inset(side: &str, value: f64) -> String {
    if value == 0.0 {
        format!("{side}-0")
    } else {
        format!("{side}-[{}]", px(value))
    }
}

fn render(jsx: &Jsx, depth: usize) -> String {
    let mut out = String::new();
    write_jsx(jsx, depth, &mut out);
    out.truncate(out.trim_end().len());
    out
}

fn write_jsx(jsx: &Jsx, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    match jsx {
        Jsx::Text(text) => out.push_str(&format!("{indent}{}\n", jsx_text(text))),
        Jsx::Expression(expression) => out.push_str(&format!("{indent}{{{expression}}}\n")),
        Jsx::Guarded { prefix, child } => {
            out.push_str(&format!("{indent}{{{prefix} (\n"));
            write_guarded(child, depth + 1, out);
            out.push_str(&format!("{indent})}}\n"));
        }
        Jsx::Element {
            tag,
            attributes,
            children,
        } => {
            let inline_attributes = if attributes.is_empty() {
                String::new()
            } else {
                format!(" {}", attributes.join(" "))
            };
            let multiline = indent.len() + tag.len() + inline_attributes.len() + 3 > LINE_WIDTH;
            let open = if multiline {
                let mut open = format!("{indent}<{tag}\n");
                for attribute in attributes {
                    open.push_str(&format!("{indent}  {attribute}\n"));
                }
                open.push_str(&indent);
                open
            } else {
                format!("{indent}<{tag}{inline_attributes}")
            };
            if children.is_empty() {
                out.push_str(&open);
                out.push_str(if multiline { "/>\n" } else { " />\n" });
                return;
            }
            if let [only] = children.as_slice()
                && let Some(inline) = inline_child(only)
                && !multiline
                && open.len() + inline.len() + tag.len() + 4 <= LINE_WIDTH
            {
                out.push_str(&format!("{open}>{inline}</{tag}>\n"));
                return;
            }
            out.push_str(&open);
            out.push_str(">\n");
            for child in children {
                write_jsx(child, depth + 1, out);
            }
            out.push_str(&format!("{indent}</{tag}>\n"));
        }
    }
}

/// The operand of a guard is already an expression, so a nested guard goes
/// in without braces.
fn write_guarded(jsx: &Jsx, depth: usize, out: &mut String) {
    match jsx {
        Jsx::Guarded { prefix, child } => {
            let indent = "  ".repeat(depth);
            out.push_str(&format!("{indent}{prefix} (\n"));
            write_guarded(child, depth + 1, out);
            out.push_str(&format!("{indent})\n"));
        }
        other => write_jsx(other, depth, out),
    }
}

fn inline_child(jsx: &Jsx) -> Option<String> {
    match jsx {
        Jsx::Text(text) => Some(jsx_text(text)),
        Jsx::Expression(expression) => Some(format!("{{{expression}}}")),
        _ => None,
    }
}

/// Text as JSX: plain when JSX keeps it as written, else a string literal.
fn jsx_text(text: &str) -> String {
    let plain = !text.is_empty()
        && text == text.trim()
        && !text.contains(['{', '}', '<', '>', '&', '\n', '"', '\'', '\\']);
    if plain {
        text.to_owned()
    } else {
        format!("{{{}}}", quote(text))
    }
}

/// A JSX attribute value: a quoted string when JSX keeps it as written,
/// else a string literal in braces.
fn attribute_string(text: &str) -> String {
    if text.contains(['"', '\\', '{', '}', '\n']) {
        format!("{{{}}}", quote(text))
    } else {
        format!("\"{text}\"")
    }
}

fn class_names(classes: &[Class]) -> String {
    classes
        .iter()
        .map(|class| class.name.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A JavaScript string literal.
fn quote(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

fn object_key(key: &str) -> String {
    let identifier = key
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
        && key.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '$'
        });
    if identifier {
        key.to_owned()
    } else {
        quote(key)
    }
}

fn first_name(taken: &mut BTreeSet<String>, name: &str) -> String {
    let name = crate::first_free(
        |candidate| taken.contains(candidate),
        |attempt| match attempt {
            1 => name.to_owned(),
            _ => format!("{name}{attempt}"),
        },
    );
    taken.insert(name.clone());
    name
}

/// Imports of one TypeScript file.
struct TsFile {
    /// From this file's directory to the package's `src/`.
    to_src: &'static str,
    named: BTreeMap<(bool, String), BTreeSet<(bool, String)>>,
    defaults: BTreeMap<String, String>,
    identifiers: BTreeSet<String>,
}

impl TsFile {
    fn new(to_src: &'static str) -> Self {
        Self {
            to_src,
            named: BTreeMap::new(),
            defaults: BTreeMap::new(),
            identifiers: BTreeSet::new(),
        }
    }

    fn add(&mut self, module: &str, name: &str, type_only: bool) {
        self.named
            .entry((module.starts_with('.'), module.to_owned()))
            .or_default()
            .insert((type_only, name.to_owned()));
    }

    fn component(&mut self, component: &CodeComponent) {
        let module = format!("{}{}", self.to_src, component.directory());
        let module = module.replacen("../../../components/", "../../", 1);
        self.add(&module, &component.name, false);
    }

    /// The identifier a React Native element has in this file, with its
    /// import: react-native-svg's through `lib/svg`, which registers them with
    /// NativeWind. A component or screen of the design keeps its own name, so
    /// an element that shares it is imported as `Native<Name>`.
    fn native_element(&mut self, module: &CodeModule, name: &str) -> String {
        let source = match name {
            "Svg" | "Path" => format!("{}lib/svg", self.to_src),
            _ => "react-native".to_owned(),
        };
        let declared = |candidate: &str| {
            module
                .components
                .iter()
                .any(|component| component.name == candidate)
                || module.screens.iter().any(|screen| screen.name == candidate)
        };
        if !declared(name) {
            self.add(&source, name, false);
            return name.to_owned();
        }
        let alias = crate::first_free(declared, |attempt| match attempt {
            1 => format!("Native{name}"),
            _ => format!("Native{name}{attempt}"),
        });
        self.add(&source, &format!("{name} as {alias}"), false);
        alias
    }

    /// The identifier an image is imported as.
    fn asset(&mut self, file: &str) -> String {
        let path = format!("{}assets/{file}", self.to_src);
        if let Some(identifier) = self.defaults.get(&path) {
            return identifier.clone();
        }
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let identifier = first_name(
            &mut self.identifiers,
            &format!("{}Image", camel_case(stem, "image")),
        );
        self.defaults.insert(path, identifier.clone());
        identifier
    }

    fn imports(&self) -> String {
        let mut out = String::new();
        for ((_, module), names) in &self.named {
            let types: Vec<&str> = names
                .iter()
                .filter(|(type_only, _)| *type_only)
                .map(|(_, name)| name.as_str())
                .collect();
            let values: Vec<&str> = names
                .iter()
                .filter(|(type_only, _)| !*type_only)
                .map(|(_, name)| name.as_str())
                .collect();
            if !values.is_empty() {
                out.push_str(&format!(
                    "import {{ {} }} from {};\n",
                    values.join(", "),
                    quote(module)
                ));
            }
            if !types.is_empty() {
                out.push_str(&format!(
                    "import type {{ {} }} from {};\n",
                    types.join(", "),
                    quote(module)
                ));
            }
        }
        for (path, identifier) in &self.defaults {
            out.push_str(&format!("import {identifier} from {};\n", quote(path)));
        }
        out
    }
}

fn stories_file(
    target: Target,
    title: String,
    name: &str,
    stories: &[crate::ir::Story],
    args: impl Fn(&crate::ir::Story) -> Option<Vec<String>>,
) -> String {
    let to_src = if title.starts_with("Screens/") {
        "../../"
    } else {
        "../../../"
    };
    let framework = match target {
        Target::Web => "@storybook/react-vite",
        Target::Native => "@storybook/react-native-web-vite",
    };
    let mut source = format!(
        "import type {{ Meta, StoryObj }} from \"{framework}\";\nimport {{ goldenFrame }} from \"{to_src}lib/golden-frame\";\nimport {{ {name} }} from \"./{name}\";\n\nconst meta = {{\n  title: {},\n  component: {name},\n  decorators: [goldenFrame],\n}} satisfies Meta<typeof {name}>;\n\nexport default meta;\ntype Story = StoryObj<typeof meta>;\n",
        quote(&title)
    );
    for story in stories {
        source.push_str(&format!("\nexport const {}: Story = {{\n", story.export));
        if let Some(args) = args(story).filter(|args| !args.is_empty()) {
            source.push_str(&format!("  args: {{ {} }},\n", args.join(", ")));
        }
        let mut fanta = vec![
            format!("node: {}", quote(&story.node.to_string())),
            format!("golden: {}", quote(&format!("{}.png", story.id))),
        ];
        if !story.mode_classes.is_empty() {
            let modes: Vec<String> = story
                .mode_classes
                .iter()
                .map(|class| quote(class))
                .collect();
            fanta.push(format!("modes: [{}]", modes.join(", ")));
        }
        source.push_str(&format!(
            "  parameters: {{ fanta: {{ {} }} }},\n}};\n",
            fanta.join(", ")
        ));
    }
    source
}

fn routes_file(module: &CodeModule) -> String {
    let mut source = String::from("export const routes = [\n");
    for screen in &module.screens {
        source.push_str(&format!(
            "  {{ path: {}, screen: {} }},\n",
            quote(&screen.route),
            quote(&screen.name)
        ));
    }
    source.push_str(
        "] as const;\n\nexport function navigate(path: string): void {\n  window.location.hash = path;\n}\n\nexport function currentPath(): string {\n  return window.location.hash.slice(1) || \"/\";\n}\n",
    );
    source
}

fn app_file(module: &CodeModule) -> String {
    let mut source = String::from("import { useEffect, useState } from \"react\";\n");
    let mut screens: Vec<&String> = module.screens.iter().map(|screen| &screen.name).collect();
    screens.sort();
    for name in screens {
        source.push_str(&format!(
            "import {{ {name} }} from \"../screens/{name}/{name}\";\n"
        ));
    }
    source.push_str("import { currentPath } from \"./routes\";\n\nexport function App() {\n  const [path, setPath] = useState(currentPath);\n  useEffect(() => {\n    const update = () => setPath(currentPath());\n    window.addEventListener(\"hashchange\", update);\n    return () => window.removeEventListener(\"hashchange\", update);\n  }, []);\n");
    let index = module.screens.iter().find(|screen| screen.route == "/");
    if module.screens.is_empty() {
        source.push_str("  return null;\n}\n");
        return source;
    }
    source.push_str("  switch (path) {\n");
    for screen in &module.screens {
        if screen.route == "/" {
            continue;
        }
        source.push_str(&format!(
            "    case {}:\n      return <{} />;\n",
            quote(&screen.route),
            screen.name
        ));
    }
    let fallback = index
        .or(module.screens.first())
        .map_or("null".to_owned(), |screen| format!("<{} />", screen.name));
    source.push_str(&format!(
        "    default:\n      return {fallback};\n  }}\n}}\n"
    ));
    source
}

fn cn_file(theme: &Theme) -> String {
    let sizes: Vec<String> = theme
        .tokens
        .values()
        .filter(|token| token.group == TokenGroup::Typography)
        .map(|token| quote(&token.name))
        .collect();
    let head = "import { clsx, type ClassValue } from \"clsx\";\n";
    let tail = "\nexport function cn(...inputs: ClassValue[]): string {\n  return twMerge(clsx(inputs));\n}\n";
    if sizes.is_empty() {
        return format!("{head}import {{ twMerge }} from \"tailwind-merge\";\n{tail}");
    }
    format!(
        "{head}import {{ extendTailwindMerge }} from \"tailwind-merge\";\n\n// The theme's font sizes are `text-<token>` classes, which tailwind-merge\n// would otherwise read as colors and drop beside a text color.\nconst twMerge = extendTailwindMerge({{\n  extend: {{ classGroups: {{ \"font-size\": [{{ text: [{}] }}] }} }},\n}});\n{tail}",
        sizes.join(", ")
    )
}
