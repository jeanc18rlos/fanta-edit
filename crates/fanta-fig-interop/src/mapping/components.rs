//! Component defs / sets / variants and instance→component wiring (pass 4).

use crate::kiwi::KiwiValue;
use crate::mapping::{
    MapReport, PendingComponent, PendingSet, PropRefKind, component_prop_value, def_local_path,
    guid_key, variant_value_truthy,
};
use fanta_doc::NodeId;
use fanta_doc::component::{
    ComponentDef, ComponentPropDef, ComponentPropKind, ComponentSet, ComponentSetMembership,
    PropBindingTarget, VariantAxis,
};
use fanta_doc::doc::Doc;
use fanta_doc::id::{ComponentId, ComponentPropId};
use fanta_doc::node::NodeData;
use fanta_doc::value::VarValue;
use std::collections::{BTreeMap, HashMap};

/// Whether a change is a *state group* — the frame that holds a variant set.
/// Current files store one as a FRAME, older ones as a SYMBOL.
pub(crate) fn is_state_group(change: &KiwiValue) -> bool {
    matches!(change.get("isStateGroup"), Some(KiwiValue::Bool(true)))
}

/// The node's `name`, or empty string if absent.
pub(crate) fn node_name(change: &KiwiValue) -> String {
    change
        .get("name")
        .and_then(KiwiValue::as_str)
        .unwrap_or("")
        .to_owned()
}

/// The side-tables [`build_components_and_sets`] hands the override pass.
pub(crate) struct ComponentMaps {
    /// `symbol guid → ComponentId` for member defs *and* sets — lets the override
    /// pass resolve an `overriddenSymbolID` swap to the swapped component.
    pub(crate) guid_to_component: HashMap<String, ComponentId>,
    /// The property each *root* prop-def guid became (see [`PropDefInfo::parent`]),
    /// so an instance's `componentPropAssignments[defID → value]` populates the
    /// right [`InstanceNode::prop_values`] entry. The variants of a set share
    /// their properties' ids, so a value survives a change of variant.
    ///
    /// [`InstanceNode::prop_values`]: fanta_doc::node::InstanceNode::prop_values
    pub(crate) prop_ids: HashMap<String, ComponentPropId>,
}

struct RegisteredComponents {
    guid_to_component: HashMap<String, ComponentId>,
    prop_ids: HashMap<String, ComponentPropId>,
    root_to_component: HashMap<NodeId, ComponentId>,
}

/// Resolve component defs, sets, and instance refs into [`Doc::components`].
///
/// Returns a [`ComponentMaps`] for the override pass.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_components_and_sets(
    doc: &mut Doc,
    report: &mut MapReport,
    pending_components: &[PendingComponent<'_>],
    pending_sets: &[PendingSet],
    pending_instances: &[(NodeId, String)],
    prop_def_infos: &HashMap<String, PropDefInfo>,
    node_prop_refs: &HashMap<String, Vec<(String, PropRefKind)>>,
    guid_to_node: &HashMap<String, Option<NodeId>>,
) -> ComponentMaps {
    let components = register_component_defs(doc, report, pending_components, prop_def_infos);
    bind_component_props(
        doc,
        &components,
        prop_def_infos,
        node_prop_refs,
        guid_to_node,
    );
    let guid_to_set = register_component_sets(doc, report, pending_sets, &components);
    wire_pending_instances(
        doc,
        pending_instances,
        &components.guid_to_component,
        &guid_to_set,
    );

    let guid_to_any = combined_component_map(guid_to_set, components.guid_to_component);
    ComponentMaps {
        guid_to_component: guid_to_any,
        prop_ids: components.prop_ids,
    }
}

