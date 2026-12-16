//! Typed instance `prop_values` and the componentProp assignment/ref readers
//! (`prop_assignment_*`, `PropRefKind`, `read_component_prop_refs`).

use crate::kiwi::KiwiValue;
use crate::mapping::{
    ComponentMaps, MapReport, PendingInstanceOverrides, PropDefInfo, guid_key, prop_def_root,
    read_var_value, resolve_prop_def_type, swap_value,
};
use fanta_doc::binding::BoundProp;
use fanta_doc::component::ComponentPropKind;
use fanta_doc::doc::Doc;
use fanta_doc::id::ComponentPropId;
use fanta_doc::node::NodeData;
use fanta_doc::value::VarValue;
use std::collections::{BTreeMap, HashMap};

/// Populate each instance's typed [`InstanceNode::prop_values`] from its
/// `componentPropAssignments`, keyed by the component prop schema.
///
/// [`fanta_doc::resolve::expand_instance`] writes these into the layers the
/// properties are bound to and picks a set's member by its `Variant { axis }`
/// props, and the editor and the agent tools change them. An assignment whose
/// `defID` doesn't resolve to a prop (cross-file ref, stale) is skipped, and so
/// is a swap to a component the file doesn't hold.
pub(crate) fn populate_instance_prop_values(
    doc: &mut Doc,
    report: &mut MapReport,
    pending: &[PendingInstanceOverrides<'_>],
    maps: &ComponentMaps,
    prop_def_infos: &HashMap<String, PropDefInfo>,
) {
    for po in pending {
        let mut values: BTreeMap<ComponentPropId, VarValue> = BTreeMap::new();
        for cpa in po.prop_assignments {
            let Some(def_guid) = cpa.get("defID").and_then(guid_key) else {
                continue;
            };
            let Some(pid) = maps.prop_ids.get(prop_def_root(&def_guid, prop_def_infos)) else {
                continue;
            };
            let mut value = component_prop_value(cpa.get("value"), cpa.get("varValue"));
            if resolve_prop_def_type(&def_guid, prop_def_infos) == Some("INSTANCE_SWAP") {
                value = value.and_then(|guid| swap_value(&guid, &maps.guid_to_component));
            }
            if let Some(value) = value {
                values.insert(*pid, value);
            }
        }
        if values.is_empty() {
            continue;
        }
        // Does this instance belong to a component SET and carry a variant axis
        // selection? (Counted for the report so variant selection is observable
        // even when — as in the Spectrum file — instances point at member defs
        // directly and no instance-of-a-set exists.)
        let is_variant_set_instance = match doc.scene.get(po.instance).map(|n| &n.data) {
            Some(NodeData::Instance(i)) => doc
                .components
                .sets
                .get(&i.component)
                .map(|set| {
                    set.members.iter().any(|&m| {
                        doc.components.def(m).is_some_and(|d| {
                            d.props.iter().any(|p| {
                                matches!(p.kind, ComponentPropKind::Variant { .. })
                                    && values.contains_key(&p.id)
                            })
                        })
                    })
                })
                .unwrap_or(false),
            _ => false,
        };
        if let Some(NodeData::Instance(inst)) = doc.scene.get_mut(po.instance).map(|n| &mut n.data)
        {
            inst.prop_values = values;
            report.instances_with_prop_values += 1;
        }
        if is_variant_set_instance {
            report.variant_selections += 1;
        }
    }
}

/// Read a component property's value — a def's default (`initialValue`) or an
/// assignment's choice (`value`) — into a [`VarValue`], trying the typed
/// channels in order: TEXT, BOOL, the guid of a swap's symbol, then the generic
/// `varValue` (a `VariableData`, covering VARIANT string selections).
pub(crate) fn component_prop_value(
    value: Option<&KiwiValue>,
    var_value: Option<&KiwiValue>,
) -> Option<VarValue> {
    if let Some(text) = component_prop_text(value, var_value) {
        return Some(VarValue::String { value: text });
    }
    if let Some(KiwiValue::Bool(b)) = value.and_then(|v| v.get("boolValue")) {
        return Some(VarValue::Boolean { value: *b });
    }
    if let Some(g) = value.and_then(|v| v.get("guidValue")).and_then(guid_key) {
        return Some(VarValue::String { value: g });
    }
    var_value.and_then(read_var_value)
}

/// The text of a component property's value, reading `textValue.characters`
/// first and falling back to `varValue.value.textDataValue.characters` (both seen
/// in the real file; the former is the canonical authored value).
pub(crate) fn component_prop_text(
    value: Option<&KiwiValue>,
    var_value: Option<&KiwiValue>,
) -> Option<String> {
    value
        .and_then(|v| v.get("textValue"))
        .and_then(|t| t.get("characters"))
        .and_then(KiwiValue::as_str)
        .or_else(|| {
            var_value
                .and_then(|v| v.get("value"))
                .and_then(|v| v.get("textDataValue"))
                .and_then(|t| t.get("characters"))
                .and_then(KiwiValue::as_str)
        })
        .map(str::to_owned)
}

/// What a master descendant's `componentPropRefs` entry binds to a component
/// prop-def. A descendant declares "my X is driven by prop-def G"; the outer
/// instance's `componentPropAssignments[G → value]` then sets it. We model the
/// three node-fields that change rendered output:
///
/// - [`Text`](PropRefKind::Text): the node's text content (`TEXT_DATA`) — the
///   button label (e.g. "Skip Tour"/"Next").
/// - [`Visible`](PropRefKind::Visible): the node's visibility (`VISIBLE`) — a
///   bool prop that shows/hides a descendant (e.g. a button's "Hold Icon"
///   placeholder vector — the spurious ▪ when left visible).
/// - [`InstanceSwap`](PropRefKind::InstanceSwap): the node (a nested instance)
///   is icon-swapped via the prop's chosen component (`OVERRIDDEN_SYMBOL_ID`) —
///   the Edit/Copy/Delete icon distinction on a shared Button master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PropRefKind {
    Text,
    Visible,
    InstanceSwap,
}

