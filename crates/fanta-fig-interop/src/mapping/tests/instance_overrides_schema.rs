//! Instance overrides: symbolOverrides, nested routing, swaps, prop assignments.

use super::*;
use fanta_doc::component::ComponentPropKind;

// =============================================================================
// Component property SCHEMA import + DEFAULTS (componentPropDefs)
// =============================================================================

#[test]
fn component_prop_defs_parse_onto_component_def() {
    // A SYMBOL exposing a TEXT prop ("Label", default "Click") and a BOOL prop
    // ("Show Icon", default true). Both must land on ComponentDef.props with the
    // right kind + default.
    let label_prop = guid(8, 1);
    let icon_prop = guid(8, 2);
    let fig = doc_from(vec![o(
        "NodeChange",
        vec![
            ("guid", guid(0, 1)),
            ("type", KiwiValue::Enum("SYMBOL".into())),
            ("name", KiwiValue::String("Button".to_owned())),
            ("size", vector(120.0, 40.0)),
            (
                "componentPropDefs",
                KiwiValue::array(vec![
                    prop_def(label_prop, "Label", "TEXT", var_value_text("Click")),
                    prop_def(icon_prop, "Show Icon", "BOOL", var_value_bool(true)),
                ]),
            ),
        ],
    )]);
    let (doc, report, _) = fig_to_doc(&fig).unwrap();
    assert_eq!(report.component_props, 2, "two props parsed onto the def");
    let def = doc.components.defs.values().next().unwrap();
    let label = def.props.iter().find(|p| p.name == "Label").unwrap();
    assert!(matches!(
        label.kind,
        fanta_doc::component::ComponentPropKind::Text
    ));
    assert_eq!(
        label.default,
        VarValue::String {
            value: "Click".into()
        }
    );
    let icon = def.props.iter().find(|p| p.name == "Show Icon").unwrap();
    assert!(matches!(
        icon.kind,
        fanta_doc::component::ComponentPropKind::Bool
    ));
    assert_eq!(icon.default, VarValue::Boolean { value: true });
}

#[test]
fn unset_prop_default_drives_bound_text_on_expand() {
    // A SYMBOL exposes a TEXT prop ("Label", default "Default Label"); its TEXT
    // child binds TEXT_DATA to that prop. An INSTANCE that assigns NOTHING must
    // still render the prop DEFAULT, not the master's authored "Placeholder".
    let label_prop = guid(9, 1);
    let fig = doc_from(vec![
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 1)),
                ("type", KiwiValue::Enum("SYMBOL".into())),
                ("name", KiwiValue::String("Button".to_owned())),
                ("size", vector(120.0, 40.0)),
                (
                    "componentPropDefs",
                    KiwiValue::array(vec![prop_def(
                        label_prop.clone(),
                        "Label",
                        "TEXT",
                        var_value_text("Default Label"),
                    )]),
                ),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 2)),
                ("parentIndex", parent_index(0, 1)),
                ("type", KiwiValue::Enum("TEXT".into())),
                ("name", KiwiValue::String("Label".to_owned())),
                ("size", vector(120.0, 40.0)),
                ("textData", text_data("Placeholder")),
                ("fontSize", KiwiValue::Float(16.0)),
                (
                    "componentPropRefs",
                    KiwiValue::array(vec![o(
                        "ComponentPropRef",
                        vec![
                            ("defID", label_prop),
                            (
                                "componentPropNodeField",
                                KiwiValue::Enum("TEXT_DATA".into()),
                            ),
                        ],
                    )]),
                ),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 3)),
                ("type", KiwiValue::Enum("INSTANCE".into())),
                ("name", KiwiValue::String("Btn instance".to_owned())),
                ("size", vector(120.0, 40.0)),
                (
                    "symbolData",
                    o("SymbolData", vec![("symbolID", guid(0, 1))]),
                ),
                // NO componentPropAssignments — the instance relies on the default.
            ],
        ),
    ]);
    let (doc, _, _) = fig_to_doc(&fig).unwrap();
    let expanded = expand_only_instance(&doc);
    let label = expanded.iter().find_map(|e| match &e.node.data {
        NodeData::Text(t) => Some(t.content.clone()),
        _ => None,
    });
    assert_eq!(
        label.as_deref(),
        Some("Default Label"),
        "the prop DEFAULT (not the master placeholder) renders when the instance \
         leaves the prop unset"
    );
}