fn register_component_defs(
    doc: &mut Doc,
    report: &mut MapReport,
    pending_components: &[PendingComponent<'_>],
    prop_def_infos: &HashMap<String, PropDefInfo>,
) -> RegisteredComponents {
    // An instance-swap default names a component, so every id comes first.
    let guid_to_component: HashMap<String, ComponentId> = pending_components
        .iter()
        .map(|pending| (pending.guid.clone(), ComponentId::new()))
        .collect();
    let mut prop_ids = HashMap::new();
    let mut root_to_component = HashMap::new();

    for pending in pending_components {
        let Some(&component_id) = guid_to_component.get(&pending.guid) else {
            continue;
        };
        root_to_component.insert(pending.root, component_id);

        let name = display_name(doc, pending.root, &pending.name);
        let mut definition = ComponentDef::new(component_id, pending.root, name);
        definition.props = component_prop_defs(
            pending,
            &definition.name,
            prop_def_infos,
            &guid_to_component,
            &mut prop_ids,
        );
        report.component_props += definition.props.len();

        doc.components.defs.insert(component_id, definition);
    }

    RegisteredComponents {
        guid_to_component,
        prop_ids,
        root_to_component,
    }
}

/// Tie each component property to the layers that reference it, so that setting
/// the property on an instance changes them.
fn bind_component_props(
    doc: &mut Doc,
    components: &RegisteredComponents,
    prop_def_infos: &HashMap<String, PropDefInfo>,
    node_prop_refs: &HashMap<String, Vec<(String, PropRefKind)>>,
    guid_to_node: &HashMap<String, Option<NodeId>>,
) {
    for (guid, refs) in node_prop_refs {
        let Some(layer) = guid_to_node.get(guid).copied().flatten() else {
            continue;
        };
        let Some((root, component)) = doc.scene.ancestors_of(layer).find_map(|ancestor| {
            let component = components.root_to_component.get(&ancestor.id)?;
            Some((ancestor.id, *component))
        }) else {
            continue;
        };
        let path = def_local_path(&doc.scene, root, layer);
        let Some(definition) = doc.components.defs.get_mut(&component) else {
            continue;
        };
        for (def_guid, reference) in refs {
            let Some(id) = components
                .prop_ids
                .get(prop_def_root(def_guid, prop_def_infos))
            else {
                continue;
            };
            let Some(prop) = definition.props.iter_mut().find(|prop| {
                prop.id == *id
                    && matches!(
                        (&prop.kind, reference),
                        (ComponentPropKind::Text, PropRefKind::Text)
                            | (ComponentPropKind::Bool, PropRefKind::Visible)
                            | (ComponentPropKind::InstanceSwap, PropRefKind::InstanceSwap)
                    )
            }) else {
                continue;
            };
            // The import writes a text's case into its characters, so a default
            // that differs only in case would undo that on every instance.
            if let VarValue::String { value } = &mut prop.default
                && let Some(NodeData::Text(text)) = doc.scene.get(layer).map(|node| &node.data)
                && value.to_lowercase() == text.content.to_lowercase()
            {
                value.clone_from(&text.content);
            }
            prop.bindings.push(PropBindingTarget {
                path: path.clone(),
                prop: reference.target(),
            });
        }
    }
}

fn register_component_sets(
    doc: &mut Doc,
    report: &mut MapReport,
    pending_sets: &[PendingSet],
    components: &RegisteredComponents,
) -> HashMap<String, ComponentId> {
    let mut guid_to_set = HashMap::new();

    for pending in pending_sets {
        let set_id = ComponentId::new();
        guid_to_set.insert(pending.guid.clone(), set_id);

        let members = collect_set_members(doc, pending.root, set_id, components);
        let default_variant = members.ids.first().copied().unwrap_or(set_id);
        let set = ComponentSet {
            root: Some(pending.root),
            id: set_id,
            name: display_name(doc, pending.root, &pending.name),
            axes: variant_axes_from_map(members.axes),
            members: members.ids,
            default_variant,
        };

        doc.components.sets.insert(set_id, set);
        report.component_sets += 1;
    }

    guid_to_set
}

struct SetMembers {
    ids: Vec<ComponentId>,
    axes: BTreeMap<String, Vec<String>>,
}

fn collect_set_members(
    doc: &mut Doc,
    set_root: NodeId,
    set_id: ComponentId,
    components: &RegisteredComponents,
) -> SetMembers {
    let mut ids = Vec::new();
    let mut axes = BTreeMap::new();

    let child_ids: Vec<NodeId> = doc.scene.descendants_of(set_root).collect();
    for child in child_ids {
        if child == set_root {
            continue;
        }
        if let Some(&component_id) = components.root_to_component.get(&child) {
            ids.push(component_id);
            assign_variant_membership(doc, component_id, set_id, &mut axes);
        }
    }

    SetMembers { ids, axes }
}

fn assign_variant_membership(
    doc: &mut Doc,
    component_id: ComponentId,
    set_id: ComponentId,
    axes: &mut BTreeMap<String, Vec<String>>,
) {
    let Some(definition) = doc.components.defs.get_mut(&component_id) else {
        return;
    };

    let axis_values = parse_variant_axes(&definition.name).unwrap_or_default();
    for (axis, value) in &axis_values {
        let values = axes.entry(axis.clone()).or_default();
        if !values.contains(value) {
            values.push(value.clone());
        }
    }
    definition.variant_of = Some(ComponentSetMembership {
        set: set_id,
        axis_values,
    });
}

fn variant_axes_from_map(axes: BTreeMap<String, Vec<String>>) -> Vec<VariantAxis> {
    axes.into_iter()
        .map(|(name, values)| VariantAxis { name, values })
        .collect()
}

fn display_name(doc: &Doc, root: NodeId, explicit_name: &str) -> String {
    if !explicit_name.is_empty() {
        return explicit_name.to_owned();
    }

    doc.scene
        .get(root)
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

fn wire_pending_instances(
    doc: &mut Doc,
    pending_instances: &[(NodeId, String)],
    guid_to_component: &HashMap<String, ComponentId>,
    guid_to_set: &HashMap<String, ComponentId>,
) {
    for (instance_id, symbol_guid) in pending_instances {
        let Some(node) = doc.scene.get_mut(*instance_id) else {
            continue;
        };
        let NodeData::Instance(instance) = &mut node.data else {
            continue;
        };

        if let Some(&component_id) = guid_to_component.get(symbol_guid) {
            instance.component = component_id;
        } else if let Some(&set_id) = guid_to_set.get(symbol_guid) {
            instance.component = set_id;
        }
    }
}

fn combined_component_map(
    guid_to_set: HashMap<String, ComponentId>,
    guid_to_component: HashMap<String, ComponentId>,
) -> HashMap<String, ComponentId> {
    let mut guid_to_any = guid_to_set;
    guid_to_any.extend(guid_to_component);
    guid_to_any
}

/// Borrow a component master's raw `componentPropDefs` array (a
/// `ComponentPropDef[]`) for later parsing. Empty when the master exposes no
/// instance-settable properties. The legacy field name `componentPropertyDefinitions`
/// is also honored for forward/back-compat with other `.fig` exporters.
pub(crate) fn read_prop_defs_raw(change: &KiwiValue) -> &[KiwiValue] {
    change
        .get("componentPropDefs")
        .or_else(|| change.get("componentPropertyDefinitions"))
        .and_then(KiwiValue::as_array)
        .unwrap_or(&[])
}

/// One raw `componentPropDef`. A variant member's own def carries only `id` +
/// `parentPropDefId`; the name, type and default live on the parent, the def of
/// the set's frame. Every read therefore walks the parent chain.
#[derive(Debug, Clone)]
pub(crate) struct PropDefInfo {
    pub(crate) name: Option<String>,
    pub(crate) parent: Option<String>,
    /// `ComponentPropType`: TEXT / BOOL / INSTANCE_SWAP / VARIANT.
    pub(crate) ty: Option<String>,
    /// An instance swap's default is the raw guid of the default symbol.
    pub(crate) default: Option<VarValue>,
}

/// Collect every `componentPropDef`'s [`PropDefInfo`] across ALL nodes, keyed by
/// prop-def guid. Honors both the current `componentPropDefs` and the legacy
/// `componentPropertyDefinitions` field name. A later occurrence of the same
/// guid overwrites an earlier one (they describe the same prop).
pub(crate) fn collect_prop_def_infos(change: &KiwiValue, out: &mut HashMap<String, PropDefInfo>) {
    for def in read_prop_defs_raw(change) {
        let Some(id) = def.get("id").and_then(guid_key) else {
            continue;
        };
        let text = |field| {
            def.get(field)
                .and_then(KiwiValue::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        out.insert(
            id,
            PropDefInfo {
                name: text("name"),
                parent: def.get("parentPropDefId").and_then(guid_key),
                ty: text("type"),
                default: component_prop_value(def.get("initialValue"), def.get("varValue")),
            },
        );
    }
}

/// A prop-def guid and its ancestors, nearest first. Bounded to avoid a
/// pathological cycle.
fn prop_def_chain<'a>(
    start: &'a str,
    infos: &'a HashMap<String, PropDefInfo>,
) -> impl Iterator<Item = (&'a str, &'a PropDefInfo)> {
    let find = |guid: &'a str| infos.get(guid).map(|info| (guid, info));
    std::iter::successors(find(start), move |(_, info)| find(info.parent.as_deref()?)).take(8)
}

/// The prop-def a guid ultimately stands for: the set's, for a variant's.
pub(crate) fn prop_def_root<'a>(
    start: &'a str,
    infos: &'a HashMap<String, PropDefInfo>,
) -> &'a str {
    prop_def_chain(start, infos)
        .last()
        .map_or(start, |(guid, _)| guid)
}

/// Resolve a prop-def guid to its display NAME.
pub(crate) fn resolve_prop_def_name(
    start: &str,
    infos: &HashMap<String, PropDefInfo>,
) -> Option<String> {
    prop_def_chain(start, infos).find_map(|(_, info)| info.name.clone())
}

/// Resolve a prop-def guid to its type.
pub(crate) fn resolve_prop_def_type<'a>(
    start: &'a str,
    infos: &'a HashMap<String, PropDefInfo>,
) -> Option<&'a str> {
    prop_def_chain(start, infos).find_map(|(_, info)| info.ty.as_deref())
}

