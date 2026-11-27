//! [`Doc`] — the top-level Fanta document.
//!
//! Owns [`Scene`], [`Selection`], [`History`], a [`Viewport`], and [`DocMetadata`].
//! Serializes to the canonical `.fant.json` projection that AI agents read and
//! write directly (see ARCHITECTURE.md §6 and §8).

use crate::component::ComponentLibrary;
use crate::history::{History, Transaction};
use crate::id::{AssetId, DocId, ModeId, NodeId, VariableCollectionId, VariableId};
use crate::motion::MotionLibrary;
use crate::node::{Action, NodeData};
use crate::op::{ModeScope, OpCtx, Operation};
use crate::scene::{Scene, SceneError};
use crate::selection::Selection;
use crate::value::{VarValue, VariableType};
use crate::variables::{Mode, VariableRegistry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Current canonical JSON schema version. Bump when the on-disk shape changes;
/// `fanta-format` owns the migration table.
///
/// v2 made `PathData` an object `{ segments, fill_rule? }` (was a
/// bare array) and added components/variables/prototyping — all of which are
/// `#[serde(default)]`, so the only non-defaultable change driving the bump is
/// the `PathData` shape. v3 adds the first-class `text_path` node tag. Existing
/// v2 documents need no structural rewrite, but the bump lets older readers
/// reject documents containing the new enum variant cleanly.
pub const SCHEMA_VERSION: u32 = 4;

/// One Fantaisa document — the root of everything.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    /// Globally unique document identity. Stable for the document's lifetime.
    pub id: DocId,

    /// `.fant.json` schema version. Loaders use this to drive migrations.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,

    #[serde(default)]
    pub metadata: DocMetadata,

    /// Display names for project assets. Binary bytes live in the asset store;
    /// keeping names here lets unplaced media remain browsable after reopening.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_library: BTreeMap<AssetId, ProjectAsset>,

    pub scene: Scene,

    /// FNX nodes whose omitted geometry needs layout after source adoption.
    /// Runtime-only so reopening complete saved geometry cannot reschedule it.
    #[serde(skip)]
    pub pending_layout: BTreeSet<NodeId>,

    #[serde(default)]
    pub selection: Selection,

    /// The undo/redo stack. Persisted so a re-opened doc resumes its history
    /// (truncated to `History::max_depth` on save).
    #[serde(default)]
    pub history: History,

    /// Last-saved viewport state — saving this means "open the doc where the
    /// user left off" without an extra UI-state file.
    #[serde(default)]
    pub viewport: Viewport,

    /// Page roots, in document order. Each entry is a root-level container node
    /// id; a Figma `CANVAS` imports to one. Pages let a single document hold
    /// several independent canvases (Figma's page tabs) that share one undo
    /// history and asset pool but occupy separate coordinate spaces.
    ///
    /// Empty means "no explicit pages" — a hand-authored doc, or one saved
    /// before pages existed. Callers treat that as a single implicit page and
    /// render every root, so this is fully backward compatible (`#[serde(default)]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<NodeId>,

    /// Which page is currently shown in the editor, or `None` to show all roots
    /// (the implicit-single-page / legacy case). Persisted so a re-open restores
    /// the active page. Always either `None` or a member of [`Self::pages`];
    /// [`Self::set_active_page`] enforces that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_page: Option<NodeId>,

    /// Component & variant library: master definitions and component sets. The
    /// master *subtrees* live in [`Self::scene`] (under a hidden Components page);
    /// this registry holds only the metadata a plain subtree can't carry (prop
    /// schema, variant membership, revision). Empty in docs without components,
    /// so old files round-trip byte-identical.
    #[serde(default, skip_serializing_if = "ComponentLibrary::is_empty")]
    pub components: ComponentLibrary,

    /// Design-system variables (tokens): collections, modes, and per-mode values.
    #[serde(default, skip_serializing_if = "VariableRegistry::is_empty")]
    pub variables: VariableRegistry,

    #[serde(
        default,
        skip_serializing_if = "crate::stylesheet::StyleRegistry::is_empty"
    )]
    pub styles: crate::stylesheet::StyleRegistry,

    /// The active mode per variable collection, document-wide. A frame can pin a
    /// different mode via `GroupNode.explicit_modes`; this is the doc-level
    /// fallback. Persisted alongside `viewport` so a theme choice survives a
    /// re-open.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub active_modes: BTreeMap<VariableCollectionId, ModeId>,

    /// Authored animation clips. Playback samples this library into transient
    /// overrides; the committed scene is never mutated by moving a playhead.
    #[serde(default, skip_serializing_if = "MotionLibrary::is_empty")]
    pub motion: MotionLibrary,

    /// The prototype flow's starting frame, if one is set. Present mode opens
    /// here; `None` falls back to the active page. When [`flows`](Self::flows)
    /// is non-empty this mirrors the first flow's start (kept as its own field
    /// for compatibility with pre-flows docs and ops).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_start: Option<NodeId>,

    /// Named prototype flows (Figma `flowStartingPoints`): each is an entry
    /// point a presenter can offer in a flow picker. Import fills one entry
    /// per starting point; a single-flow doc may leave this empty and use only
    /// [`flow_start`](Self::flow_start). Additive — absent on old docs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flows: Vec<Flow>,

    /// Presentation device configuration (Figma `prototypeDevice`): the device
    /// box the prototype was designed for plus its surround color. Hosts and
    /// the present runtime letterbox frames into this. Additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<PresentationConfig>,
}

/// One named prototype entry point (Figma flow starting point).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    /// Author-facing flow name ("Onboarding", "Checkout").
    pub name: String,
    /// The frame the flow opens on.
    pub start: NodeId,
}