impl PropRefKind {
    /// The layer field a component property bound this way writes.
    pub(crate) fn target(self) -> BoundProp {
        match self {
            Self::Text => BoundProp::TextContent,
            Self::Visible => BoundProp::Visible,
            Self::InstanceSwap => BoundProp::Component,
        }
    }
}

/// Read a node's `componentPropRefs` into `(prop-def guid, PropRefKind)` pairs.
/// We keep the refs whose effect we can apply: `TEXT_DATA` (text content),
/// `VISIBLE` (show/hide), and `OVERRIDDEN_SYMBOL_ID` (nested-instance icon swap).
/// Returns `None` when the node has no usable prop refs.
pub(crate) fn read_component_prop_refs(change: &KiwiValue) -> Option<Vec<(String, PropRefKind)>> {
    let refs = change
        .get("componentPropRefs")
        .and_then(KiwiValue::as_array)?;
    let mut out = Vec::new();
    for r in refs {
        if matches!(r.get("isDeleted"), Some(KiwiValue::Bool(true))) {
            continue;
        }
        let Some(def_guid) = r.get("defID").and_then(guid_key) else {
            continue;
        };
        // The bound field is named either `componentPropNodeField` (current) or
        // `nodeField` (legacy).
        let field = r
            .get("componentPropNodeField")
            .and_then(KiwiValue::as_str)
            .or_else(|| r.get("nodeField").and_then(KiwiValue::as_str));
        let kind = match field {
            Some("TEXT_DATA") => PropRefKind::Text,
            Some("VISIBLE") => PropRefKind::Visible,
            Some("OVERRIDDEN_SYMBOL_ID") => PropRefKind::InstanceSwap,
            _ => continue,
        };
        out.push((def_guid, kind));
    }
    if out.is_empty() { None } else { Some(out) }
}
