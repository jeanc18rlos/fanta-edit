//! The React web target: a file per component (cva variants, typed props),
//! a file per screen, their stories, the hash router and the package index.

use std::collections::{BTreeMap, BTreeSet};

use crate::ir::{
    CodeComponent, CodeModule, CodeNode, Element, NodeAction, PropKind, PropValue, PseudoState,
    Slot, TextRun, camel_case, px,
};
use crate::tailwind::{self, Class};
use crate::theme::{Theme, TokenGroup};
use crate::{APPROXIMATED, Finding};

const GOLDEN_FRAME: &str = include_str!("../assets/web/src/lib/golden-frame.tsx");
/// Opening tags longer than this break one attribute per line.
const LINE_WIDTH: usize = 100;

pub(crate) fn emit(
    module: &CodeModule,
    theme: &Theme,
    files: &mut BTreeMap<String, Vec<u8>>,
    findings: &mut Vec<Finding>,
) {
    for (path, bytes) in &module.assets {
        files.insert(path.clone(), bytes.clone());
    }
    for component in &module.components {
        let directory = format!("web/src/{}", component.directory());
        let name = &component.name;
        files.insert(
            format!("{directory}/{name}.tsx"),
            component_file(module, component, findings).into_bytes(),
        );
        files.insert(
            format!("{directory}/{name}.stories.tsx"),
            stories_file(component.title(), name, &component.stories, |story| {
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
            })
            .into_bytes(),
        );
        files.insert(
            format!("{directory}/index.ts"),
            format!("export {{ {name} }} from \"./{name}\";\nexport type {{ {name}Props }} from \"./{name}\";\n")
                .into_bytes(),
        );
    }
    for screen in &module.screens {
        let directory = format!("web/src/screens/{}", screen.name);
        let mut file = TsFile::new("../../");
        let mut attributes = Vec::new();
        number_nodes(&screen.root, &mut attributes, &mut |node| NodeAttributes {
            class: ClassExpression::Static(class_names(&tailwind::classes(node))),
            id: quote(&node.id.to_string()),
            skip: node.hidden && node.visible_prop.is_none(),
        });
        let body = Emitter {
            module,
            file: &mut file,
            attributes: &attributes,
            root_class_prop: false,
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
                format!("Screens/{}", screen.name),
                &screen.name,
                &screen.stories,
                |_| None,
            )
            .into_bytes(),
        );
    }
    files.insert(
        "web/src/app/routes.ts".to_owned(),
        routes_file(module).into_bytes(),
    );
    files.insert(
        "web/src/app/App.tsx".to_owned(),
        app_file(module).into_bytes(),
    );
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
    files.insert("web/src/index.ts".to_owned(), index.into_bytes());
    files.insert("web/src/lib/cn.ts".to_owned(), cn_file(theme).into_bytes());
    files.insert(
        "web/src/lib/golden-frame.tsx".to_owned(),
        GOLDEN_FRAME.as_bytes().to_vec(),
    );
}