/// Device/presentation settings a prototype was authored against (Figma
/// `prototypeDevice`). All fields optional — files without a device carry
/// `None` for the whole struct.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PresentationConfig {
    /// Logical device size `[w, h]` the frames target; presenters letterbox
    /// frames into this box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_size: Option<[f64; 2]>,
    /// Figma device preset identifier (e.g. "IPHONE_16_PRO"), verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Device rotation: `true` when presented landscape.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_false")]
    pub landscape: bool,
    /// Surround/chrome color painted around the letterboxed frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_color: Option<crate::color::Color>,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Doc {
    /// Empty document with default metadata, identity viewport, no nodes.
    pub fn new() -> Self {
        let now = unix_seconds_now();
        Self {
            id: DocId::new(),
            schema_version: SCHEMA_VERSION,
            metadata: DocMetadata {
                title: "Untitled".into(),
                created_at: now,
                modified_at: now,
                author: None,
            },
            asset_library: BTreeMap::new(),
            scene: Scene::new(),
            pending_layout: BTreeSet::new(),
            selection: Selection::new(),
            history: History::new(),
            viewport: Viewport::default(),
            pages: Vec::new(),
            active_page: None,
            components: ComponentLibrary::new(),
            variables: VariableRegistry::new(),
            styles: crate::stylesheet::StyleRegistry::default(),
            active_modes: BTreeMap::new(),
            motion: MotionLibrary::new(),
            flow_start: None,
            flows: Vec::new(),
            presentation: None,
        }
    }

    // ---- pages ---------------------------------------------------------------

    /// The document's page roots, in order. Empty for single-implicit-page docs.
    pub fn pages(&self) -> &[NodeId] {
        &self.pages
    }

    /// The active page root, or `None` when the document renders all roots
    /// (no explicit pages, or none selected yet).
    pub fn active_page(&self) -> Option<NodeId> {
        self.active_page
    }

    /// Register `root` as a page. Appends to [`Self::pages`] (ignoring a
    /// duplicate) and, if no page was active yet, makes this the active one — so
    /// the first page an importer adds becomes the initially-shown canvas.
    /// `root` is expected to be a root-level node id; ordering is insertion
    /// order, matching the source file's page order.
    pub fn add_page(&mut self, root: NodeId) {
        if !self.pages.contains(&root) {
            self.pages.push(root);
        }
        if self.active_page.is_none() {
            self.active_page = Some(root);
        }
    }

    /// Set the active page. `Some(id)` is honored only if `id` is a known page
    /// or a component master's root — a master root scopes the canvas to that
    /// component alone (component editing), and every subsystem keyed to the
    /// active page (render root, hit-testing, tool parenting) follows it for
    /// free. Any other id is a no-op, so a stale id can't blank the canvas;
    /// `None` resets to "render all roots". Returns whether the active page
    /// changed.
    pub fn set_active_page(&mut self, page: Option<NodeId>) -> bool {
        let next = match page {
            Some(id) if self.pages.contains(&id) || self.is_component_root(id) => Some(id),
            Some(_) => return false, // unknown page id — ignore
            None => None,
        };
        let changed = self.active_page != next;
        self.active_page = next;
        changed
    }

    /// Whether `id` is the root node of a registered component master.
    pub fn is_component_root(&self, id: NodeId) -> bool {
        self.components.defs.values().any(|def| def.root == id)
    }

    /// Remove `page` from the page registry, returning its position in
    /// [`Self::pages`] if it was present (so a caller can re-insert it there to
    /// undo). A no-op for an unknown id. Touches only the registry — the page's
    /// scene subtree is removed separately (e.g. via an undoable
    /// [`Operation::DeleteSubtree`]); this just stops listing it in the switcher.
    ///
    /// When the removed page was the active one, the active page falls back to
    /// the page now at its old slot (the next page, or the previous when it was
    /// last), or `None` when the registry is left empty — so the canvas never
    /// keeps pointing at a page that's gone.
    pub fn remove_page(&mut self, page: NodeId) -> Option<usize> {
        let idx = self.pages.iter().position(|&p| p == page)?;
        self.pages.remove(idx);
        if self.active_page == Some(page) {
            // Prefer the page that slid into this slot, else the new last page.
            self.active_page = self.pages.get(idx).or_else(|| self.pages.last()).copied();
        }
        Some(idx)
    }

    /// Insert `page` into the registry at `index` (clamped to the current
    /// length), the inverse of [`Self::remove_page`] for undo. Ignores a
    /// duplicate. Does not change the active page — the caller restores that.
    pub fn insert_page_at(&mut self, index: usize, page: NodeId) {
        if self.pages.contains(&page) {
            return;
        }
        let at = index.min(self.pages.len());
        self.pages.insert(at, page);
    }

    /// Display name of a page (its root node's `name`), for a page switcher.
    /// `None` if the id isn't in the scene.
    pub fn page_name(&self, page: NodeId) -> Option<&str> {
        self.scene.get(page).map(|n| n.name.as_str())
    }

    /// The prototype flow's start frame, if one is set. Present mode opens here.
    pub fn flow_start(&self) -> Option<NodeId> {
        self.flow_start
    }

    /// Apply an op via the history. Updates `metadata.modified_at`. This is
    /// the recommended chokepoint for all programmatic mutations — tools, AI,
    /// scripts. Direct `scene` access bypasses undo and is reserved for
    /// migrations and load paths.
    ///
    /// The op runs through an [`OpCtx`] borrowing the doc's scene + component
    /// library + variable registry + mode map + motion library + flow start —
    /// built here by disjoint field borrows so it doesn't conflict with the
    /// `&mut history`.
    pub fn apply(&mut self, op: Operation) -> Result<(), SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        self.history.apply(op, &mut ctx)?;
        self.metadata.modified_at = unix_seconds_now();
        Ok(())
    }

    /// Apply a whole pre-built [`Transaction`] as one undo step. The replay
    /// engine uses this so a recorded multi-op transaction re-collapses to a
    /// single history entry (matching the original recording) rather than one
    /// entry per op. Threads the same [`OpCtx`] as [`Self::apply`].
    ///
    /// [`Transaction`]: crate::history::Transaction
    pub fn apply_transaction(&mut self, tx: crate::history::Transaction) -> Result<(), SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        self.history.apply_transaction(tx, &mut ctx)?;
        self.metadata.modified_at = unix_seconds_now();
        Ok(())
    }

    pub fn apply_derived_operations(
        &mut self,
        operations: Vec<Operation>,
        expected_generation: u64,
    ) -> Result<(), SceneError> {
        let mut context = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        self.history
            .apply_derived_operations(operations, expected_generation, &mut context)
    }

    /// Add a mode with usable values for every existing variable in its
    /// collection. Each value is captured separately for exact undo.
    pub fn add_mode_transaction(
        &self,
        collection_id: VariableCollectionId,
        mode: Mode,
    ) -> Result<Transaction, SceneError> {
        let collection = self
            .variables
            .collections
            .get(&collection_id)
            .ok_or_else(|| SceneError::InvariantViolated("collection is missing".into()))?;
        if collection.has_mode(mode.id) {
            return Err(SceneError::InvariantViolated("mode already exists".into()));
        }
        let mut transaction = Transaction::new("Add Mode");
        if collection.modes.is_empty() && collection.default_mode != ModeId::from_u128(0) {
            transaction.push(Operation::SetCollectionDefaultMode {
                collection: collection_id,
                old: collection.default_mode,
                new: ModeId::from_u128(0),
            });
        }
        transaction.push(Operation::AddMode {
            collection: collection_id,
            mode: mode.clone(),
        });
        for variable in self
            .variables
            .variables
            .values()
            .filter(|variable| variable.collection == collection_id)
        {
            let old = variable.values_by_mode.get(&mode.id).cloned();
            let new = variable
                .values_by_mode
                .get(&collection.default_mode)
                .cloned()
                .unwrap_or_else(|| default_variable_value(variable.ty));
            transaction.push(Operation::SetVariableValue {
                variable: variable.id,
                mode: mode.id,
                old,
                new: Some(new),
            });
        }
        Ok(transaction)
    }

    /// Build one undoable edit that removes a variable, its direct bindings,
    /// aliases, and prototype actions. Bound properties keep their currently
    /// resolved literal value.
    pub fn delete_variable_transaction(&self, id: VariableId) -> Result<Transaction, SceneError> {
        let variable = self
            .variables
            .variables
            .get(&id)
            .ok_or_else(|| SceneError::InvariantViolated("variable is missing".into()))?;
        let order_index = self
            .variables
            .collections
            .get(&variable.collection)
            .and_then(|collection| {
                collection
                    .variable_order
                    .iter()
                    .position(|entry| *entry == id)
            });
        let mut transaction = Transaction::new("Delete Variable");

        for source in self
            .variables
            .variables
            .values()
            .filter(|source| source.id != id)
        {
            for (mode, value) in &source.values_by_mode {
                if !matches!(value, VarValue::Alias { variable } if *variable == id) {
                    continue;
                }
                let mut active_modes = self.active_modes.clone();
                active_modes.insert(source.collection, *mode);
                let literal = crate::resolve::resolve_bound_value(
                    &self.variables,
                    &self.scene,
                    NodeId::from_u128(0),
                    &active_modes,
                    source.id,
                )
                .map(|resolved| resolved.to_var_value());
                transaction.push(Operation::SetVariableValue {
                    variable: source.id,
                    mode: *mode,
                    old: Some(value.clone()),
                    new: literal,
                });
            }
        }

        for root in self.scene.roots() {
            for node_id in self.scene.descendants_of(*root) {
                let Some(node) = self.scene.get(node_id) else {
                    continue;
                };
                let mut baked = node.clone();
                for (prop, bound) in &node.bindings {
                    if *bound != id {
                        continue;
                    }
                    let old_data = Box::new(baked.data.clone());
                    let old_opacity = baked.opacity;
                    let old_flags = baked.flags;
                    if let Some(value) = crate::resolve::resolve_bound_value(
                        &self.variables,
                        &self.scene,
                        node_id,
                        &self.active_modes,
                        id,
                    ) {
                        prop.apply_resolved(&mut baked, value);
                    }
                    baked.bindings.remove(prop);
                    transaction.push(Operation::UnbindProperty {
                        node: node_id,
                        prop: *prop,
                        variable: id,
                        old_data,
                        new_data: Box::new(baked.data.clone()),
                        old_opacity,
                        new_opacity: baked.opacity,
                        old_flags,
                        new_flags: baked.flags,
                    });
                }
                for (index, reaction) in node.reactions.iter().enumerate().rev() {
                    let mut remaining: Vec<Action> = reaction
                        .actions()
                        .filter(|action| !action.references_variable(id))
                        .cloned()
                        .collect();
                    if remaining.len() == reaction.extra_actions.len() + 1 {
                        continue;
                    }
                    if remaining.is_empty() {
                        transaction.push(Operation::RemoveReaction {
                            node: node_id,
                            index,
                            reaction: reaction.clone(),
                        });
                    } else {
                        let mut replacement = reaction.clone();
                        replacement.action = remaining.remove(0);
                        replacement.extra_actions = remaining;
                        transaction.push(Operation::SetReaction {
                            node: node_id,
                            index,
                            old: reaction.clone(),
                            new: replacement,
                        });
                    }
                }
            }
        }

        transaction.push(Operation::DeleteVariable {
            id,
            variable: Box::new(variable.clone()),
            order_index,
        });
        Ok(transaction)
    }

    /// Build one undoable edit that removes a mode, its values, and explicit
    /// document or frame selections. An empty collection has a zero default id
    /// until its next `AddMode` operation.
    pub fn remove_mode_transaction(
        &self,
        collection_id: VariableCollectionId,
        mode_id: ModeId,
    ) -> Result<Transaction, SceneError> {
        let collection = self
            .variables
            .collections
            .get(&collection_id)
            .ok_or_else(|| SceneError::InvariantViolated("collection is missing".into()))?;
        let (index, mode) = collection
            .modes
            .iter()
            .enumerate()
            .find(|(_, mode)| mode.id == mode_id)
            .ok_or_else(|| SceneError::InvariantViolated("mode is missing".into()))?;
        let mut transaction = Transaction::new("Delete Mode");
        for variable in self
            .variables
            .variables
            .values()
            .filter(|variable| variable.collection == collection_id)
        {
            if let Some(value) = variable.values_by_mode.get(&mode_id) {
                transaction.push(Operation::SetVariableValue {
                    variable: variable.id,
                    mode: mode_id,
                    old: Some(value.clone()),
                    new: None,
                });
            }
        }
        if self.active_modes.get(&collection_id) == Some(&mode_id) {
            transaction.push(Operation::SetActiveMode {
                scope: ModeScope::Doc,
                collection: collection_id,
                old: Some(mode_id),
                new: None,
            });
        }
        for root in self.scene.roots() {
            for node_id in self.scene.descendants_of(*root) {
                if let Some(node) = self.scene.get(node_id)
                    && let NodeData::Group(group) = &node.data
                    && group.explicit_modes.get(&collection_id) == Some(&mode_id)
                {
                    transaction.push(Operation::SetActiveMode {
                        scope: ModeScope::Frame { node: node_id },
                        collection: collection_id,
                        old: Some(mode_id),
                        new: None,
                    });
                }
            }
        }
        if collection.default_mode == mode_id {
            let new_default = collection
                .modes
                .iter()
                .find(|candidate| candidate.id != mode_id)
                .map(|candidate| candidate.id)
                .unwrap_or(ModeId::from_u128(0));
            transaction.push(Operation::SetCollectionDefaultMode {
                collection: collection_id,
                old: mode_id,
                new: new_default,
            });
        }
        transaction.push(Operation::RemoveMode {
            collection: collection_id,
            index,
            mode: mode.clone(),
        });
        Ok(transaction)
    }

    /// Discard the open transaction, reverting the ops it has applied so far
    /// against the whole document — the same [`OpCtx`] as [`Self::apply`], so
    /// a `DefineComponent` or motion-track op inside the transaction is undone
    /// too, not just the scene edits (`History::abort` reverts through empty
    /// registries and would leave those behind). No-op when no transaction is
    /// open.
    pub fn abort_transaction(&mut self) -> Result<(), SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        self.history.abort_with(&mut ctx)
    }

    /// Revert the ops the open transaction applied after the savepoint `len`
    /// (from [`History::open_len`]) against the whole document, as
    /// [`abort_transaction`](Self::abort_transaction) does, and keep the
    /// transaction open with the ops before it. A caller that applies several
    /// edits into one undo step uses it to undo only the edit that failed.
    pub fn rollback_open_transaction(&mut self, len: usize) -> Result<(), SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        self.history.rollback_open_to(len, &mut ctx)
    }

    /// Install (or clear) the session-journal sink on this doc's history. The
    /// app calls this once it owns the live doc (and after any doc swap) so
    /// every committed edit is recorded; a cloned doc never inherits it.
    pub fn set_journal_sink(&mut self, sink: Option<crate::journal::JournalSink>) {
        self.history.set_journal_sink(sink);
    }

    /// Whether this doc's history is emitting journal events.
    pub fn is_journaling(&self) -> bool {
        self.history.is_journaling()
    }

    /// Undo one transaction. Returns `false` if the undo stack was empty.
    pub fn undo(&mut self) -> Result<bool, SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        let did = self.history.undo(&mut ctx)?;
        if did {
            self.metadata.modified_at = unix_seconds_now();
        }
        Ok(did)
    }

    /// Redo one transaction. Returns `false` if the redo stack was empty.
    pub fn redo(&mut self) -> Result<bool, SceneError> {
        let mut ctx = OpCtx {
            scene: &mut self.scene,
            pages: &mut self.pages,
            active_page: &mut self.active_page,
            components: &mut self.components,
            variables: &mut self.variables,
            active_modes: &mut self.active_modes,
            motion: &mut self.motion,
            flow_start: &mut self.flow_start,
            flows: &mut self.flows,
            presentation: &mut self.presentation,
        };
        let did = self.history.redo(&mut ctx)?;
        if did {
            self.metadata.modified_at = unix_seconds_now();
        }
        Ok(did)
    }

    /// Apply Figma-style constraints to direct children of `parent` when the
    /// parent's size changes (e.g. a frame/artboard resize). This wires the
    /// `constraints` data (imported by fanta-fig-interop and set on nodes) into
    /// live behavior: children with Left/Right/Scale etc. get their transforms
    /// adjusted via `CanvasNode::apply_constraints` + SetTransform ops.
    ///
    /// Returns the number of children whose transforms were updated.
    /// Tools (resize etc.) and importers that mutate container sizes should
    /// call this to keep responsive layout faithful.
    pub fn apply_constraints_for_parent_resize(
        &mut self,
        parent: NodeId,
        old_size: [f64; 2],
        new_size: [f64; 2],
    ) -> Result<usize, SceneError> {
        let children: Vec<NodeId> = self.scene.children_of(Some(parent)).to_vec();
        let mut adjusted = 0usize;
        for cid in children {
            if let Some(child) = self.scene.get(cid) {
                if child.constraints.is_some() {
                    if let Some(new_tx) = child.apply_constraints(old_size, new_size) {
                        let old_tx = child.transform;
                        self.apply(Operation::SetTransform {
                            id: cid,
                            old: old_tx,
                            new: new_tx,
                        })?;
                        adjusted += 1;
                    }
                }
            }
        }
        Ok(adjusted)
    }

    /// A copy of this document for a persistence path that runs off the
    /// editing thread (a background project write, a merge base).
    ///
    /// Presence state is never persisted by `fanta-format` — its project
    /// writer emits only `metadata`, `variables`, `active_modes`, `motion`,
    /// `flow_start`, the component library, the pages, and the scene — so the
    /// clone drops the two presence fields that carry real weight: `history`
    /// (whose `DeleteSubtree` snapshots can outweigh the scene itself on a
    /// long session) and `selection`. The undo stack is likewise cleared by
    /// any merge that uses this clone as its base, so no reader depends on
    /// it. `viewport` and `active_page` are a few words each and are kept
    /// verbatim.
    pub fn clone_for_persist(&self) -> Self {
        Self {
            id: self.id,
            schema_version: self.schema_version,
            metadata: self.metadata.clone(),
            asset_library: self.asset_library.clone(),
            scene: self.scene.clone(),
            pending_layout: self.pending_layout.clone(),
            selection: Selection::new(),
            history: History::new(),
            viewport: self.viewport,
            pages: self.pages.clone(),
            active_page: self.active_page,
            components: self.components.clone(),
            variables: self.variables.clone(),
            styles: self.styles.clone(),
            active_modes: self.active_modes.clone(),
            motion: self.motion.clone(),
            flow_start: self.flow_start,
            flows: self.flows.clone(),
            presentation: self.presentation.clone(),
        }
    }

    pub fn render_scene_for(&self, root: NodeId) -> Option<Scene> {
        use crate::{
            InstanceExpansionContext, InstanceNode, expand_instance_with_context,
            resolved_component_with_context,
        };
        use std::borrow::Cow;
        use std::collections::{HashMap, VecDeque};

        struct PendingInstance<'a> {
            instance: Cow<'a, InstanceNode>,
            mode_anchor: NodeId,
            component_chain: Vec<NodeId>,
        }

        self.scene.get(root)?;
        let mut roots = BTreeSet::from([root]);
        let mut pending = VecDeque::new();
        for id in self.scene.descendants_of(root) {
            if node_has_external_render_source(self.scene.get(id)?) {
                return None;
            }
            if let NodeData::Instance(instance) = &self.scene.get(id)?.data {
                pending.push_back(PendingInstance {
                    instance: Cow::Borrowed(instance),
                    mode_anchor: id,
                    component_chain: Vec::new(),
                });
            }
        }
        let mut nested_masters = HashMap::new();
        let mut inspected_instances = 0usize;
        let mut expanded_nodes = 0usize;
        while let Some(instance) = pending.pop_front() {
            inspected_instances += 1;
            if inspected_instances > 16_384 {
                return None;
            }
            let context = InstanceExpansionContext::new(
                &self.variables,
                &self.active_modes,
                instance.mode_anchor,
            );
            let Some(component) = resolved_component_with_context(
                &self.scene,
                &self.components,
                &instance.instance,
                &context,
            ) else {
                continue;
            };
            let master_root = component.resolved_root;
            self.scene.get(master_root)?;
            if instance.component_chain.contains(&master_root) {
                return None;
            }
            roots.insert(master_root);
            let (has_nested_instances, master_nodes, external_source) =
                *nested_masters.entry(master_root).or_insert_with(|| {
                    let mut nested = false;
                    let mut count = 0usize;
                    let mut external = false;
                    for id in self.scene.descendants_of(master_root) {
                        count += 1;
                        if let Some(node) = self.scene.get(id) {
                            nested |= matches!(node.data, NodeData::Instance(_));
                            external |= node_has_external_render_source(node);
                        }
                    }
                    (nested, count, external)
                });
            if external_source {
                return None;
            }
            if !has_nested_instances {
                continue;
            }
            expanded_nodes = expanded_nodes.checked_add(master_nodes)?;
            if expanded_nodes > 65_536 || pending.len().saturating_add(master_nodes) > 16_384 {
                return None;
            }
            // Expand only masters with nested instances: property defaults,
            // swaps and variable aliases can change their effective targets.
            let expanded = expand_instance_with_context(
                &self.scene,
                &self.components,
                &instance.instance,
                &context,
            );
            let mut component_chain = instance.component_chain;
            component_chain.push(master_root);
            for entry in expanded {
                if node_has_external_render_source(&entry.node) {
                    return None;
                }
                if let NodeData::Instance(nested) = entry.node.data {
                    pending.push_back(PendingInstance {
                        instance: Cow::Owned(nested),
                        mode_anchor: instance.mode_anchor,
                        component_chain: component_chain.clone(),
                    });
                }
            }
        }
        self.scene.extract_subtrees_with_ancestors(roots)
    }

    pub fn render_delta_requires_dependency_refresh(
        &self,
        delta: &crate::scene::SceneDelta,
    ) -> bool {
        delta.nodes.iter().any(|id| {
            self.scene.get(*id).is_none_or(|node| {
                matches!(node.data, NodeData::Instance(_) | NodeData::Group(_))
                    || node_has_external_render_source(node)
            })
        })
    }

    /// Serialize to the canonical `.fant.json` projection.
    pub fn to_json_string(&self) -> serde_json::Result<String> {
        serde_json::to_string(&self.to_authored_json_value()?)
    }

    /// Pretty-printed variant for diff-friendly version control and debugging.
    pub fn to_json_pretty(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(&self.to_authored_json_value()?)
    }

    pub fn to_authored_json_value(&self) -> serde_json::Result<serde_json::Value> {
        use serde::ser::Error as _;
        let mut value = serde_json::to_value(self)?;
        if let Some(nodes) = value
            .get_mut("scene")
            .and_then(|scene| scene.get_mut("nodes"))
            .and_then(serde_json::Value::as_object_mut)
        {
            for root in self.scene.roots() {
                for id in self.scene.descendants_of(*root) {
                    if let Some(node) = self.scene.get(id)
                        && !node.style_assignment.is_empty()
                    {
                        let authored = self
                            .styles
                            .authored_node_value(node)
                            .map_err(serde_json::Error::custom)?;
                        nodes.insert(id.0.to_string(), authored);
                    }
                }
            }
        }
        Ok(value)
    }

    /// Parse from `.fant.json`. Runs any needed schema migration on the raw JSON
    /// FIRST (the bare-JSON load path the AI projection uses must migrate too,
    /// not only the `fanta-format` container path), then deserializes, rebuilds
    /// the scene's child index (`#[serde(skip)]` for compactness), and validates.
    pub fn from_json_str(s: &str) -> Result<Self, DocLoadError> {
        let mut value: serde_json::Value = serde_json::from_str(s)?;
        Self::from_json_value(&mut value)
    }

    /// Load an assembled document without a JSON text round trip. Migration
    /// and [`prepare_doc_json`] update `value` in place, retaining it for
    /// callers' error diagnostics. Deserialization rebuilds the scene's child
    /// index and validates it just as [`Self::from_json_str`] does.
    pub fn from_json_value(value: &mut serde_json::Value) -> Result<Self, DocLoadError> {
        let from = value
            .get("schema_version")
            .and_then(|v| v.as_u64())
            .unwrap_or(1);
        if from > u64::from(SCHEMA_VERSION) {
            return Err(DocLoadError::UnsupportedSchema {
                found: from,
                supported: SCHEMA_VERSION,
            });
        }
        let from = u32::try_from(from).map_err(|_| DocLoadError::UnsupportedSchema {
            found: from,
            supported: SCHEMA_VERSION,
        })?;
        if from < SCHEMA_VERSION {
            migrate_doc_json(value, from)?;
        }
        prepare_doc_json(value)?;
        let mut doc = Doc::deserialize(&*value)?;
        doc.scene.rebuild_child_index();
        doc.scene.validate().map_err(DocLoadError::InvalidScene)?;
        Ok(doc)
    }
}