#[test]
fn assigned_prop_overrides_its_default() {
    // Same master as above, but the instance DOES assign "Label" = "Explicit".
    // The assignment must win; the default must not also fire (no double-apply).
    let label_prop = guid(10, 1);
    let fig = doc_from(vec![
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 1)),
                ("type", KiwiValue::Enum("SYMBOL".into())),
                ("name", KiwiValue::String("Button".to_owned())),
                ("size", vector(120.0, 40.0)),
                (
                    "componentPropDefs",
                    KiwiValue::array(vec![prop_def(
                        label_prop.clone(),
                        "Label",
                        "TEXT",
                        var_value_text("Default Label"),
                    )]),
                ),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 2)),
                ("parentIndex", parent_index(0, 1)),
                ("type", KiwiValue::Enum("TEXT".into())),
                ("name", KiwiValue::String("Label".to_owned())),
                ("size", vector(120.0, 40.0)),
                ("textData", text_data("Placeholder")),
                ("fontSize", KiwiValue::Float(16.0)),
                (
                    "componentPropRefs",
                    KiwiValue::array(vec![o(
                        "ComponentPropRef",
                        vec![
                            ("defID", label_prop.clone()),
                            (
                                "componentPropNodeField",
                                KiwiValue::Enum("TEXT_DATA".into()),
                            ),
                        ],
                    )]),
                ),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 3)),
                ("type", KiwiValue::Enum("INSTANCE".into())),
                ("name", KiwiValue::String("Btn instance".to_owned())),
                ("size", vector(120.0, 40.0)),
                (
                    "symbolData",
                    o("SymbolData", vec![("symbolID", guid(0, 1))]),
                ),
                (
                    "componentPropAssignments",
                    KiwiValue::array(vec![o(
                        "ComponentPropAssignment",
                        vec![
                            ("defID", label_prop),
                            ("value", prop_value_text("Explicit")),
                        ],
                    )]),
                ),
            ],
        ),
    ]);
    let (doc, report, _) = fig_to_doc(&fig).unwrap();
    assert_eq!(
        report.instances_with_prop_values, 1,
        "the assignment populated typed prop_values"
    );
    let expanded = expand_only_instance(&doc);
    let label = expanded.iter().find_map(|e| match &e.node.data {
        NodeData::Text(t) => Some(t.content.clone()),
        _ => None,
    });
    assert_eq!(label.as_deref(), Some("Explicit"));
}