fn component_file(
    module: &CodeModule,
    component: &CodeComponent,
    findings: &mut Vec<Finding>,
) -> String {
    let name = &component.name;
    let mut file = TsFile::new("../../../");
    let Some(default) = component.members.get(component.default_member) else {
        return format!("export function {name}() {{\n  return null;\n}}\n");
    };
    file.add("react", "ComponentPropsWithoutRef", true);
    file.add("../../../lib/cn", "cn", false);

    let mut prelude = String::new();
    let body = if component.aligned {
        aligned_body(module, component, &mut file, &mut prelude, findings)
    } else {
        switch_body(module, component, &mut file)
    };

    let root_type = match &default.root.element {
        Element::Instance(instance) => module.components.get(instance.component).map_or_else(
            || "\"div\"".to_owned(),
            |inner| format!("typeof {}", inner.name),
        ),
        _ => quote(&root_tag(&default.root)),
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
                .map(|position| tailwind::classes(flat[member][position]))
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
    let key_expression = format!(
        "`{}`",
        component
            .axes
            .iter()
            .map(|axis| format!(
                "{}=${{{}}}",
                axis.name.replace('`', "").replace("${", ""),
                axis.prop
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let multiple = members.len() > 1;
    let mut style_names = BTreeSet::new();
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
        }
    });
    if !style_names.is_empty() {
        file.add("class-variance-authority", "cva", false);
    }
    if multiple {
        let mut table =
            String::from("\nconst fantaIds: Record<string, readonly string[] | undefined> = {\n");
        for (key, nodes) in keys.iter().zip(&flat) {
            let ids: Vec<String> = nodes
                .iter()
                .map(|node| quote(&node.id.to_string()))
                .collect();
            table.push_str(&format!("  {}: [{}],\n", quote(key), ids.join(", ")));
        }
        table.push_str("};\n");
        prelude.insert_str(0, &table);
    }
    let jsx = Emitter {
        module,
        file,
        attributes: &attributes,
        root_class_prop: true,
    }
    .component_root(component, default);
    let mut body = String::new();
    if multiple {
        body.push_str(&format!(
            "  const ids = fantaIds[{key_expression}] ?? fantaIds[{}] ?? [];\n",
            quote(&keys[component.default_member])
        ));
    }
    body.push_str(&format!("  return (\n{}\n  );\n", render(&jsx, 2)));
    body
}

/// Members that do not share a structure: one whole tree per member.
fn switch_body(module: &CodeModule, component: &CodeComponent, file: &mut TsFile) -> String {
    let key_expression = format!(
        "`{}`",
        component
            .axes
            .iter()
            .map(|axis| format!(
                "{}=${{{}}}",
                axis.name.replace('`', "").replace("${", ""),
                axis.prop
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut body = format!("  switch ({key_expression}) {{\n");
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
            class: ClassExpression::Static(class_names(&tailwind::classes(node))),
            id: quote(&node.id.to_string()),
            skip: node.hidden && node.visible_prop.is_none(),
        });
        let jsx = Emitter {
            module,
            file: &mut *file,
            attributes: &attributes,
            root_class_prop: true,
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
                    .map(|(axis, value)| format!("{}: {}", axis.prop, quote(value)))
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
    let arguments: Vec<&str> = used
        .iter()
        .map(|axis| component.axes[*axis].prop.as_str())
        .collect();
    let call = if arguments.is_empty() {
        format!("{name}()")
    } else {
        format!("{name}({{ {} }})", arguments.join(", "))
    };
    (definition, call)
}

enum ClassExpression {
    Static(String),
    Call(String),
}

struct NodeAttributes {
    class: ClassExpression,
    /// The `data-fanta-id` attribute value, quoted or in braces.
    id: String,
    /// Hidden in every member and driven by no property.
    skip: bool,
}

/// `attributes` gets one entry per node of `root`, in pre-order.
fn number_nodes(
    root: &CodeNode,
    attributes: &mut Vec<NodeAttributes>,
    make: &mut dyn FnMut(&CodeNode) -> NodeAttributes,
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
    module: &'a CodeModule,
    file: &'a mut TsFile,
    attributes: &'a [NodeAttributes],
    /// The root merges the component's `className` prop.
    root_class_prop: bool,
}

impl Emitter<'_> {
    fn component_root(&mut self, component: &CodeComponent, root: &CodeNode) -> Jsx {
        let mut jsx = self
            .tree(root, &mut 0, true)
            .unwrap_or_else(|| Jsx::Expression("null".to_owned()));
        if let Jsx::Element { attributes, .. } = &mut jsx {
            let at = attributes
                .iter()
                .position(|attribute| attribute.starts_with("data-fanta-id="))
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
        let Some(attributes) = self.attributes.get(here) else {
            *position += subtree_size(node);
            return None;
        };
        if attributes.skip && !root {
            *position += subtree_size(node);
            return None;
        }
        *position += 1;
        let mut tag = root_tag(node);
        let mut list = Vec::new();
        if node.button {
            list.push("type=\"button\"".to_owned());
        }
        list.push(format!("data-fanta-id={}", attributes.id));
        let mut classes = match &attributes.class {
            ClassExpression::Static(classes) if classes.is_empty() => None,
            ClassExpression::Static(classes) => Some(ClassValue::Literal(classes.clone())),
            ClassExpression::Call(call) => Some(ClassValue::Expression(call.clone())),
        };
        if let Some(image) = &node.background_image {
            let identifier = self.file.asset(&image.import);
            list.push(format!(
                "style={{{{ backgroundImage: `url(${{{identifier}}})` }}}}"
            ));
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
                for (name, value) in &instance.props {
                    list.push(self.prop(name, value));
                }
            }
            Element::Text(text) => match &text.prop {
                Some(prop) => children.push(Jsx::Expression(prop.clone())),
                None => children.extend(text.runs.iter().map(run)),
            },
            Element::Image { import, alt } => {
                list.push(format!("src={{{}}}", self.file.asset(import)));
                list.push(format!("alt={}", quote(alt)));
            }
            Element::Svg { view_box, paths } => {
                list.push(format!(
                    "viewBox=\"{}\"",
                    view_box.map(|value| fanta_format::number(value)).join(" ")
                ));
                list.push("fill=\"none\"".to_owned());
                list.push("aria-hidden=\"true\"".to_owned());
                for path in paths {
                    let mut path_attributes = vec![format!("d={}", quote(&path.d))];
                    if let Some(fill) = &path.fill {
                        path_attributes.push(format!("fill={}", quote(fill)));
                        if path.even_odd {
                            path_attributes.push("fillRule=\"evenodd\"".to_owned());
                        }
                    }
                    if let Some(stroke) = &path.stroke {
                        path_attributes.push(format!("stroke={}", quote(&stroke.color)));
                        path_attributes.push(format!(
                            "strokeWidth={{{}}}",
                            fanta_format::number(stroke.width)
                        ));
                        if stroke.cap != "butt" {
                            path_attributes.push(format!("strokeLinecap=\"{}\"", stroke.cap));
                        }
                        if stroke.join != "miter" {
                            path_attributes.push(format!("strokeLinejoin=\"{}\"", stroke.join));
                        }
                        if !stroke.dash.is_empty() {
                            let dash: Vec<String> = stroke
                                .dash
                                .iter()
                                .map(|value| fanta_format::number(*value))
                                .collect();
                            path_attributes.push(format!("strokeDasharray=\"{}\"", dash.join(" ")));
                        }
                    }
                    children.push(Jsx::Element {
                        tag: "path".to_owned(),
                        attributes: path_attributes,
                        children: Vec::new(),
                    });
                }
            }
            Element::Raster {
                import,
                alt,
                offset,
                size,
            } => {
                let identifier = self.file.asset(import);
                children.push(Jsx::Element {
                    tag: "img".to_owned(),
                    attributes: vec![
                        format!("src={{{identifier}}}"),
                        format!("alt={}", quote(alt)),
                        format!(
                            "className=\"absolute {} {} w-[{}] h-[{}] max-w-none\"",
                            inset("left", offset[0]),
                            inset("top", offset[1]),
                            px(size[0]),
                            px(size[1])
                        ),
                    ],
                    children: Vec::new(),
                });
            }
            Element::Box => {}
        }
        if root && self.root_class_prop {
            classes = Some(ClassValue::Expression(match classes {
                None => "className".to_owned(),
                Some(ClassValue::Literal(literal)) => format!("cn({}, className)", quote(&literal)),
                Some(ClassValue::Expression(expression)) => format!("cn({expression}, className)"),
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
        if let Some(NodeAction::Navigate(route)) = &node.action {
            self.file.add(
                &format!("{}app/routes", self.file.to_src),
                "navigate",
                false,
            );
            list.push(format!("onClick={{() => navigate({})}}", quote(route)));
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

    fn prop(&mut self, name: &str, value: &PropValue) -> String {
        match value {
            PropValue::Text(text) | PropValue::Variant(text) => {
                format!("{name}={}", attribute_string(text))
            }
            PropValue::Bool(value) => format!("{name}={{{value}}}"),
            PropValue::Slot(instance) => {
                let Some(component) = self.module.components.get(instance.component) else {
                    return format!("{name}={{null}}");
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
                format!("{name}={{{element}}}")
            }
        }
    }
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

fn run(run: &TextRun) -> Jsx {
    if run.declarations.is_empty() {
        return Jsx::Text(run.text.clone());
    }
    let classes: Vec<String> = run
        .declarations
        .iter()
        .filter_map(tailwind::declaration_class)
        .collect();
    Jsx::Element {
        tag: "span".to_owned(),
        attributes: vec![format!(
            "className={}",
            attribute_string(&classes.join(" "))
        )],
        children: vec![Jsx::Text(run.text.clone())],
    }
}

fn root_tag(node: &CodeNode) -> String {
    if node.button {
        return "button".to_owned();
    }
    match node.element {
        Element::Box | Element::Raster { .. } | Element::Instance(_) => "div",
        Element::Text(_) => "p",
        Element::Image { .. } => "img",
        Element::Svg { .. } => "svg",
    }
    .to_owned()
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
    /// From this file's directory to `web/src/`.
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
    let mut source = format!(
        "import type {{ Meta, StoryObj }} from \"@storybook/react-vite\";\nimport {{ goldenFrame }} from \"{to_src}lib/golden-frame\";\nimport {{ {name} }} from \"./{name}\";\n\nconst meta = {{\n  title: {},\n  component: {name},\n  decorators: [goldenFrame],\n}} satisfies Meta<typeof {name}>;\n\nexport default meta;\ntype Story = StoryObj<typeof meta>;\n",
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