/// Validate a migrated document's identity maps and compile each node's
/// authored FSS style assignment into its effective properties. Shared by
/// [`Doc::from_json_value`] and the `fanta-format` project loader, which
/// deserializes its assembled value directly, so both load paths agree.
pub fn prepare_doc_json(value: &mut serde_json::Value) -> Result<(), DocLoadError> {
    validate_document_identity_maps(value)?;
    let styles: crate::stylesheet::StyleRegistry = serde_json::from_value(
        value
            .get("styles")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({})),
    )?;
    if let Some(nodes) = value
        .get_mut("scene")
        .and_then(|scene| scene.get_mut("nodes"))
        .and_then(serde_json::Value::as_object_mut)
    {
        for node in nodes.values_mut() {
            let assignment: crate::stylesheet::StyleAssignment = serde_json::from_value(
                node.get("style_assignment")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({})),
            )?;
            if !assignment.is_empty() {
                styles.compile_node_value(node, &assignment)?;
            }
        }
    }
    Ok(())
}

fn validate_document_identity_maps(value: &serde_json::Value) -> Result<(), DocLoadError> {
    fn map_keys(
        value: Option<&serde_json::Value>,
        label: &str,
        identified: bool,
    ) -> Result<(), DocLoadError> {
        let Some(entries) = value.and_then(serde_json::Value::as_object) else {
            return Ok(());
        };
        let mut identities = BTreeSet::new();
        for (key, value) in entries {
            let identity: NodeId = serde_json::from_value(serde_json::Value::String(key.clone()))?;
            if !identities.insert(identity) {
                return Err(DocLoadError::InvalidIdentity(format!(
                    "{label} contains duplicate canonical identity {key}"
                )));
            }
            if identified {
                let authored: NodeId = serde_json::from_value(
                    value.get("id").cloned().unwrap_or(serde_json::Value::Null),
                )?;
                if identity != authored {
                    return Err(DocLoadError::InvalidIdentity(format!(
                        "{label} map key disagrees with its authored identity"
                    )));
                }
            }
        }
        Ok(())
    }
    for (parent, field) in [
        ("scene", "nodes"),
        ("styles", "rules"),
        ("components", "defs"),
        ("components", "sets"),
        ("variables", "collections"),
        ("variables", "variables"),
        ("motion", "clips"),
    ] {
        map_keys(
            value.get(parent).and_then(|value| value.get(field)),
            &format!("{parent}.{field}"),
            true,
        )?;
    }
    if let Some(clips) = value
        .get("motion")
        .and_then(|motion| motion.get("clips"))
        .and_then(serde_json::Value::as_object)
    {
        for clip in clips.values() {
            map_keys(clip.get("tracks"), "motion tracks", true)?;
            if let Some(tracks) = clip.get("tracks").and_then(serde_json::Value::as_object) {
                for track in tracks.values() {
                    map_keys(track.get("keyframes"), "motion keyframes", true)?;
                }
            }
        }
    }
    if let Some(variables) = value
        .get("variables")
        .and_then(|variables| variables.get("variables"))
        .and_then(serde_json::Value::as_object)
    {
        for variable in variables.values() {
            map_keys(variable.get("values_by_mode"), "variable modes", false)?;
        }
    }
    map_keys(value.get("active_modes"), "active modes", false)?;
    Ok(())
}