/// Resolve a prop-def guid to a BOOL default.
pub(crate) fn resolve_prop_def_default_bool(
    start: &str,
    infos: &HashMap<String, PropDefInfo>,
) -> Option<bool> {
    prop_def_chain(start, infos).find_map(|(_, info)| match info.default {
        Some(VarValue::Boolean { value }) => Some(value),
        _ => None,
    })
}

/// The component a raw symbol guid names, as an instance-swap property holds it.
pub(crate) fn swap_value(
    guid: &VarValue,
    guid_to_component: &HashMap<String, ComponentId>,
) -> Option<VarValue> {
    let VarValue::String { value } = guid else {
        return None;
    };
    guid_to_component
        .get(value)
        .map(|component| VarValue::String {
            value: component.to_string(),
        })
}

/// The typed [`ComponentPropDef`]s of a master, minting one [`ComponentPropId`]
/// per *root* prop-def. `name` is the master's, whose `Axis=Value` pairs give
/// the value of a property that is an axis of its set.
///
/// A prop with no parseable id or an unrecognized type is skipped (tolerated).
fn component_prop_defs(
    pending: &PendingComponent<'_>,
    name: &str,
    infos: &HashMap<String, PropDefInfo>,
    guid_to_component: &HashMap<String, ComponentId>,
    prop_ids: &mut HashMap<String, ComponentPropId>,
) -> Vec<ComponentPropDef> {
    let axes = parse_variant_axes(name).unwrap_or_default();
    let mut out: Vec<ComponentPropDef> = Vec::new();
    for def in pending.prop_defs {
        if matches!(def.get("isDeleted"), Some(KiwiValue::Bool(true))) {
            continue;
        }
        let Some(guid) = def.get("id").and_then(guid_key) else {
            continue;
        };
        let prop_name = resolve_prop_def_name(&guid, infos).unwrap_or_default();
        let kind = match resolve_prop_def_type(&guid, infos) {
            Some("TEXT") => ComponentPropKind::Text,
            Some("BOOL") => ComponentPropKind::Bool,
            Some("INSTANCE_SWAP") => ComponentPropKind::InstanceSwap,
            // A VARIANT prop selects along the axis named by the prop's `name`.
            Some("VARIANT") => ComponentPropKind::Variant {
                axis: prop_name.clone(),
            },
            _ => continue,
        };
        let stated = prop_def_chain(&guid, infos).find_map(|(_, info)| info.default.clone());
        let default = match (&kind, axes.get(&prop_name)) {
            (ComponentPropKind::Bool, Some(value)) => Some(VarValue::Boolean {
                value: variant_value_truthy(value),
            }),
            (ComponentPropKind::Variant { .. }, Some(value)) => Some(VarValue::String {
                value: value.clone(),
            }),
            (ComponentPropKind::InstanceSwap, _) => stated
                .as_ref()
                .and_then(|guid| swap_value(guid, guid_to_component)),
            _ => stated,
        }
        .unwrap_or_else(|| kind.default_value());
        let id = *prop_ids
            .entry(prop_def_root(&guid, infos).to_owned())
            .or_insert_with(ComponentPropId::new);
        out.push(ComponentPropDef {
            id,
            name: prop_name,
            kind,
            formatter: Default::default(),
            default,
            bindings: Vec::new(),
        });
    }
    out
}

/// Parse a Figma variant name like `"State=Hover, Size=Large"` into an
/// axis-name → value map. Returns `None` when the name carries no `=` pair (a
/// plain component, not a variant).
pub(crate) fn parse_variant_axes(name: &str) -> Option<std::collections::BTreeMap<String, String>> {
    if !name.contains('=') {
        return None;
    }
    let mut map = BTreeMap::new();
    for part in name.split(',') {
        let part = part.trim();
        if let Some((axis, value)) = part.split_once('=') {
            let axis = axis.trim();
            let value = value.trim();
            if !axis.is_empty() {
                map.insert(axis.to_owned(), value.to_owned());
            }
        }
    }
    if map.is_empty() { None } else { Some(map) }
}