/// Adobe's Spectrum button as Figma stores it: the set is a FRAME flagged
/// `isStateGroup`, on a page, that names and types every property, and each
/// variant holds thin definitions that only point at the set's. `instance_assignments` are
/// the placed instance's property values.
fn button_set_doc(instance_assignments: Vec<KiwiValue>) -> FigDocument {
    let symbol = |id: u32, name: &str, extra: Vec<(&str, KiwiValue)>| {
        let mut fields = vec![
            ("guid", guid(0, id)),
            ("type", KiwiValue::Enum("SYMBOL".into())),
            ("name", KiwiValue::String(name.to_owned())),
            ("size", vector(120.0, 40.0)),
        ];
        fields.extend(extra);
        o("NodeChange", fields)
    };
    let variant = |id: u32, name: &str, definitions: u32| {
        let definition = |number: u32| guid(definitions, number);
        vec![
            symbol(
                id,
                name,
                vec![
                    ("parentIndex", parent_index(0, 2)),
                    (
                        "componentPropDefs",
                        KiwiValue::array(vec![
                            thin_prop_def(definition(1), guid(7, 1)),
                            thin_prop_def(definition(2), guid(7, 2)),
                            thin_prop_def(definition(3), guid(7, 3)),
                        ]),
                    ),
                ],
            ),
            o(
                "NodeChange",
                vec![
                    ("guid", guid(0, id + 1)),
                    ("parentIndex", parent_index(0, id)),
                    ("type", KiwiValue::Enum("TEXT".into())),
                    ("name", KiwiValue::String("Label".to_owned())),
                    ("size", vector(80.0, 20.0)),
                    ("textData", text_data("Action")),
                    ("fontSize", KiwiValue::Float(14.0)),
                    (
                        "componentPropRefs",
                        KiwiValue::array(vec![prop_ref(definition(1), "TEXT_DATA")]),
                    ),
                ],
            ),
            o(
                "NodeChange",
                vec![
                    ("guid", guid(0, id + 2)),
                    ("parentIndex", parent_index(0, id)),
                    ("type", KiwiValue::Enum("INSTANCE".into())),
                    ("name", KiwiValue::String("Icon".to_owned())),
                    ("size", vector(18.0, 18.0)),
                    (
                        "symbolData",
                        o("SymbolData", vec![("symbolID", guid(0, 60))]),
                    ),
                    (
                        "componentPropRefs",
                        KiwiValue::array(vec![
                            prop_ref(definition(2), "VISIBLE"),
                            prop_ref(definition(3), "OVERRIDDEN_SYMBOL_ID"),
                        ]),
                    ),
                ],
            ),
        ]
    };
    let value = |field: &str, value: KiwiValue| o("ComponentPropValue", vec![(field, value)]);
    let definition = |number: u32, name: &str, ty: &str, initial: KiwiValue| {
        o(
            "ComponentPropDef",
            vec![
                ("id", guid(7, number)),
                ("name", KiwiValue::String(name.to_owned())),
                ("type", KiwiValue::Enum(ty.into())),
                ("initialValue", initial),
            ],
        )
    };
    let mut changes = vec![
        symbol(60, "Placeholder", Vec::new()),
        symbol(61, "Add", Vec::new()),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 0)),
                ("type", KiwiValue::Enum("DOCUMENT".into())),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 1)),
                ("parentIndex", parent_index(0, 0)),
                ("type", KiwiValue::Enum("CANVAS".into())),
                ("name", KiwiValue::String("Darkest Theme".to_owned())),
            ],
        ),
        o(
            "NodeChange",
            vec![
                ("guid", guid(0, 2)),
                ("parentIndex", parent_index(0, 1)),
                ("type", KiwiValue::Enum("FRAME".into())),
                (
                    "name",
                    KiwiValue::String("Button - Desktop - Darkest".to_owned()),
                ),
                ("size", vector(400.0, 200.0)),
                ("isStateGroup", KiwiValue::Bool(true)),
                (
                    "componentPropDefs",
                    KiwiValue::array(vec![
                        definition(1, "Label", "TEXT", prop_value_text("Action")),
                        definition(
                            2,
                            "Icon ?",
                            "BOOL",
                            value("boolValue", KiwiValue::Bool(true)),
                        ),
                        definition(3, "Icon", "INSTANCE_SWAP", value("guidValue", guid(0, 60))),
                    ]),
                ),
            ],
        ),
    ];
    changes.extend(variant(10, "State=Default", 8));
    changes.extend(variant(20, "State=Hover", 9));
    changes.push(o(
        "NodeChange",
        vec![
            ("guid", guid(0, 50)),
            ("type", KiwiValue::Enum("INSTANCE".into())),
            ("name", KiwiValue::String("Share".to_owned())),
            ("size", vector(120.0, 40.0)),
            (
                "symbolData",
                o("SymbolData", vec![("symbolID", guid(0, 10))]),
            ),
            (
                "componentPropAssignments",
                KiwiValue::array(instance_assignments),
            ),
        ],
    ));
    doc_from(changes)
}