/// Migrate a raw `.fant.json` [`serde_json::Value`] in place from `from_version`
/// up to [`SCHEMA_VERSION`]. Shared by [`Doc::from_json_value`] and the
/// `fanta-format` container loader so both load paths apply the same steps.
///
/// Steps:
/// - **v1 → v2**: `PathData` changed from a bare segment array to an object
///   `{ "segments": [...] }`. Walk the whole doc generically and wrap every
///   vector node's array `path` — including paths embedded in persisted history
///   op snapshots (`DeleteSubtree`, `ReplaceData`), which a node-tree-only walk
///   would miss. Idempotent (an object `path` passes through).
/// - **v2 → v3**: no structural rewrite. v3 reserves the `text_path` enum tag,
///   so stamping the version provides an explicit forward-compatibility gate.
pub fn migrate_doc_json(
    value: &mut serde_json::Value,
    from_version: u32,
) -> Result<(), DocMigrationError> {
    migrate_doc_json_to(value, from_version, SCHEMA_VERSION)
}

/// Apply migrations up to an explicit supported target version.
///
/// `fanta-format` uses this for its adjacent-step migration table, while the
/// raw JSON loader always targets [`SCHEMA_VERSION`] through
/// [`migrate_doc_json`]. Invalid bounds are reported without changing `value`.
pub fn migrate_doc_json_to(
    value: &mut serde_json::Value,
    from_version: u32,
    to_version: u32,
) -> Result<(), DocMigrationError> {
    if to_version > SCHEMA_VERSION {
        return Err(DocMigrationError::UnsupportedTarget {
            target: to_version,
            supported: SCHEMA_VERSION,
        });
    }
    if from_version > to_version {
        return Err(DocMigrationError::Backward {
            from: from_version,
            to: to_version,
        });
    }
    if from_version < 2 && to_version >= 2 {
        migrate_v1_to_v2(value);
    }
    if let serde_json::Value::Object(map) = value {
        map.insert("schema_version".into(), serde_json::Value::from(to_version));
    }
    Ok(())
}

/// Recursively wrap any vector node's bare-array `path` into `{ "segments": [...] }`.
fn migrate_v1_to_v2(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let is_vector = map.get("type").and_then(|t| t.as_str()) == Some("vector");
            if is_vector {
                if let Some(path) = map.get_mut("path") {
                    if path.is_array() {
                        let segments = path.take();
                        *path = serde_json::json!({ "segments": segments });
                    }
                }
            }
            for child in map.values_mut() {
                migrate_v1_to_v2(child);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                migrate_v1_to_v2(item);
            }
        }
        _ => {}
    }
}