#[test]
fn a_component_set_keeps_its_variants_and_their_properties() {
    let (doc, report, _) = fig_to_doc(&button_set_doc(Vec::new())).unwrap();

    assert_eq!(report.component_sets, 1, "a flagged frame is the set");
    let set = doc.components.sets.values().next().unwrap();
    assert_eq!(set.name, "Button - Desktop - Darkest");
    assert_eq!(set.members.len(), 2);
    let placeholder = doc
        .components
        .defs
        .values()
        .find(|def| def.name == "Placeholder")
        .unwrap()
        .id;

    let mut ids = Vec::new();
    for member in &set.members {
        let def = doc.components.def(*member).unwrap();
        let layer = |name: &str| {
            doc.scene
                .descendants_of(def.root)
                .find(|id| doc.scene.get(*id).is_some_and(|node| node.name == name))
                .unwrap()
        };
        let found: Vec<_> = def
            .props
            .iter()
            .map(|prop| {
                let bindings: Vec<_> = prop
                    .bindings
                    .iter()
                    .map(|binding| (binding.path.to_vec(), binding.prop))
                    .collect();
                (
                    prop.name.as_str(),
                    prop.kind.clone(),
                    prop.default.clone(),
                    bindings,
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (
                    "Label",
                    ComponentPropKind::Text,
                    VarValue::String {
                        value: "Action".into()
                    },
                    vec![(vec![layer("Label")], BoundProp::TextContent)],
                ),
                (
                    "Icon ?",
                    ComponentPropKind::Bool,
                    VarValue::Boolean { value: true },
                    vec![(vec![layer("Icon")], BoundProp::Visible)],
                ),
                (
                    "Icon",
                    ComponentPropKind::InstanceSwap,
                    VarValue::String {
                        value: placeholder.to_string()
                    },
                    vec![(vec![layer("Icon")], BoundProp::Component)],
                ),
            ],
            "{}",
            def.name
        );
        ids.push(def.props.iter().map(|prop| prop.id).collect::<Vec<_>>());
    }
    assert_eq!(
        ids[0], ids[1],
        "a value survives a change of variant only if its property keeps its id"
    );
}

#[test]
fn an_imported_instance_is_driven_by_its_properties() {
    let assignment = |number: u32, field: &str, value: KiwiValue| {
        o(
            "ComponentPropAssignment",
            vec![
                ("defID", guid(8, number)),
                ("value", o("ComponentPropValue", vec![(field, value)])),
            ],
        )
    };
    let (mut doc, _, _) = fig_to_doc(&button_set_doc(vec![
        assignment(1, "textValue", text_data("Share")),
        assignment(2, "boolValue", KiwiValue::Bool(false)),
        assignment(3, "guidValue", guid(0, 61)),
    ]))
    .unwrap();
    let share = doc
        .scene
        .roots()
        .iter()
        .copied()
        .find(|id| doc.scene.get(*id).is_some_and(|node| node.name == "Share"))
        .unwrap();
    let component = |doc: &Doc, name: &str| {
        doc.components
            .defs
            .values()
            .find(|def| def.name == name)
            .unwrap()
            .id
    };
    let placed = |doc: &Doc| match &doc.scene.get(share).unwrap().data {
        NodeData::Instance(instance) => instance.clone(),
        _ => panic!("an instance"),
    };
    let shown = |doc: &Doc| {
        let expanded = expand_instance(&doc.scene, &doc.components, &placed(doc));
        let label = expanded.iter().find_map(|entry| match &entry.node.data {
            NodeData::Text(text) => Some(text.content.clone()),
            _ => None,
        });
        let icon = expanded.iter().find_map(|entry| match &entry.node.data {
            NodeData::Instance(icon) => Some((
                icon.component,
                entry.node.flags.contains(fanta_doc::NodeFlags::HIDDEN),
            )),
            _ => None,
        });
        (label.unwrap(), icon.unwrap())
    };

    assert_eq!(
        shown(&doc),
        ("Share".to_owned(), (component(&doc, "Add"), true))
    );
    assert_eq!(
        placed(&doc).overrides,
        Vec::new(),
        "an override baked beside a property would hide every later change to it"
    );

    let label = doc
        .components
        .def(placed(&doc).component)
        .unwrap()
        .props
        .iter()
        .find(|prop| prop.name == "Label")
        .unwrap()
        .id;
    if let NodeData::Instance(instance) = &mut doc.scene.get_mut(share).unwrap().data {
        instance.prop_values.insert(
            label,
            VarValue::String {
                value: "Export".into(),
            },
        );
    }
    assert_eq!(shown(&doc).0, "Export");
}