fn node_has_external_render_source(node: &crate::CanvasNode) -> bool {
    let pattern = |fill: &crate::Fill| matches!(fill, crate::Fill::Pattern { .. });
    let pattern_stroke = |stroke: &crate::Stroke| pattern(&stroke.paint);
    match &node.data {
        NodeData::Group(group) => {
            group.background.as_ref().is_some_and(pattern)
                || group.background_fills.iter().any(pattern)
                || group.strokes.iter().any(pattern_stroke)
        }
        NodeData::Vector(vector) => {
            vector.fills.iter().any(pattern) || vector.strokes.iter().any(pattern_stroke)
        }
        NodeData::Boolean(boolean) => {
            boolean.fills.iter().any(pattern) || boolean.strokes.iter().any(pattern_stroke)
        }
        NodeData::Instance(instance) => {
            instance.overrides.iter().any(|entry| match &entry.value {
                crate::OverrideValue::Fills { fills } => fills.iter().any(pattern),
                crate::OverrideValue::Strokes { strokes } => strokes.iter().any(pattern_stroke),
                crate::OverrideValue::Field { value } => value.as_object().is_none_or(|fields| {
                    // These channels change text or geometry, and cannot add a
                    // component target or paint that reads another scene tree.
                    fields.keys().any(|field| {
                        !matches!(field.as_str(), "style" | "clip_size" | "local_size")
                    })
                }),
                _ => false,
            }) || instance.derived.iter().any(|entry| {
                entry
                    .fills
                    .as_ref()
                    .is_some_and(|fills| fills.iter().any(pattern))
            })
        }
        _ => false,
    }
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAsset {
    pub name: String,
    pub kind: ProjectAssetKind,
    /// The project-relative path of a file the design links where it is
    /// (ADR 0033). `None` for an asset kept in the project's `assets/` store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectAssetKind {
    Image,
    Svg,
    Video,
    Audio,
}

/// Lightweight metadata shown in file pickers and recent-files lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocMetadata {
    pub title: String,
    /// Unix epoch seconds.
    pub created_at: i64,
    /// Unix epoch seconds.
    pub modified_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

impl Default for DocMetadata {
    fn default() -> Self {
        let now = unix_seconds_now();
        Self {
            title: "Untitled".into(),
            created_at: now,
            modified_at: now,
            author: None,
        }
    }
}

/// Last-saved viewport state. Persisted so re-opens land where the user left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    /// Viewport center in world space.
    pub center: [f64; 2],
    /// Zoom factor — world units per screen pixel inverted. 1.0 = 100%.
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

/// Errors that can happen when loading a `.fant.json`.
#[derive(Debug, thiserror::Error)]
pub enum DocLoadError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("document schema {found} is newer than supported schema {supported}")]
    UnsupportedSchema { found: u64, supported: u32 },
    #[error("document schema migration failed: {0}")]
    Migration(#[from] DocMigrationError),
    #[error("scene failed validation: {0}")]
    InvalidScene(SceneError),
    #[error("invalid style: {0}")]
    InvalidStyle(#[from] crate::stylesheet::StyleError),
    #[error("invalid document identity: {0}")]
    InvalidIdentity(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DocMigrationError {
    #[error("cannot migrate backward from schema {from} to schema {to}")]
    Backward { from: u32, to: u32 },
    #[error("migration target {target} is newer than supported schema {supported}")]
    UnsupportedTarget { target: u32, supported: u32 },
}

fn unix_seconds_now() -> i64 {
    // web_time re-exports std on native; on browser wasm std's SystemTime panics.
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_variable_value(variable_type: VariableType) -> VarValue {
    match variable_type {
        VariableType::Color => VarValue::Color {
            value: crate::color::Color::BLACK,
        },
        VariableType::Float => VarValue::Float { value: 0.0 },
        VariableType::String => VarValue::String {
            value: String::new(),
        },
        VariableType::Boolean => VarValue::Boolean { value: false },
        VariableType::Typography => VarValue::TextStyle {
            value: crate::node::TextStyle::default(),
        },
        VariableType::Enum => VarValue::Enum {
            value: String::new(),
        },
        VariableType::Image => VarValue::Image { value: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{CanvasNode, GroupNode, NodeData, Reaction, Trigger, VectorNode};
    use crate::variables::{Variable, VariableCollection};
    use crate::{BoundProp, NodeId, ReactionId, Stroke, color::Color};

    fn render_test_instance(component: crate::ComponentId) -> crate::InstanceNode {
        crate::InstanceNode {
            component,
            overrides: Vec::new(),
            prop_values: BTreeMap::new(),
            derived: Vec::new(),
            local_size: [20.0, 20.0],
        }
    }

    #[test]
    fn render_scene_follows_nested_swaps_and_excludes_unrelated_geometry() {
        let mut document = Doc::new();
        let page = add_root_group(&mut document, "Home");
        document.add_page(page);
        let other_page = add_root_group(&mut document, "Other");
        document.add_page(other_page);
        let library = add_root_group(&mut document, "Library");
        let mut components = Vec::new();
        for name in ["Container", "Original", "Replacement", "Unused"] {
            let mut root = CanvasNode::new(NodeData::Group(GroupNode::default()));
            root.parent = Some(library);
            root.name = name.into();
            let root_id = document.scene.insert(root).expect("master root");
            let component = crate::ComponentId::new();
            document.components.defs.insert(
                component,
                crate::ComponentDef::new(component, root_id, name),
            );
            components.push((component, root_id));
        }
        let [
            (container, container_root),
            (original, original_root),
            (replacement, replacement_root),
            (_, unused_root),
        ] = components.as_slice()
        else {
            panic!("four fixture components");
        };
        let mut nested = CanvasNode::new(NodeData::Instance(render_test_instance(*original)));
        nested.parent = Some(*container_root);
        let nested_id = document.scene.insert(nested).expect("nested instance");
        let mut placed_instance = render_test_instance(*container);
        placed_instance.overrides.push(crate::Override {
            target_path: crate::def_local_path(&document.scene, *container_root, nested_id),
            target_prop: BoundProp::Visible,
            value: crate::OverrideValue::SwapInstance {
                component: *replacement,
            },
        });
        let mut placement = CanvasNode::new(NodeData::Instance(placed_instance.clone()));
        placement.parent = Some(page);
        let placement_id = document.scene.insert(placement).expect("placement");
        let snapshot = document
            .render_scene_for(page)
            .expect("render dependency closure");
        snapshot.validate().expect("valid dependency scene");
        assert!(snapshot.contains(page));
        assert!(snapshot.contains(library));
        assert!(snapshot.contains(*container_root));
        assert!(snapshot.contains(*replacement_root));
        assert!(!snapshot.contains(*original_root));
        assert!(!snapshot.contains(*unused_root));
        assert!(!snapshot.contains(other_page));
        assert!(snapshot.shares_node(&document.scene, placement_id));
        let full_context = crate::InstanceExpansionContext::new(
            &document.variables,
            &document.active_modes,
            placement_id,
        );
        let expected = crate::expand_instance_with_context(
            &document.scene,
            &document.components,
            &placed_instance,
            &full_context,
        );
        let actual = crate::expand_instance_with_context(
            &snapshot,
            &document.components,
            &placed_instance,
            &full_context,
        );
        let values = |expanded: Vec<crate::ExpandedNode>| {
            expanded
                .into_iter()
                .map(|entry| (entry.def_path, entry.node.data, entry.node.transform))
                .collect::<Vec<_>>()
        };
        assert_eq!(values(actual), values(expected));
        let master_snapshot = document
            .render_scene_for(*container_root)
            .expect("master scope");
        assert!(master_snapshot.contains(*original_root));
        assert!(!master_snapshot.contains(*replacement_root));
    }

    #[test]
    fn render_scene_falls_back_for_external_patterns_opaque_overrides_and_cycles() {
        let mut document = Doc::new();
        let page = add_root_group(&mut document, "Home");
        let source = add_root_group(&mut document, "External pattern");
        let pattern: crate::Fill = serde_json::from_value(serde_json::json!({
            "kind": "pattern", "pattern": { "source_node_id": source }
        }))
        .expect("pattern fill");
        let group = document
            .scene
            .get_mut(page)
            .expect("page")
            .data
            .as_group_mut()
            .expect("group");
        group.background = Some(pattern);
        assert!(document.render_scene_for(page).is_none());
        document
            .scene
            .get_mut(page)
            .expect("page")
            .data
            .as_group_mut()
            .expect("group")
            .background = None;
        let master = add_root_group(&mut document, "Recursive master");
        let component = crate::ComponentId::new();
        document.components.defs.insert(
            component,
            crate::ComponentDef::new(component, master, "Recursive"),
        );
        let mut nested = CanvasNode::new(NodeData::Instance(render_test_instance(component)));
        nested.parent = Some(master);
        document.scene.insert(nested).expect("recursive child");
        let mut instance = render_test_instance(component);
        let mut placement = CanvasNode::new(NodeData::Instance(instance.clone()));
        placement.parent = Some(page);
        let placement_id = document.scene.insert(placement).expect("placement");
        assert!(document.render_scene_for(page).is_none());
        instance.overrides.push(crate::Override {
            target_path: Default::default(),
            target_prop: BoundProp::Visible,
            value: crate::OverrideValue::Field {
                value: serde_json::json!({"opacity": 0.5}),
            },
        });
        document
            .scene
            .get_mut(placement_id)
            .expect("placement")
            .data = NodeData::Instance(instance);
        assert!(document.render_scene_for(page).is_none());
    }

    #[test]
    fn render_scene_scopes_geometry_and_text_style_field_overrides() {
        let mut document = Doc::new();
        let page = add_root_group(&mut document, "Home");
        let master = add_root_group(&mut document, "Master");
        let unused = add_root_group(&mut document, "Unused master");
        let component = crate::ComponentId::new();
        document.components.defs.insert(
            component,
            crate::ComponentDef::new(component, master, "Master"),
        );
        let mut instance = render_test_instance(component);
        instance.overrides.push(crate::Override {
            target_path: Default::default(),
            target_prop: BoundProp::Visible,
            value: crate::OverrideValue::Field {
                value: serde_json::json!({
                    "clip_size": [120.0, 80.0],
                    "local_size": [140.0, 100.0],
                    "style": {"font_family": "Inter", "size_px": 24.0}
                }),
            },
        });
        let mut placement = CanvasNode::new(NodeData::Instance(instance));
        placement.parent = Some(page);
        let placement = document.scene.insert(placement).expect("placement");
        let snapshot = document.render_scene_for(page).expect("scoped fields");
        assert!(snapshot.contains(master));
        assert!(snapshot.contains(placement));
        assert!(!snapshot.contains(unused));
        let NodeData::Instance(instance) =
            &mut document.scene.get_mut(placement).expect("placement").data
        else {
            panic!("instance");
        };
        instance.overrides.push(crate::Override {
            target_path: Default::default(),
            target_prop: BoundProp::Visible,
            value: crate::OverrideValue::Field {
                value: serde_json::json!({"background_fills": []}),
            },
        });
        assert!(document.render_scene_for(page).is_none());
    }

    #[test]
    fn deleting_variable_bakes_bindings_replaces_aliases_and_undoes_exactly() {
        let mut doc = Doc::new();
        let collection_id = VariableCollectionId::from_u128(1);
        let light = ModeId::from_u128(2);
        let dark = ModeId::from_u128(3);
        let alias_id = VariableId::from_u128(4);
        let target_id = VariableId::from_u128(5);
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Theme".into(),
                modes: vec![
                    Mode {
                        id: light,
                        name: "Light".into(),
                    },
                    Mode {
                        id: dark,
                        name: "Dark".into(),
                    },
                ],
                default_mode: light,
                variable_order: vec![alias_id, target_id],
            },
        );
        doc.variables.variables.insert(
            target_id,
            Variable {
                id: target_id,
                collection: collection_id,
                name: "Background".into(),
                ty: VariableType::Color,
                values_by_mode: BTreeMap::from([
                    (
                        light,
                        VarValue::Color {
                            value: Color::WHITE,
                        },
                    ),
                    (
                        dark,
                        VarValue::Color {
                            value: Color::BLACK,
                        },
                    ),
                ]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );
        doc.variables.variables.insert(
            alias_id,
            Variable {
                id: alias_id,
                collection: collection_id,
                name: "Surface".into(),
                ty: VariableType::Color,
                values_by_mode: BTreeMap::from([
                    (
                        light,
                        VarValue::Alias {
                            variable: target_id,
                        },
                    ),
                    (
                        dark,
                        VarValue::Alias {
                            variable: target_id,
                        },
                    ),
                ]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );
        let mut node = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            10.0,
            10.0,
            Color::BLACK,
        )));
        if let NodeData::Vector(vector) = &mut node.data {
            vector.strokes.push(Stroke::solid(Color::BLACK, 1.0));
        }
        let node_id = node.id;
        node.bindings
            .insert(BoundProp::FillColor { index: 0 }, target_id);
        node.bindings
            .insert(BoundProp::StrokeColor { index: 0 }, target_id);
        node.reactions.push(Reaction {
            id: ReactionId::from_u128(6),
            trigger: Trigger::Click,
            action: Action::SetVariable {
                variable: target_id,
                value: VarValue::Color {
                    value: Color::BLACK,
                },
            },
            extra_actions: vec![
                Action::Conditional {
                    branches: vec![crate::ConditionalBranch {
                        condition: crate::Condition::Compare {
                            variable: target_id,
                            op: crate::CompareOp::Equal,
                            value: VarValue::Color {
                                value: Color::BLACK,
                            },
                        },
                        actions: vec![Action::Back],
                    }],
                    otherwise: Vec::new(),
                },
                Action::AdjustVariable {
                    variable: target_id,
                    delta: 1.0,
                },
                Action::ToggleVariable {
                    variable: target_id,
                },
                Action::CycleVariable {
                    variable: target_id,
                },
                Action::Back,
            ],
            transition: None,
            animation: None,
        });
        doc.scene.insert(node).unwrap();
        let original_variables = serde_json::to_value(&doc.variables).unwrap();
        let original_scene = serde_json::to_value(&doc.scene).unwrap();

        doc.apply_transaction(doc.delete_variable_transaction(target_id).unwrap())
            .unwrap();
        assert!(!doc.variables.variables.contains_key(&target_id));
        assert_eq!(
            doc.variables.collections[&collection_id].variable_order,
            vec![alias_id]
        );
        assert_eq!(
            doc.variables.variables[&alias_id].values_by_mode[&light],
            VarValue::Color {
                value: Color::WHITE
            }
        );
        assert_eq!(
            doc.variables.variables[&alias_id].values_by_mode[&dark],
            VarValue::Color {
                value: Color::BLACK
            }
        );
        let node = doc.scene.get(node_id).unwrap();
        assert!(node.bindings.is_empty());
        assert!(matches!(node.reactions[0].action, Action::Back));
        assert!(node.reactions[0].extra_actions.is_empty());
        if let NodeData::Vector(vector) = &node.data {
            assert_eq!(vector.fills[0].solid_color(), Some(Color::WHITE));
            assert_eq!(vector.strokes[0].paint.solid_color(), Some(Color::WHITE));
        } else {
            panic!("expected vector node");
        }

        assert!(doc.undo().unwrap());
        assert_eq!(
            serde_json::to_value(&doc.variables).unwrap(),
            original_variables
        );
        assert_eq!(serde_json::to_value(&doc.scene).unwrap(), original_scene);
        assert!(doc.redo().unwrap());
        assert!(!doc.variables.variables.contains_key(&target_id));
    }

    #[test]
    fn deleting_final_mode_and_adding_another_recovers_values_and_undoes() {
        let mut doc = Doc::new();
        let collection_id = VariableCollectionId::from_u128(11);
        let original_mode = ModeId::from_u128(12);
        let variable_id = VariableId::from_u128(13);
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Theme".into(),
                modes: vec![Mode {
                    id: original_mode,
                    name: "Original".into(),
                }],
                default_mode: original_mode,
                variable_order: vec![variable_id],
            },
        );
        doc.variables.variables.insert(
            variable_id,
            Variable {
                id: variable_id,
                collection: collection_id,
                name: "Background".into(),
                ty: VariableType::Color,
                values_by_mode: BTreeMap::from([(
                    original_mode,
                    VarValue::Color {
                        value: Color::WHITE,
                    },
                )]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );
        doc.active_modes.insert(collection_id, original_mode);
        let mut frame = CanvasNode::new(NodeData::Group(GroupNode::default()));
        if let NodeData::Group(group) = &mut frame.data {
            group.explicit_modes.insert(collection_id, original_mode);
        }
        let frame_id = frame.id;
        doc.scene.insert(frame).unwrap();
        let original_variables = serde_json::to_value(&doc.variables).unwrap();
        let original_scene = serde_json::to_value(&doc.scene).unwrap();
        let original_active_modes = doc.active_modes.clone();

        doc.apply_transaction(
            doc.remove_mode_transaction(collection_id, original_mode)
                .unwrap(),
        )
        .unwrap();
        assert!(doc.variables.collections[&collection_id].modes.is_empty());
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            ModeId::from_u128(0)
        );
        assert!(
            doc.variables.variables[&variable_id]
                .values_by_mode
                .is_empty()
        );
        assert!(!doc.active_modes.contains_key(&collection_id));
        if let NodeData::Group(group) = &doc.scene.get(frame_id).unwrap().data {
            assert!(!group.explicit_modes.contains_key(&collection_id));
        }
        assert!(
            crate::resolve::resolve_bound_value(
                &doc.variables,
                &doc.scene,
                frame_id,
                &doc.active_modes,
                variable_id,
            )
            .is_none()
        );

        let new_mode = Mode {
            id: ModeId::from_u128(14),
            name: "Fresh".into(),
        };
        doc.apply_transaction(
            doc.add_mode_transaction(collection_id, new_mode.clone())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            new_mode.id
        );
        assert_eq!(
            doc.variables.variables[&variable_id].values_by_mode[&new_mode.id],
            VarValue::Color {
                value: Color::BLACK
            }
        );
        assert!(doc.undo().unwrap());
        assert!(doc.variables.collections[&collection_id].modes.is_empty());
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            ModeId::from_u128(0)
        );
        assert!(doc.undo().unwrap());
        assert_eq!(
            serde_json::to_value(&doc.variables).unwrap(),
            original_variables
        );
        assert_eq!(serde_json::to_value(&doc.scene).unwrap(), original_scene);
        assert_eq!(doc.active_modes, original_active_modes);
        assert!(doc.redo().unwrap());
        assert!(doc.variables.collections[&collection_id].modes.is_empty());
    }

    #[test]
    fn deleting_default_mode_selects_surviving_mode_and_restores_on_undo() {
        let mut doc = Doc::new();
        let collection_id = VariableCollectionId::from_u128(21);
        let first = ModeId::from_u128(22);
        let second = ModeId::from_u128(23);
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Theme".into(),
                modes: vec![
                    Mode {
                        id: first,
                        name: "First".into(),
                    },
                    Mode {
                        id: second,
                        name: "Second".into(),
                    },
                ],
                default_mode: first,
                variable_order: Vec::new(),
            },
        );
        doc.apply_transaction(doc.remove_mode_transaction(collection_id, first).unwrap())
            .unwrap();
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            second
        );
        assert_eq!(doc.variables.collections[&collection_id].modes.len(), 1);
        assert!(doc.undo().unwrap());
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            first
        );
        assert_eq!(doc.variables.collections[&collection_id].modes.len(), 2);
    }

    #[test]
    fn adding_mode_to_noncanonical_empty_collection_restores_default_on_undo() {
        let mut doc = Doc::new();
        let collection_id = VariableCollectionId::from_u128(31);
        let stale_default = ModeId::from_u128(32);
        let new_mode = Mode {
            id: ModeId::from_u128(33),
            name: "Fresh".into(),
        };
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Empty".into(),
                modes: Vec::new(),
                default_mode: stale_default,
                variable_order: Vec::new(),
            },
        );
        doc.apply_transaction(
            doc.add_mode_transaction(collection_id, new_mode.clone())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            new_mode.id
        );
        assert!(doc.undo().unwrap());
        assert!(doc.variables.collections[&collection_id].modes.is_empty());
        assert_eq!(
            doc.variables.collections[&collection_id].default_mode,
            stale_default
        );
    }

    #[test]
    fn empty_doc_round_trips_through_json() {
        let d = Doc::new();
        let s = d.to_json_string().unwrap();
        let back = Doc::from_json_str(&s).unwrap();
        assert_eq!(back.id, d.id);
        assert_eq!(back.schema_version, SCHEMA_VERSION);
    }

    fn json_value_fixture() -> Result<(Doc, NodeId, NodeId, NodeId), SceneError> {
        let mut doc = Doc::new();
        let mut parent = CanvasNode::new(NodeData::Group(GroupNode::default()));
        parent.id = NodeId::from_u128(1);
        let parent_id = parent.id;
        doc.apply(Operation::create_node(parent))?;
        let mut later = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            20.0,
            30.0,
            Color::BLACK,
        )));
        later.id = NodeId::from_u128(2);
        later.parent = Some(parent_id);
        later.index = crate::index::IndexKey::from_raw(2.0000000000000004);
        later.opacity = crate::style::UnitInterval::new(0.35179502);
        later.name = "quote \" and newline\n雪".into();
        let later_id = later.id;
        doc.apply(Operation::create_node(later))?;
        let mut earlier = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            1.0,
            2.0,
            3.0,
            4.0,
            Color::BLACK,
        )));
        earlier.id = NodeId::from_u128(3);
        earlier.parent = Some(parent_id);
        earlier.index = crate::index::IndexKey::from_raw(0.9999999999999999);
        let earlier_id = earlier.id;
        doc.apply(Operation::create_node(earlier))?;
        doc.pages.push(parent_id);
        doc.active_page = Some(parent_id);
        doc.selection.replace_with(vec![later_id]);
        doc.viewport.center = [0.1, -0.0];
        doc.viewport.zoom = 1.0000000000000002;
        doc.metadata.created_at = 9_007_199_254_740_993;
        Ok((doc, parent_id, earlier_id, later_id))
    }

    #[test]
    fn json_value_load_preserves_serialized_doc_and_ordered_children()
    -> Result<(), Box<dyn std::error::Error>> {
        let (doc, parent, earlier, later) = json_value_fixture()?;
        let original = serde_json::to_value(&doc)?;
        let mut value = original.clone();
        let unindexed: Doc = serde_json::from_value(original.clone())?;
        assert!(unindexed.scene.roots().is_empty());
        assert!(unindexed.scene.children_of(Some(parent)).is_empty());

        let direct = Doc::from_json_value(&mut value)?;
        let from_string = Doc::from_json_str(&doc.to_json_pretty()?)?;
        assert_eq!(value, original);
        for loaded in [&direct, &from_string] {
            assert_eq!(loaded.scene.roots(), &[parent]);
            assert_eq!(loaded.scene.children_of(Some(parent)), &[earlier, later]);
            assert_eq!(serde_json::to_value(loaded)?, original);
            assert!(loaded.history.can_undo());
        }
        assert_eq!(direct.to_json_string()?, from_string.to_json_string()?);
        assert_eq!(direct.to_json_pretty()?, from_string.to_json_pretty()?);
        Ok(())
    }

    fn use_legacy_vector_paths(value: &mut serde_json::Value) -> usize {
        match value {
            serde_json::Value::Object(object) => {
                let mut replaced = 0;
                if object.get("type").and_then(|value| value.as_str()) == Some("vector")
                    && let Some(path) = object.get_mut("path")
                    && let Some(segments) = path.get_mut("segments")
                {
                    *path = segments.take();
                    replaced += 1;
                }
                replaced
                    + object
                        .values_mut()
                        .map(use_legacy_vector_paths)
                        .sum::<usize>()
            }
            serde_json::Value::Array(items) => items.iter_mut().map(use_legacy_vector_paths).sum(),
            _ => 0,
        }
    }

    #[test]
    fn json_value_load_migrates_scene_and_history_paths() -> Result<(), Box<dyn std::error::Error>>
    {
        let (doc, parent, earlier, later) = json_value_fixture()?;
        let current = serde_json::to_value(&doc)?;
        for version in [None, Some(1), Some(2)] {
            let mut legacy = current.clone();
            if version != Some(2) {
                assert_eq!(use_legacy_vector_paths(&mut legacy), 4);
            }
            let object = legacy.as_object_mut().ok_or("document must be an object")?;
            match version {
                Some(version) => {
                    object.insert("schema_version".into(), version.into());
                }
                None => {
                    object.remove("schema_version");
                }
            }
            let source = serde_json::to_string(&legacy)?;
            let loaded = Doc::from_json_value(&mut legacy)?;
            assert_eq!(legacy, current);
            assert_eq!(loaded.scene.children_of(Some(parent)), &[earlier, later]);
            assert_eq!(serde_json::to_value(&loaded)?, current);
            assert_eq!(serde_json::to_value(Doc::from_json_str(&source)?)?, current);
            assert_eq!(
                serde_json::to_value(Doc::from_json_value(&mut legacy)?)?,
                current
            );
        }
        Ok(())
    }

    #[test]
    fn json_value_load_rejects_future_schema_without_mutating_input()
    -> Result<(), Box<dyn std::error::Error>> {
        for version in [u64::from(SCHEMA_VERSION) + 1, u64::MAX] {
            let mut value = serde_json::to_value(Doc::new())?;
            *value.get_mut("schema_version").ok_or("missing schema")? = version.into();
            let original = value.clone();
            let direct = Doc::from_json_value(&mut value);
            let from_string = Doc::from_json_str(&serde_json::to_string(&original)?);
            for result in [direct, from_string] {
                assert!(matches!(
                    result,
                    Err(DocLoadError::UnsupportedSchema { found, supported })
                        if found == version && supported == SCHEMA_VERSION
                ));
            }
            assert_eq!(value, original);
        }
        Ok(())
    }

    #[test]
    fn json_value_load_keeps_malformed_and_invalid_scene_rejection()
    -> Result<(), Box<dyn std::error::Error>> {
        let (doc, _, _, later) = json_value_fixture()?;
        let mut bad_metadata = serde_json::to_value(&doc)?;
        *bad_metadata
            .pointer_mut("/metadata/title")
            .ok_or("missing title")? = false.into();
        let mut missing_id = serde_json::to_value(&doc)?;
        missing_id
            .as_object_mut()
            .ok_or("document must be an object")?
            .remove("id");
        for mut value in [
            serde_json::Value::Null,
            serde_json::json!([]),
            bad_metadata,
            missing_id,
        ] {
            let original = value.clone();
            assert!(matches!(
                Doc::from_json_value(&mut value),
                Err(DocLoadError::Json(_))
            ));
            assert!(matches!(
                Doc::from_json_str(&serde_json::to_string(&original)?),
                Err(DocLoadError::Json(_))
            ));
            assert_eq!(value, original);
        }
        let mut orphan = serde_json::to_value(&doc)?;
        let later_key = serde_json::to_value(later)?;
        let later_key = later_key
            .as_str()
            .ok_or("node ID must serialize as a string")?;
        *orphan
            .pointer_mut(&format!("/scene/nodes/{later_key}/parent"))
            .ok_or("missing parent")? = serde_json::to_value(NodeId::from_u128(99))?;
        let original = orphan.clone();
        assert!(matches!(
            Doc::from_json_value(&mut orphan),
            Err(DocLoadError::InvalidScene(_))
        ));
        assert!(matches!(
            Doc::from_json_str(&serde_json::to_string(&original)?),
            Err(DocLoadError::InvalidScene(_))
        ));
        assert_eq!(orphan, original);
        assert!(
            matches!(Doc::from_json_str("{"), Err(DocLoadError::Json(error)) if error.is_syntax() || error.is_eof())
        );
        Ok(())
    }

    #[test]
    fn schema_v2_doc_loads_as_v3_without_structural_rewrite() {
        let mut old = serde_json::to_value(Doc::new()).expect("current doc serializes");
        old["schema_version"] = serde_json::Value::from(2);

        let loaded = Doc::from_json_str(&old.to_string()).expect("v2 doc migrates");
        let mut loaded = serde_json::to_value(loaded).expect("migrated doc serializes");
        loaded["schema_version"] = serde_json::Value::from(2);

        assert_eq!(loaded, old, "v2 to v3 only stamps the schema version");
    }

    #[test]
    fn raw_json_loader_rejects_a_future_schema() {
        let mut value = serde_json::to_value(Doc::new()).expect("doc serializes");
        value["schema_version"] = serde_json::Value::from(SCHEMA_VERSION + 1);

        let error = Doc::from_json_str(&value.to_string()).expect_err("future schema rejected");
        assert!(matches!(
            error,
            DocLoadError::UnsupportedSchema {
                found,
                supported
            } if found == u64::from(SCHEMA_VERSION + 1) && supported == SCHEMA_VERSION
        ));
    }

    #[test]
    fn raw_json_loader_rejects_schema_versions_larger_than_u32() {
        let mut value = serde_json::to_value(Doc::new()).expect("doc serializes");
        value["schema_version"] = serde_json::Value::from(u64::MAX);

        let error = Doc::from_json_str(&value.to_string()).expect_err("huge schema rejected");
        assert!(matches!(
            error,
            DocLoadError::UnsupportedSchema {
                found: u64::MAX,
                supported: SCHEMA_VERSION
            }
        ));
    }

    #[test]
    fn migration_rejects_invalid_bounds_without_mutating_input() {
        let original = serde_json::json!({"schema_version": 2, "opaque": [1, 2, 3]});
        for (from, to, expected) in [
            (
                2,
                SCHEMA_VERSION + 1,
                DocMigrationError::UnsupportedTarget {
                    target: SCHEMA_VERSION + 1,
                    supported: SCHEMA_VERSION,
                },
            ),
            (3, 2, DocMigrationError::Backward { from: 3, to: 2 }),
        ] {
            let mut value = original.clone();
            assert_eq!(migrate_doc_json_to(&mut value, from, to), Err(expected));
            assert_eq!(value, original);
        }
    }

    /// Insert a root-level group named `name` and return its id.
    fn add_root_group(doc: &mut Doc, name: &str) -> NodeId {
        let mut g = CanvasNode::new(NodeData::Group(GroupNode::default()));
        g.name = name.to_owned();
        let id = g.id;
        doc.apply(Operation::create_node(g)).unwrap();
        id
    }

    #[test]
    fn aborting_a_transaction_rolls_back_doc_level_ops_too() {
        let mut doc = Doc::new();
        let frame = add_root_group(&mut doc, "Card");
        let defs_before = doc.components.defs.len();

        doc.history.begin("Batch", &mut doc.scene);
        let component = crate::id::ComponentId::new();
        doc.apply(Operation::DefineComponent {
            def: Box::new(crate::component::ComponentDef::new(
                component, frame, "Card",
            )),
        })
        .unwrap();
        let original = doc.scene.get(frame).unwrap().transform;
        let moved = original.then(&crate::transform::Transform2D::translation(10.0, 0.0));
        doc.apply(Operation::SetTransform {
            id: frame,
            old: original,
            new: moved,
        })
        .unwrap();
        assert!(doc.is_component_root(frame));
        assert_eq!(doc.scene.get(frame).unwrap().transform, moved);

        doc.abort_transaction().unwrap();

        assert_eq!(doc.components.defs.len(), defs_before);
        assert!(!doc.is_component_root(frame));
        assert_eq!(doc.scene.get(frame).unwrap().transform, original);
        assert_eq!(
            doc.history.undo_depth(),
            1,
            "only the frame's creation remains"
        );
    }

    #[test]
    fn rolling_back_to_a_savepoint_keeps_earlier_ops_open() {
        let mut doc = Doc::new();
        let frame = add_root_group(&mut doc, "Card");
        let original = doc.scene.get(frame).unwrap().transform;
        let first = original.then(&crate::transform::Transform2D::translation(10.0, 0.0));
        let second = first.then(&crate::transform::Transform2D::translation(0.0, 10.0));

        doc.history.begin("Edits", &mut doc.scene);
        doc.apply(Operation::SetTransform {
            id: frame,
            old: original,
            new: first,
        })
        .unwrap();
        let savepoint = doc.history.open_len().expect("an open transaction");
        doc.apply(Operation::SetName {
            id: frame,
            old: "Card".into(),
            new: "Hero".into(),
        })
        .unwrap();
        doc.apply(Operation::SetTransform {
            id: frame,
            old: first,
            new: second,
        })
        .unwrap();

        doc.rollback_open_transaction(savepoint).unwrap();
        assert_eq!(doc.history.open_len(), Some(savepoint));
        assert_eq!(doc.scene.get(frame).unwrap().transform, first);
        assert_eq!(doc.scene.get(frame).unwrap().name, "Card");

        doc.history.commit(&mut doc.scene);
        assert!(doc.undo().unwrap());
        assert_eq!(doc.scene.get(frame).unwrap().transform, original);
    }

    #[test]
    fn rollback_reverts_doc_level_ops() {
        let mut doc = Doc::new();
        let frame = add_root_group(&mut doc, "Card");
        doc.history.begin("Edits", &mut doc.scene);
        let savepoint = doc.history.open_len().expect("an open transaction");
        doc.apply(Operation::DefineComponent {
            def: Box::new(crate::component::ComponentDef::new(
                crate::id::ComponentId::new(),
                frame,
                "Card",
            )),
        })
        .unwrap();
        assert!(doc.is_component_root(frame));
        doc.rollback_open_transaction(savepoint).unwrap();
        assert!(!doc.is_component_root(frame));
    }

    #[test]
    fn relabeling_an_open_transaction_names_the_committed_step() {
        let mut doc = Doc::new();
        assert!(!doc.history.set_open_label("Nothing open"));
        doc.history.begin("", &mut doc.scene);
        add_root_group(&mut doc, "Card");
        assert!(doc.history.set_open_label("Add a card"));
        doc.history.commit(&mut doc.scene);
        assert_eq!(doc.history.next_undo_label(), Some("Add a card"));
    }

    #[test]
    fn pages_track_order_active_and_names() {
        let mut d = Doc::new();
        assert!(d.pages().is_empty());
        assert_eq!(d.active_page(), None);

        let p1 = add_root_group(&mut d, "Cover");
        let p2 = add_root_group(&mut d, "Components");
        d.add_page(p1);
        d.add_page(p2);

        // Insertion order preserved; first added page becomes active.
        assert_eq!(d.pages(), &[p1, p2]);
        assert_eq!(d.active_page(), Some(p1));
        assert_eq!(d.page_name(p1), Some("Cover"));
        assert_eq!(d.page_name(p2), Some("Components"));

        // Adding a duplicate is a no-op and doesn't disturb the active page.
        d.add_page(p1);
        assert_eq!(d.pages(), &[p1, p2]);

        // Switching to a known page changes the active page.
        assert!(d.set_active_page(Some(p2)));
        assert_eq!(d.active_page(), Some(p2));
        // Re-setting the same page reports "no change".
        assert!(!d.set_active_page(Some(p2)));

        // An unknown id is ignored — a stale page can't blank the canvas.
        assert!(!d.set_active_page(Some(NodeId::new())));
        assert_eq!(d.active_page(), Some(p2));

        // None resets to "render all roots".
        assert!(d.set_active_page(None));
        assert_eq!(d.active_page(), None);
    }

    #[test]
    fn a_component_master_root_can_be_the_active_page() {
        let mut d = Doc::new();
        let page = add_root_group(&mut d, "Page 1");
        d.add_page(page);
        let master = add_root_group(&mut d, "Button");
        d.apply(Operation::DefineComponent {
            def: Box::new(crate::component::ComponentDef {
                id: crate::ComponentId::new(),
                root: master,
                name: "Button".into(),
                variant_of: None,
                props: Vec::new(),
                rev: 0,
                preview_rev: 0,
            }),
        })
        .unwrap();

        // Scoping the canvas to the master root is honored — component
        // editing renders, hit-tests, and parents into that subtree alone.
        assert!(d.is_component_root(master));
        assert!(d.set_active_page(Some(master)));
        assert_eq!(d.active_page(), Some(master));

        // A plain non-page, non-master node is still rejected.
        let loose = add_root_group(&mut d, "Loose");
        assert!(!d.set_active_page(Some(loose)));
        assert_eq!(d.active_page(), Some(master));
    }

    #[test]
    fn remove_page_drops_it_and_falls_back_active() {
        let mut d = Doc::new();
        let p1 = add_root_group(&mut d, "A");
        let p2 = add_root_group(&mut d, "B");
        let p3 = add_root_group(&mut d, "C");
        d.add_page(p1);
        d.add_page(p2);
        d.add_page(p3);
        assert_eq!(d.active_page(), Some(p1));

        // Removing a non-active middle page leaves active untouched, returns idx.
        assert_eq!(d.remove_page(p2), Some(1));
        assert_eq!(d.pages(), &[p1, p3]);
        assert_eq!(d.active_page(), Some(p1));

        // Removing the active page (slot 0) falls back to the page now at slot 0.
        assert_eq!(d.remove_page(p1), Some(0));
        assert_eq!(d.pages(), &[p3]);
        assert_eq!(d.active_page(), Some(p3));

        // Removing the last page leaves the registry empty and active None.
        assert_eq!(d.remove_page(p3), Some(0));
        assert!(d.pages().is_empty());
        assert_eq!(d.active_page(), None);

        // An unknown id is a no-op (None).
        assert_eq!(d.remove_page(NodeId::new()), None);
    }

    #[test]
    fn remove_active_last_page_falls_back_to_previous() {
        let mut d = Doc::new();
        let p1 = add_root_group(&mut d, "A");
        let p2 = add_root_group(&mut d, "B");
        d.add_page(p1);
        d.add_page(p2);
        d.set_active_page(Some(p2));
        // Removing the active *last* page falls back to the previous one.
        assert_eq!(d.remove_page(p2), Some(1));
        assert_eq!(d.pages(), &[p1]);
        assert_eq!(d.active_page(), Some(p1));
    }

    #[test]
    fn insert_page_at_inverts_remove() {
        let mut d = Doc::new();
        let p1 = add_root_group(&mut d, "A");
        let p2 = add_root_group(&mut d, "B");
        let p3 = add_root_group(&mut d, "C");
        d.add_page(p1);
        d.add_page(p2);
        d.add_page(p3);

        // Remove the middle page, then re-insert at its old slot to restore order.
        let idx = d.remove_page(p2).unwrap();
        assert_eq!(d.pages(), &[p1, p3]);
        d.insert_page_at(idx, p2);
        assert_eq!(d.pages(), &[p1, p2, p3]);

        // Inserting a duplicate is a no-op; out-of-range index clamps to the end.
        d.insert_page_at(0, p2);
        assert_eq!(d.pages(), &[p1, p2, p3]);
        let p4 = add_root_group(&mut d, "D");
        d.insert_page_at(99, p4);
        assert_eq!(d.pages(), &[p1, p2, p3, p4]);
    }

    #[test]
    fn pages_round_trip_through_json() {
        let mut d = Doc::new();
        let p1 = add_root_group(&mut d, "Page 1");
        let p2 = add_root_group(&mut d, "Page 2");
        d.add_page(p1);
        d.add_page(p2);
        d.set_active_page(Some(p2));

        let s = d.to_json_pretty().unwrap();
        let back = Doc::from_json_str(&s).unwrap();
        assert_eq!(back.pages(), &[p1, p2]);
        assert_eq!(back.active_page(), Some(p2));
    }

    #[test]
    fn populated_doc_round_trips_through_json() {
        let mut d = Doc::new();
        let n = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            5.0,
            5.0,
            20.0,
            20.0,
            Color::rgb(255, 100, 50),
        )));
        let id = n.id;
        d.apply(Operation::create_node(n)).unwrap();
        let s = d.to_json_pretty().unwrap();
        let back = Doc::from_json_str(&s).unwrap();
        assert!(back.scene.contains(id));
        // Rebuilt child index lets us see the root child.
        assert!(back.scene.roots().contains(&id));
    }

    #[test]
    fn clone_for_persist_keeps_content_and_drops_history_and_selection() {
        let mut d = Doc::new();
        let page = add_root_group(&mut d, "Page 1");
        d.add_page(page);
        let child = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            10.0,
            10.0,
            Color::BLACK,
        )));
        let child_id = child.id;
        d.apply(Operation::create_node(child)).unwrap();
        d.selection.replace_with(vec![child_id]);
        d.viewport.zoom = 2.5;
        assert!(d.history.can_undo());

        let persisted = d.clone_for_persist();
        assert_eq!(persisted.id, d.id);
        assert_eq!(persisted.pages(), d.pages());
        assert_eq!(persisted.active_page(), d.active_page());
        assert_eq!(persisted.viewport, d.viewport);
        assert_eq!(persisted.scene.len(), d.scene.len());
        assert!(persisted.scene.contains(child_id));
        assert!(persisted.selection.is_empty());
        assert!(!persisted.history.can_undo());
        assert!(!persisted.history.can_redo());

        // Everything the project writer persists serializes identically.
        let original = serde_json::to_value(&d).unwrap();
        let clone = serde_json::to_value(&persisted).unwrap();
        for key in [
            "metadata",
            "scene",
            "pages",
            "components",
            "variables",
            "motion",
        ] {
            assert_eq!(original.get(key), clone.get(key), "{key} differs");
        }
    }

    #[test]
    fn modified_at_updates_on_apply() {
        let mut d = Doc::new();
        let original = d.metadata.modified_at;
        // Sleep a beat so the second timestamp is strictly later.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let n = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            1.0,
            1.0,
            Color::BLACK,
        )));
        d.apply(Operation::create_node(n)).unwrap();
        assert!(d.metadata.modified_at > original);
    }

    #[test]
    fn doc_load_rejects_scene_with_dangling_parent_ref() {
        // Craft a doc JSON whose node references a non-existent parent.
        let bad = serde_json::json!({
            "id": "01000000000000000000000000",
            "schema_version": 1,
            "metadata": {"title": "x", "created_at": 0, "modified_at": 0},
            "scene": {
                "nodes": {
                    "01000000000000000000000001": {
                        "id": "01000000000000000000000001",
                        "parent": "01000000000000000000000099",
                        "index": 1.0,
                        "name": "Orphan",
                        "type": "group"
                    }
                }
            },
        });
        let res = Doc::from_json_str(&bad.to_string());
        assert!(matches!(res, Err(DocLoadError::InvalidScene(_))));
    }
}
