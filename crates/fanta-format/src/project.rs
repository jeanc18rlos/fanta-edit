//! The git-native project directory — spec 09 §A.2's granular on-disk tree.
//!
//! Where a `.fant` is one zip with one `doc.json` blob, a *project* is a plain
//! directory in which every design unit is its own file subtree:
//!
//! ```text
//! <project>/
//!   fanta.json                        # ProjectManifest (format tag, versions, ids)
//!   doc/                              # doc-level singletons (small, mergeable)
//!     metadata.json  variables.json  active_modes.json  motion.json  flow_start.json
//!   pages/<slug>/page.json            # { id, name?, order }
//!   pages/<slug>/page.fnx             # the page tree as one React/JSX source
//!   pages/<slug>/page.ids.json        # id/index sidecar for page.fnx
//!   pages/_loose/nodes/<id>.json      # orphan nodes (no page / component root)
//!   components/<slug>/def.json        # ComponentDef
//!   components/<slug>/master.fnx      # the master subtree as one source file
//!   components/<slug>/master.ids.json # id/index sidecar for master.fnx
//!   components/sets.json              # ComponentSet registry
//!   assets/<family>/<asset-id>.<ext>  # sniffed family folder + extension
//!   previews/  exports/               # derived; git-ignored
//!   .gitignore
//! ```
//!
//! Invariants (spec 09 §A.2 rules):
//!
//! - **Ids are truth, paths are projection.** Design directories are named by
//!   a slug of the design's name (layout v3; name collisions get `-2`, `-3`
//!   suffixes in id order); identity lives in the JSON headers (`page.json`'s
//!   `"id"`, `def.json`). Asset file names are still the ids' `Display` form
//!   (`a_<ULID>`). Readers take identity from the header and fall back to
//!   parsing v2's id-named directories; [`locate_page_source`] /
//!   [`locate_master_source`] / [`page_scope_of_source`] resolve between ids
//!   and source paths without callers knowing the slug rules.
//! - **A design = one directory.** Every scene node files under exactly one
//!   `pages/<id>/` or `components/<id>/` (orphans under `pages/_loose/`),
//!   chosen by walking its parent chain — see `write::classify`.
//! - **Presence state is not persisted.** `active_page`, `selection`,
//!   `viewport`, and `history` never reach disk; reads restore serde defaults.
//! - **Deterministic bytes.** Identical doc + assets project to a
//!   byte-identical tree: sorted iteration, pretty JSON + trailing newline,
//!   manifest timestamps sourced from the doc's own metadata.
//!
//! This module is the projection layer only — git plumbing and app wiring live
//! upstream (`fanta-app`), per spec 09 §A.1/§A.3.

#[cfg(feature = "native")]
mod check;
#[cfg(feature = "native")]
pub mod history;
mod component_dirs;
mod diagnostic;
mod layout;
mod media;
mod merge;
mod read;
mod refs_ctx;
// The editing session, the disk writer's transactional half, scaffolding and
// media import registry are filesystem machinery; the non-native build keeps
// only the pure read/emit core (spec 0008 R1).
#[cfg(feature = "native")]
pub mod session;
// `.fant` snapshots ride on the zip container, which stays native-only.
#[cfg(feature = "native")]
mod snapshot;
// Source edits persist through `tempfile`, the one non-native dependency.
#[cfg(feature = "native")]
mod source_edit;
mod tree_source;
mod web;
mod web_read;
mod write;

pub use fanta_fnx::canonicalize_legacy_source;
pub use layout::{ProjectManifest, slugify};
#[cfg(feature = "native")]
pub use layout::{ensure_project_editor_support, is_project_dir, scaffold_project_tree};
pub use media::{FormatCapabilities, asset_id_for_bytes};
#[cfg(feature = "native")]
pub(crate) use media::compute_asset_id;
#[cfg(feature = "native")]
pub use media::{MediaFormat, MediaRegistry, MediaRegistryError};
pub use merge::{
    ArtifactAddress, ArtifactMerge, DocMerge, JsonPathSegment, NodeMapEdition, PresenceValue,
    PropertyConflict, merge_artifact, merge_docs,
};
pub use read::ScopedDesign;
#[cfg(feature = "native")]
pub use read::{
    component_id_of_dir, locate_master_source, locate_page_source, page_id_of_dir,
    page_scope_of_source, read_project_tree, read_project_tree_with_warnings,
};
#[cfg(feature = "native")]
pub use check::{check_project, findings_json};
pub use diagnostic::{
    ASSET_DAMAGED, DESIGN_UNAVAILABLE, DIAGNOSTIC_CODES, FONT_SUBSTITUTED, LOAD_OMITTED_GEOMETRY,
    SourceDiagnostic, SourceSeverity};
#[cfg(feature = "native")]
pub use session::{
    ApplyReport, ArtifactDirty, ArtifactId, ArtifactMeta, ArtifactOpImpact, ArtifactRenderRevision,
    ArtifactRenderSnapshot, ArtifactSession, ClosePolicy, ConflictResolution, ContentHash,
    DependencyGraph, DocMutGuard, FsEvent, IncrementalDocApply, MergeReview, MotionIndex,
    MotionSource, ProposalApplied, ReviewConflict, ReviewResolution, SaveBlocked, SaveResult,
    ScopedDoc, SessionError, SessionEvent, SourceProposalOutcome,
    SourceRebuildReason, SourceSync, WorkspaceDirty, WorkspaceDiskSnapshot,
    WorkspaceIr, WorkspaceSession, WorkspaceSharedState, artifact_op_impact, hash_file_set,
    read_motion_dual, synthesize_workspace_fnx, write_artifact_files,
};
#[cfg(feature = "native")]
pub use snapshot::{export_fant_snapshot, import_fant_snapshot};
pub use read::read_project_files;
pub use web::{
    WebDesignReport, WebProjection, WebRaster, WebReport, WebRenderSource, css_blend_mode,
    css_color, emit_web_project_tree, number, web_project_files,
};
#[cfg(feature = "native")]
pub use web::write_web_project_tree;
#[cfg(feature = "native")]
pub use source_edit::{
    ProjectSourceEdit, apply_project_json_edit, apply_project_json_edit_with_diagnostics,
    apply_project_source_edit, apply_project_source_edit_with_diagnostics,
    validate_project_json_edit, validate_project_json_edit_with_diagnostics,
    validate_project_source_edit, validate_project_source_edit_with_diagnostics,
};
pub use write::{ProjectWriteCache, WriteReport, is_project_managed_path, is_web_storage_file};
#[cfg(feature = "native")]
pub use write::{
    ProjectUpgrade, projected_design_dirs, stage_new_project_tree, upgrade_project,
    write_project_tree, write_project_tree_checked,
    write_project_tree_with_warnings, write_project_tree_cached,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_id_for_bytes;
    use crate::error::FormatError;
    use std::path::PathBuf;
    use fanta_doc::{
        AnimationClip, AnimationClipId, AnimationTrack, AnimationTrackId, AssetId, CanvasNode,
        ComponentDef, ComponentId, Doc, Easing, GroupNode, History, Interpolation, Keyframe,
        KeyframeId, Mode, ModeId, MotionProperty, MotionTarget, NodeData, NodeId, ResolvedVarValue,
        Selection, TextPathAlignment, TextPathDirection, TextPathNode, TextPathSide, TextPathStart,
        VarValue, Variable, VariableCollection, VariableCollectionId, VariableId, VariableType,
        Viewport,
    };
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;
    use tempfile::tempdir;

    #[test]
    #[ignore = "diagnostic: use an isolated FANTA_PERF_PROJECT copy with a .codex-performance-fixture marker"]
    fn spectrum_project_performance() -> anyhow::Result<()> {
        use anyhow::Context as _;
        use std::time::Instant;

        let project = std::path::PathBuf::from(
            std::env::var("FANTA_PERF_PROJECT").context("FANTA_PERF_PROJECT is required")?,
        );
        anyhow::ensure!(
            project.join(".codex-performance-fixture").is_file(),
            "performance saves require a marked project copy"
        );
        let combined = std::env::var_os("FANTA_PERF_COMBINED").is_some();
        let (mut document, assets, mut workspace, load_seconds, index_seconds) = if combined {
            let started = Instant::now();
            let (document, assets, workspace) = WorkspaceSession::open_project_document(&project)?;
            (
                document,
                assets,
                workspace,
                started.elapsed().as_secs_f64(),
                0.0,
            )
        } else {
            let started = Instant::now();
            let (document, assets) = read_project_tree(&project)?;
            let load_seconds = started.elapsed().as_secs_f64();
            let started = Instant::now();
            let workspace = WorkspaceSession::open(&project)?;
            (
                document,
                assets,
                workspace,
                load_seconds,
                started.elapsed().as_secs_f64(),
            )
        };
        let page_header: Value =
            serde_json::from_slice(&std::fs::read(project.join("pages/wireframes/page.json"))?)?;
        let page = page_header
            .get("id")
            .and_then(Value::as_str)
            .context("Wireframes page identity")?
            .parse::<NodeId>()?;
        anyhow::ensure!(
            document.pages().contains(&page),
            "Wireframes page is registered"
        );
        let started = Instant::now();
        let render_scene = document.render_scene_for(page);
        let render_scene_seconds = started.elapsed().as_secs_f64();
        let render_scene_nodes = render_scene.as_ref().map(fanta_doc::Scene::len);
        drop(render_scene);
        let component_roots: BTreeSet<_> = document
            .components
            .defs
            .values()
            .map(|definition| definition.root)
            .collect();
        let node = document
            .scene
            .children_of(Some(page))
            .iter()
            .copied()
            .find(|node| !component_roots.contains(node))
            .context("an ordinary page-owned child is required")?;
        let original_name = document
            .scene
            .get(node)
            .context("benchmark layer")?
            .name
            .clone();
        let mut original_document = document.clone_for_persist();
        let mut asset_preconditions = BTreeMap::new();
        let mut found_assets = BTreeSet::new();
        for family in std::fs::read_dir(project.join("assets"))? {
            let family = family?;
            if !family.file_type()?.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(family.path())? {
                use sha2::Digest as _;
                let file = file?;
                let path = file.path();
                let Some(id) = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.parse::<AssetId>().ok())
                else {
                    continue;
                };
                let bytes = assets.get(&id).context("known benchmark asset")?;
                anyhow::ensure!(found_assets.insert(id), "duplicate benchmark asset");
                asset_preconditions.insert(
                    path.strip_prefix(&project)?.to_path_buf(),
                    Some(sha2::Sha256::digest(bytes).into()),
                );
            }
        }
        anyhow::ensure!(
            found_assets.len() == assets.len(),
            "all benchmark assets are guarded"
        );
        let artifact = ArtifactId::Page(page);
        let mut cache = ProjectWriteCache::default();
        let mut measurements = Vec::new();
        let mut previous_name = original_name.clone();
        for name in [
            "Codex first performance probe",
            "Codex second performance probe",
            &original_name,
        ] {
            let baseline = document.clone_for_persist();
            document.apply(fanta_doc::Operation::SetName {
                id: node,
                old: previous_name,
                new: name.to_owned(),
            })?;
            previous_name = name.to_owned();
            let started = Instant::now();
            let mut phases = serde_json::Map::new();
            let phase = Instant::now();
            let incremental = workspace.try_save_document_artifacts(
                &document,
                &baseline,
                &BTreeSet::from([artifact.clone()]),
                &asset_preconditions,
            )?;
            phases.insert(
                "incremental".into(),
                serde_json::json!(phase.elapsed().as_secs_f64()),
            );
            let incremental_used = incremental.is_some();
            let report = if let Some(report) = incremental {
                report
            } else {
                let phase = Instant::now();
                workspace.open_artifact(artifact.clone())?;
                phases.insert(
                    "open".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                let phase = Instant::now();
                workspace.adopt_document_shared(&document);
                workspace.adopt_document_artifacts(&document, [&artifact])?;
                phases.insert(
                    "adopt".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                let phase = Instant::now();
                let sources = workspace.validated_source_overrides_for_document(&document)?;
                phases.insert(
                    "sources".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                let phase = Instant::now();
                let mut preconditions = workspace.source_write_preconditions(&document)?;
                preconditions.extend(asset_preconditions.clone());
                phases.insert(
                    "preconditions".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                let phase = Instant::now();
                let report = write_project_tree_checked(
                    &project,
                    &document,
                    &assets,
                    &mut cache,
                    &sources,
                    &preconditions,
                )?;
                phases.insert(
                    "write".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                let phase = Instant::now();
                let asset_index_hash = report
                    .written_hashes
                    .get(Path::new("assets/index.json"))
                    .copied()
                    .or_else(|| workspace.asset_index_disk_hash())
                    .context("asset index hash")?;
                workspace.accept_written_sources(
                    &document,
                    asset_index_hash,
                    &sources,
                    &report.written_hashes,
                )?;
                phases.insert(
                    "accept".into(),
                    serde_json::json!(phase.elapsed().as_secs_f64()),
                );
                report
            };
            measurements.push(serde_json::json!({
                "total_seconds": started.elapsed().as_secs_f64(),
                "phases": phases, "written_files": report.written.len(), "incremental_used": incremental_used,
                "node_count_unchanged": document.scene.len() == baseline.scene.len(),
            }));
        }
        let (reloaded, reloaded_assets) = read_project_tree(&project)?;
        let saved_document = document.clone_for_persist();
        anyhow::ensure!(
            serde_json::to_value(&reloaded)? == serde_json::to_value(&saved_document)?,
            "reloaded document must match the saved snapshot"
        );
        original_document.metadata.modified_at = saved_document.metadata.modified_at;
        anyhow::ensure!(
            serde_json::to_value(&saved_document)? == serde_json::to_value(&original_document)?,
            "benchmark must restore the original persisted content"
        );
        assert_eq!(reloaded_assets, assets);
        let result = serde_json::json!({
            "nodes": document.scene.len(), "components": document.components.defs.len(),
            "pages": document.pages().len(), "load_seconds": load_seconds,
            "index_seconds": index_seconds, "saves": measurements,
            "load_mode": if combined { "combined" } else { "separate" },
            "render_scene_seconds": render_scene_seconds,
            "render_scene_nodes": render_scene_nodes,
        });
        if let Ok(output) = std::env::var("FANTA_PERF_OUTPUT") {
            std::fs::write(output, serde_json::to_vec_pretty(&result)?)?;
        }
        eprintln!("{result}");
        Ok(())
    }

    // ---- fixtures ----------------------------------------------------------

    fn group(parent: Option<NodeId>, name: &str) -> CanvasNode {
        let mut n = CanvasNode::new(NodeData::Group(GroupNode::default()));
        n.parent = parent;
        n.name = name.to_owned();
        n
    }

    fn add_motion_fixture(doc: &mut Doc, node: NodeId) {
        let clip_id = AnimationClipId::new();
        let track_id = AnimationTrackId::new();
        let target = MotionTarget::new(node, MotionProperty::PositionX);
        let mut track = AnimationTrack::new(track_id, target);

        let first_id = KeyframeId::new();
        track.keyframes.insert(
            first_id,
            Keyframe {
                id: first_id,
                time_ms: 0,
                value: ResolvedVarValue::Float { value: 0.0 },
                interpolation: Interpolation::Linear,
                easing: Easing::CubicBezier {
                    x1: 0.25,
                    y1: 0.1,
                    x2: 0.25,
                    y2: 1.0,
                },
            },
        );
        let second_id = KeyframeId::new();
        track.keyframes.insert(
            second_id,
            Keyframe {
                id: second_id,
                time_ms: 500,
                value: ResolvedVarValue::Float { value: 50.0 },
                interpolation: Interpolation::Hold,
                easing: Easing::Linear,
            },
        );
        let third_id = KeyframeId::new();
        track.keyframes.insert(
            third_id,
            Keyframe {
                id: third_id,
                time_ms: 1_000,
                value: ResolvedVarValue::Float { value: 100.0 },
                interpolation: Interpolation::Linear,
                easing: Easing::EaseOut,
            },
        );

        let mut clip = AnimationClip::new(clip_id, "Entrance", 1_000);
        clip.tracks.insert(track_id, track);
        doc.motion.clips.insert(clip_id, clip);
    }

    struct Fixture {
        doc: Doc,
        page1: NodeId,
        page2: NodeId,
        frame: NodeId,
        inner: NodeId,
        comp_page: NodeId,
        comp_root: NodeId,
        comp_child: NodeId,
        comp_id: ComponentId,
        orphan: NodeId,
        orphan_child: NodeId,
    }

    /// Two real pages, nested groups, a component master under a hidden
    /// Components page, variables/modes/flow_start, an orphan subtree, and
    /// presence state (active page, selection, viewport) that must NOT persist.
    fn fixture() -> Fixture {
        let mut doc = Doc::new();
        doc.metadata.title = "Project Fixture".into();
        doc.metadata.created_at = 1_700_000_000;
        doc.metadata.modified_at = 1_700_000_001;

        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let page1 = insert(group(None, "Page 1"));
        let frame = insert(group(Some(page1), "Hero"));
        let inner = insert(group(Some(frame), "Hero / Inner"));
        let page2 = insert(group(None, "Page 2"));
        let comp_page = insert(group(None, "Components"));
        let comp_root = insert(group(Some(comp_page), "Button"));
        let comp_child = insert(group(Some(comp_root), "Button / Label"));
        let orphan = insert(group(None, "Orphan"));
        let orphan_child = insert(group(Some(orphan), "Orphan / Child"));

        doc.add_page(page1);
        doc.add_page(page2);
        doc.add_page(comp_page);

        let comp_id = ComponentId::new();
        doc.components
            .defs
            .insert(comp_id, ComponentDef::new(comp_id, comp_root, "Button"));

        let coll = VariableCollectionId::new();
        let mode = ModeId::new();
        let var = VariableId::new();
        doc.variables.collections.insert(
            coll,
            VariableCollection {
                id: coll,
                name: "Theme".into(),
                modes: vec![Mode {
                    id: mode,
                    name: "Light".into(),
                }],
                default_mode: mode,
                variable_order: Vec::new(),
            },
        );
        doc.variables.variables.insert(
            var,
            Variable {
                id: var,
                collection: coll,
                name: "radius".into(),
                ty: VariableType::Float,
                values_by_mode: BTreeMap::from([(mode, VarValue::Float { value: 8.0 })]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );
        doc.active_modes.insert(coll, mode);
        doc.flow_start = Some(page1);

        // Presence state — written by the editor, dropped by the projection.
        doc.set_active_page(Some(page2));
        doc.selection.select_only(frame);
        doc.viewport = Viewport {
            center: [10.0, 20.0],
            zoom: 2.0,
        };

        Fixture {
            doc,
            page1,
            page2,
            frame,
            inner,
            comp_page,
            comp_root,
            comp_child,
            comp_id,
            orphan,
            orphan_child,
        }
    }

    /// Assets covering five sniffed families. Returns (map, expected
    /// `(id, family, ext)` table).
    #[allow(clippy::type_complexity)]
    fn fixture_assets() -> (
        BTreeMap<AssetId, Vec<u8>>,
        Vec<(AssetId, &'static str, &'static str)>,
    ) {
        let blobs: Vec<(&[u8], &str, &str)> = vec![
            (b"\x89PNG\r\n\x1a\nfixture-image", "images", "png"),
            (b"ID3\x03\x00fixture-audio", "audio", "mp3"),
            (b"glTF\x02\x00\x00\x00fixture-model", "models", "glb"),
            (b"<svg xmlns='x'>fixture</svg>", "svg", "svg"),
            (b"fixture: no magic at all", "other", "bin"),
        ];
        let mut map = BTreeMap::new();
        let mut expected = Vec::new();
        for (bytes, family, ext) in blobs {
            let id = asset_id_for_bytes(bytes);
            map.insert(id, bytes.to_vec());
            expected.push((id, family, ext));
        }
        (map, expected)
    }

    /// The persisted projection of a doc: its JSON with the four
    /// presence-state fields removed.
    fn persisted(doc: &Doc) -> Value {
        let mut v = serde_json::to_value(doc).unwrap();
        if let Value::Object(map) = &mut v {
            for key in ["selection", "history", "viewport", "active_page"] {
                map.remove(key);
            }
        }
        v
    }

    /// Every file in `root`, keyed by `/`-joined relative path. Directories
    /// appear too (with a trailing `/`) so empty dirs count in comparisons.
    fn tree_snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                if path.is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    walk(root, &path, out);
                } else {
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    /// The bare-ULID serde form of a node id (the form `.ids` sidecars store).
    fn bare(id: NodeId) -> String {
        serde_json::to_value(id)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The bare-ULID serde form of a component id (the form `def.json` stores).
    fn bare_component(id: ComponentId) -> String {
        serde_json::to_value(id)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Deserialize a `.ids` sidecar JSON file.
    fn read_sidecar(path: &Path) -> fanta_fnx::FnxSidecar {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    /// Copy the regular files directly inside `src` into `dst` (design dirs
    /// are flat: header + source + sidecar).
    fn copy_design_dir(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                fs::copy(&path, dst.join(path.file_name().unwrap())).unwrap();
            }
        }
    }

    /// Backdate every file in `dir` by an hour — a crash leftover predates
    /// the save that superseded it.
    fn backdate_design_dir(dir: &Path) {
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(past)
                    .unwrap();
            }
        }
    }

    // ---- tests -------------------------------------------------------------

    #[test]
    fn write_files_page_roots_and_nodes_under_their_page() {
        // Page roots serialize as node files of their own page, alongside
        // their nested descendants. v3: the directory name is the page name's
        // slug and the page's id lives in page.json.
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let p = dir.path();
        assert!(p.join("pages/page-1/page.json").is_file());
        let header: Value =
            serde_json::from_str(&fs::read_to_string(p.join("pages/page-1/page.json")).unwrap())
                .unwrap();
        assert_eq!(
            header.get("id").and_then(Value::as_str),
            Some(f.page1.to_string().as_str()),
            "page.json carries the page id"
        );
        // v2: one readable source + id sidecar per page (not nodes/*.json).
        assert!(
            p.join("pages/page-1/page.fnx").is_file(),
            "page source file"
        );
        assert!(
            p.join("pages/page-1/page.ids.json").is_file(),
            "page id sidecar"
        );
        assert!(p.join("pages/page-2/page.fnx").is_file());
        assert!(
            !p.join("pages/page-1/nodes").exists(),
            "v1 nodes/ dir must not be written"
        );
        // The page root + its descendants are all captured in the one source.
        let sc = read_sidecar(&p.join("pages/page-1/page.ids.json"));
        for node in [f.page1, f.frame, f.inner] {
            assert!(
                sc.ids.iter().any(|e| e.id == bare(node)),
                "page1 sidecar missing a node"
            );
        }
    }

    #[test]
    fn write_files_component_subtrees_and_components_page_root() {
        // Component subtrees file under components/ even though they sit
        // beneath the (hidden) Components page; the Components page root
        // itself stays a page node.
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let p = dir.path();
        // v3: the component dir is the def name's slug; def.json's id is the
        // identity of record.
        assert!(p.join("components/button/def.json").is_file());
        let def: Value = serde_json::from_str(
            &fs::read_to_string(p.join("components/button/def.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            def.get("id").and_then(Value::as_str),
            Some(bare_component(f.comp_id).as_str()),
            "def.json carries the component id"
        );
        // v2: the master subtree is one readable source + id sidecar.
        assert!(
            p.join("components/button/master.fnx").is_file(),
            "component source file"
        );
        let sc = read_sidecar(&p.join("components/button/master.ids.json"));
        for node in [f.comp_root, f.comp_child] {
            assert!(
                sc.ids.iter().any(|e| e.id == bare(node)),
                "component sidecar missing a node"
            );
        }
        assert!(
            !p.join("components/sets.json").exists(),
            "v5 keeps each variant set's definition in its own folder"
        );
        // The components page root is page-owned → its own page source.
        assert!(
            p.join("pages/components/page.fnx").is_file(),
            "components page root is page-owned"
        );
        let page_header: Value = serde_json::from_str(
            &fs::read_to_string(p.join("pages/components/page.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            page_header.get("id").and_then(Value::as_str),
            Some(f.comp_page.to_string().as_str())
        );
    }

    #[test]
    fn write_files_assets_under_sniffed_family_folders() {
        let f = fixture();
        let (assets, expected_paths) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let p = dir.path();
        for (id, family, ext) in &expected_paths {
            let path = p.join(format!("assets/{family}/{id}.{ext}"));
            assert!(path.is_file(), "missing {}", path.display());
        }
    }

    #[test]
    fn unplaced_project_asset_keeps_its_name_and_bytes() {
        let directory = tempfile::tempdir().expect("project directory");
        let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\"><path d=\"M0 0h8v8z\"/></svg>".to_vec();
        let asset = crate::asset_id_for_bytes(&bytes);
        let mut doc = fanta_doc::Doc::new();
        doc.asset_library.insert(
            asset,
            fanta_doc::ProjectAsset {
                name: "Compass mark".into(),
                kind: fanta_doc::ProjectAssetKind::Svg,
                path: None,
            },
        );
        let assets = BTreeMap::from([(asset, bytes.clone())]);
        write_project_tree(directory.path(), &doc, &assets).expect("write project");
        let (reloaded, reloaded_assets) =
            read_project_tree(directory.path()).expect("reopen project");
        assert_eq!(reloaded.asset_library, doc.asset_library);
        assert_eq!(reloaded_assets.get(&asset), Some(&bytes));
    }

    #[test]
    fn round_trip_preserves_persisted_projection_and_assets() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let (doc2, assets2) = read_project_tree(dir.path()).unwrap();
        assert_eq!(persisted(&doc2), persisted(&f.doc));
        assert_eq!(assets2, assets);
        assert_eq!(doc2.pages(), f.doc.pages(), "page order survives");
    }

    /// A3 (spec 0007 T2): write → load → write over web storage is
    /// byte-identical, and the loaded document property-equals the written
    /// one, on a fixture covering every `NodeData` kind (R5, R6).
    #[test]
    fn web_round_trip_is_byte_identical_over_every_node_kind() {
        use fanta_doc::{
            AiArtifactNode, AudioNode, BitmapNode, BooleanNode, Bounds, Camera3d, Color, EmbedNode,
            GenerationStatus, ImageFitMode, InstanceNode, Model3dNode, NodeGraph, NodeGraphNode,
            PathData, TextNode, TextPathNode, Transform2D, VectorNode, VideoNode,
        };

        let mut doc = Doc::new();
        doc.metadata.title = "Every Kind".into();
        doc.metadata.created_at = 1_700_000_000;
        doc.metadata.modified_at = 1_700_000_001;
        let (assets, _) = fixture_assets();
        let image = *assets.keys().next().expect("fixture asset");

        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let page = insert(group(None, "Everything"));
        let comp_page = insert(group(None, "Components"));
        let comp_root = insert(group(Some(comp_page), "Button"));
        insert(group(Some(comp_root), "Button / Label"));
        let comp_id = ComponentId::new();

        let mut place = |data: NodeData, name: &str, x: f64| -> NodeId {
            let mut node = CanvasNode::new(data);
            node.name = name.into();
            node.parent = Some(page);
            node.transform = Transform2D::translation(x, 0.0);
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        place(
            NodeData::Vector(VectorNode::rect_solid(0.0, 0.0, 10.0, 10.0, Color::WHITE)),
            "Shape",
            0.0,
        );
        place(NodeData::Text(TextNode::new("Hello", 100.0, 20.0)), "Text", 20.0);
        place(
            NodeData::TextPath(TextPathNode::new(
                PathData::rect(0.0, 0.0, 100.0, 20.0),
                "Curve",
            )),
            "Text on Path",
            40.0,
        );
        place(
            NodeData::Bitmap(BitmapNode {
                asset: image,
                natural_size: [1, 1],
                local_size: [10.0, 10.0],
                crop: None,
                fit: ImageFitMode::Fill,
                tint: None,
            }),
            "Image",
            60.0,
        );
        place(
            NodeData::Video(VideoNode {
                asset: image,
                natural_size: [1, 1],
                local_size: [10.0, 10.0],
                time_range_us: [0, 1_000_000],
                speed: 1.0,
                muted: false,
                volume: 1.0,
                poster_frame_us: None,
                poster: None,
                fit: ImageFitMode::Fill,
            }),
            "Video",
            80.0,
        );
        place(
            NodeData::Audio(AudioNode {
                asset: image,
                local_size: [10.0, 4.0],
                time_range_us: [0, 1_000_000],
                volume: 1.0,
                muted: false,
                waveform_color: Color::default(),
            }),
            "Audio",
            100.0,
        );
        place(
            NodeData::NodeGraph(NodeGraphNode {
                local_size: [10.0, 10.0],
                graph: NodeGraph::default(),
                preview: None,
            }),
            "Node Graph",
            120.0,
        );
        place(
            NodeData::Model3d(Model3dNode {
                asset: image,
                local_size: [10.0, 10.0],
                camera: Camera3d::default(),
                overrides: serde_json::Value::Null,
            }),
            "3D",
            140.0,
        );
        place(
            NodeData::AiArtifact(AiArtifactNode {
                local_size: [10.0, 10.0],
                prompt: "a cat".into(),
                model: "gen-1".into(),
                params: serde_json::Value::Null,
                inputs: Vec::new(),
                lineage_parent: None,
                output: None,
                status: GenerationStatus::Pending,
                seed: None,
            }),
            "AI",
            160.0,
        );
        place(
            NodeData::Instance(InstanceNode {
                component: comp_id,
                overrides: Vec::new(),
                prop_values: BTreeMap::new(),
                derived: Vec::new(),
                local_size: [10.0, 10.0],
            }),
            "Instance",
            180.0,
        );
        let boolean = place(
            NodeData::Boolean(BooleanNode::default()),
            "Boolean",
            200.0,
        );
        place(
            NodeData::Embed(EmbedNode {
                local_size: [10.0, 10.0],
                kind: "iframe".into(),
                payload: serde_json::Value::Null,
            }),
            "Embed",
            220.0,
        );
        let mut operand = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            5.0,
            5.0,
            Color::BLACK,
        )));
        operand.name = "Operand".into();
        operand.parent = Some(boolean);
        doc.scene.insert(operand).unwrap();

        doc.add_page(page);
        doc.add_page(comp_page);
        doc.components
            .defs
            .insert(comp_id, ComponentDef::new(comp_id, comp_root, "Button"));

        // The format layer has no renderer; stand in for fanta-headless's
        // exporter with fixed bytes and a fixed outline.
        struct FixtureRender {
            bounds: BTreeMap<NodeId, Bounds>,
        }
        impl WebRenderSource for FixtureRender {
            fn design_bounds(&self, root: NodeId) -> Option<Bounds> {
                self.bounds.get(&root).copied()
            }
            fn raster(&self, _node: NodeId) -> Option<WebRaster> {
                Some(WebRaster {
                    bytes: b"\x89PNG\r\n\x1a\nfixture-raster".to_vec(),
                    bounds: Bounds {
                        min_x: 0.0,
                        min_y: 0.0,
                        max_x: 10.0,
                        max_y: 10.0,
                    },
                })
            }
            fn outline(&self, _node: NodeId) -> Option<fanta_doc::PathData> {
                Some(fanta_doc::PathData::rect(0.0, 0.0, 5.0, 5.0))
            }
        }
        let design_bounds = Bounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 240.0,
            max_y: 40.0,
        };
        let render = FixtureRender {
            bounds: BTreeMap::from([(page, design_bounds), (comp_root, design_bounds)]),
        };
        let write = |dir: &Path, doc: &Doc| {
            write_web_project_tree(dir, doc, &assets, Some(&render), &[]).expect("write");
        };
        let dir = tempdir().unwrap();
        write(dir.path(), &doc);
        assert!(
            !tree_snapshot(dir.path())
                .keys()
                .any(|path| path.ends_with(".fnx") || path.ends_with(".fss")),
            "web storage must not write FNX sources"
        );
        // Spec 0009 A1: a freshly written project of every node kind has
        // nothing for the checker to report.
        assert_eq!(check_project(dir.path()).expect("check"), Vec::new());

        let (loaded, loaded_assets) = read_project_tree(dir.path()).expect("read");
        assert_eq!(persisted(&loaded), persisted(&doc), "R6 property equality");
        assert_eq!(loaded_assets, assets);
        assert_eq!(loaded.pages(), doc.pages(), "page order survives");

        let second = tempdir().unwrap();
        write(second.path(), &loaded);
        assert_eq!(
            tree_snapshot(second.path()),
            tree_snapshot(dir.path()),
            "A3 byte identity across write → load → write"
        );
    }

    /// A4 and A6 (spec 0007 T3, R7/R8): hand edits inside the emitted dialect
    /// — a fill in `design.css`, a width in the page SVG, text content, a
    /// `var()` swapped for a literal and back, auto-layout intent — survive
    /// load, win over the `nodes.json` records, and the next save keeps them.
    /// What the loader cannot keep is reported, never silently dropped.
    #[test]
    fn web_hand_edits_win_over_the_records() {
        use fanta_doc::{AutoLayout, Color, PathData, TextNode, Transform2D, VectorNode};

        let mut doc = Doc::new();
        doc.metadata.title = "Hand Edits".into();
        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let page = insert(group(None, "Home"));
        let mut stack = group(Some(page), "Stack");
        if let NodeData::Group(frame) = &mut stack.data {
            frame.local_size = Some([100.0, 100.0]);
            frame.auto_layout = Some(
                serde_json::from_value::<AutoLayout>(serde_json::json!({
                    "mode": "vertical",
                    "spacing": 10.0,
                }))
                .expect("auto layout"),
            );
        }
        let stack_id = stack.id;
        insert(stack);
        let collection_id = VariableCollectionId::new();
        let variable_id = VariableId::new();
        let mut place = |data: NodeData, name: &str, parent: NodeId, x: f64| -> NodeId {
            let mut node = CanvasNode::new(data);
            node.name = name.into();
            node.parent = Some(parent);
            node.transform = Transform2D::translation(x, 0.0);
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let card = place(
            NodeData::Vector(VectorNode::rect_solid(0.0, 0.0, 120.0, 80.0, Color::WHITE)),
            "Card",
            page,
            0.0,
        );
        let panel = place(
            NodeData::Vector(VectorNode::rect_solid(
                0.0,
                0.0,
                64.0,
                32.0,
                Color::from_hex("#123456").unwrap(),
            )),
            "Panel",
            page,
            140.0,
        );
        let label = place(
            NodeData::Text(TextNode::new("Hello", 100.0, 20.0)),
            "Label",
            page,
            220.0,
        );
        let child_a = place(
            NodeData::Vector(VectorNode::rect_solid(0.0, 0.0, 10.0, 10.0, Color::BLACK)),
            "A",
            stack_id,
            0.0,
        );
        doc.scene
            .get_mut(card)
            .unwrap()
            .bindings
            .insert(fanta_doc::BoundProp::FillColor { index: 0 }, variable_id);
        doc.add_page(page);
        let mode = ModeId::new();
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Theme".into(),
                modes: vec![Mode {
                    id: mode,
                    name: "Light".into(),
                }],
                default_mode: mode,
                variable_order: Vec::new(),
            },
        );
        doc.variables.variables.insert(
            variable_id,
            Variable {
                id: variable_id,
                collection: collection_id,
                name: "Surface".into(),
                ty: VariableType::Color,
                values_by_mode: BTreeMap::from([(
                    mode,
                    VarValue::Color {
                        value: Color::WHITE,
                    },
                )]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );

        let dir = tempdir().unwrap();
        let assets = BTreeMap::new();
        write_web_project_tree(dir.path(), &doc, &assets, None, &[]).unwrap();

        // A pristine projection loads with nothing to report.
        let (_, _, warnings) = read_project_tree_with_warnings(dir.path()).unwrap();
        assert_eq!(warnings, Vec::<crate::SourceDiagnostic>::new());

        // Hand edits: unbind the card's fill to a literal, bind the panel's
        // literal to the token, widen the gap, plus one unknown declaration.
        let css_path = dir.path().join("pages/home/page.css");
        let css = fs::read_to_string(&css_path).unwrap();
        assert!(css.contains("fill: var(--theme-surface, #FFFFFF);"), "{css}");
        let css = css
            .replace(
                "fill: var(--theme-surface, #FFFFFF);",
                "fill: #FF0000;",
            )
            .replace(
                "fill: #123456;",
                "fill: var(--theme-surface, #123456);",
            )
            .replace("--fanta-gap: 10;", "--fanta-gap: 24;");
        fs::write(&css_path, css).unwrap();
        // A project-wide rule hand-added to the root design.css (after the
        // generated @import lines) applies on load too.
        let root_css_path = dir.path().join("design.css");
        let root_css = fs::read_to_string(&root_css_path).unwrap();
        assert!(root_css.contains("@import url(\"pages/home/page.css\");"), "{root_css}");
        let root_css = format!("{root_css}\n#{card} {{ zzz-unknown: 1; }}\n");
        fs::write(&root_css_path, root_css).unwrap();
        let svg_path = dir.path().join("pages/home/page.svg");
        let svg = fs::read_to_string(&svg_path).unwrap();
        assert!(svg.contains("width=\"120\""), "{svg}");
        let svg = svg
            .replace("width=\"120\"", "width=\"200\"")
            .replace(">Hello<", ">Edited<");
        fs::write(&svg_path, svg).unwrap();

        let (loaded, _, warnings) = read_project_tree_with_warnings(dir.path()).unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        // Spec 0009 R2: the finding is a record a tool can act on, not a sentence.
        let finding = &warnings[0];
        assert!(finding.message.contains("zzz-unknown"), "{warnings:?}");
        assert_eq!(finding.code, "edit.not_kept");
        assert_eq!(finding.node_id.as_deref(), Some(card.to_string().as_str()));
        assert_eq!(finding.file.as_deref(), Some("pages/home/page.svg"));
        let svg = fs::read_to_string(&svg_path).unwrap();
        let id_offset = svg.find(&format!("id=\"{card}\"")).unwrap();
        let expected_line = u32::try_from(svg[..id_offset].matches('\n').count() + 1).unwrap();
        assert_eq!(finding.line, Some(expected_line));
        assert!(finding.column.is_some());
        let loaded_card = loaded.scene.get(card).unwrap();
        assert!(loaded_card.bindings.is_empty(), "literal fill unbinds");
        let NodeData::Vector(vector) = &loaded_card.data else {
            panic!("card stays a vector");
        };
        assert_eq!(
            vector.fills.first(),
            Some(&fanta_doc::Fill::Solid {
                color: Color::from_hex("#FF0000").unwrap(),
                blend: fanta_doc::BlendMode::Normal,
            })
        );
        assert_eq!(
            vector.path.to_svg_d(),
            PathData::rect(0.0, 0.0, 200.0, 80.0).to_svg_d(),
            "the SVG width wins over the record"
        );
        let loaded_panel = loaded.scene.get(panel).unwrap();
        assert_eq!(
            loaded_panel
                .bindings
                .get(&fanta_doc::BoundProp::FillColor { index: 0 }),
            Some(&variable_id),
            "a var() swap binds the fill"
        );
        let NodeData::Text(text) = &loaded.scene.get(label).unwrap().data else {
            panic!("label stays text");
        };
        assert_eq!(text.content, "Edited");
        let NodeData::Group(frame) = &loaded.scene.get(stack_id).unwrap().data else {
            panic!("stack stays a frame");
        };
        assert_eq!(frame.auto_layout.as_ref().unwrap().spacing, 24.0);
        assert!(
            loaded.pending_layout.contains(&stack_id)
                && loaded.pending_layout.contains(&child_a),
            "changed intent re-solves the derived geometry (R8): {:?}",
            loaded.pending_layout
        );

        // The next save canonicalizes and keeps every edit (A4).
        write_web_project_tree(dir.path(), &loaded, &assets, None, &[]).unwrap();
        let css = fs::read_to_string(&css_path).unwrap();
        assert!(css.contains("fill: #FF0000;"), "{css}");
        // The canonical fallback literal is the token's resolved value.
        assert!(css.contains("fill: var(--theme-surface, #FFFFFF);"), "{css}");
        assert!(css.contains("--fanta-gap: 24;"), "{css}");
        assert!(!css.contains("zzz-unknown"), "unknown declarations canonicalize away");
        let svg = fs::read_to_string(&svg_path).unwrap();
        assert!(svg.contains("width=\"200\""), "{svg}");
        assert!(svg.contains(">Edited<"), "{svg}");
    }

    /// The SVG draws a bound text or clip size resolved; the load keeps the
    /// record's own value and the binding (spec 0015, design Risks).
    #[test]
    fn web_reader_keeps_bound_values_of_their_records() {
        use fanta_doc::{BoundProp, Color, Fill, TextNode};

        let mut doc = Doc::new();
        let page = doc.scene.insert(group(None, "Home")).unwrap();
        doc.add_page(page);
        let mut label = CanvasNode::new(NodeData::Text(TextNode::new("", 100.0, 20.0)));
        label.name = "Label".into();
        label.parent = Some(page);
        let label = doc.scene.insert(label).unwrap();
        let mut card = group(Some(page), "Card");
        if let NodeData::Group(frame) = &mut card.data {
            frame.clip_size = Some([100.0, 50.0]);
            frame.background = Some(Fill::Solid {
                color: Color::WHITE,
                blend: fanta_doc::BlendMode::Normal,
            });
        }
        let card = doc.scene.insert(card).unwrap();

        let collection_id = VariableCollectionId::new();
        let mode = ModeId::new();
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Copy".into(),
                modes: vec![Mode {
                    id: mode,
                    name: "Default".into(),
                }],
                default_mode: mode,
                variable_order: Vec::new(),
            },
        );
        let mut variable = |name: &str, ty: VariableType, value: VarValue| {
            let id = VariableId::new();
            doc.variables.variables.insert(
                id,
                Variable {
                    id,
                    collection: collection_id,
                    name: name.into(),
                    ty,
                    values_by_mode: BTreeMap::from([(mode, value)]),
                    scopes: Vec::new(),
                    options: Vec::new(),
                },
            );
            id
        };
        let text = variable(
            "Cta",
            VariableType::String,
            VarValue::String {
                value: "Sign in".into(),
            },
        );
        let width = variable("Width", VariableType::Float, VarValue::Float { value: 200.0 });
        doc.scene
            .get_mut(label)
            .unwrap()
            .bindings
            .insert(BoundProp::TextContent, text);
        doc.scene
            .get_mut(card)
            .unwrap()
            .bindings
            .insert(BoundProp::ClipWidth, width);

        let dir = tempdir().unwrap();
        let assets = BTreeMap::new();
        write_web_project_tree(dir.path(), &doc, &assets, None, &[]).unwrap();
        let svg = fs::read_to_string(dir.path().join("pages/home/page.svg")).unwrap();
        assert!(svg.contains(">Sign in<"), "the SVG shows the bound value: {svg}");
        assert!(svg.contains("width=\"200\""), "{svg}");

        let (loaded, _, warnings) = read_project_tree_with_warnings(dir.path()).unwrap();
        assert_eq!(warnings, Vec::<crate::SourceDiagnostic>::new());
        let loaded_label = loaded.scene.get(label).unwrap();
        let NodeData::Text(text_node) = &loaded_label.data else {
            panic!("label stays text");
        };
        assert_eq!(text_node.content, "");
        assert_eq!(loaded_label.bindings.get(&BoundProp::TextContent), Some(&text));
        let loaded_card = loaded.scene.get(card).unwrap();
        let NodeData::Group(frame) = &loaded_card.data else {
            panic!("card stays a frame");
        };
        assert_eq!(frame.clip_size, Some([100.0, 50.0]));
        assert_eq!(loaded_card.bindings.get(&BoundProp::ClipWidth), Some(&width));
        assert_eq!(persisted(&loaded), persisted(&doc));
    }

    /// T4 (R11): gradients, stacked fills, masks, baked booleans and
    /// instances emit natively — the writer asks for no renderer help and
    /// stores no raster stand-ins — and the projection loads back with zero
    /// warnings and rewrites byte-identical (R5).
    #[test]
    fn web_t4_features_emit_natively_without_rasters() {
        use fanta_doc::{
            BlendMode, BooleanBakedGeometry, BooleanNode, Color, Fill, Gradient, GradientStop,
            InstanceNode, PathData, TextNode, Transform2D, VectorNode,
        };

        let mut doc = Doc::new();
        doc.metadata.title = "Parity".into();
        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let page = insert(group(None, "Home"));
        let comp_page = insert(group(None, "Components"));
        let comp_root = insert(group(Some(comp_page), "Chip"));
        let mut chip_shape = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            8.0,
            8.0,
            Color::BLACK,
        )));
        chip_shape.name = "Chip / Shape".into();
        chip_shape.parent = Some(comp_root);
        // A level style on instance content must share the fill's one style
        // attribute; a second style="" made the SVG malformed XML.
        chip_shape.opacity = fanta_doc::UnitInterval::new(0.5);
        insert(chip_shape);
        let mut chip_label = CanvasNode::new(NodeData::Text(TextNode::new("Chip", 40.0, 12.0)));
        if let NodeData::Text(text) = &mut chip_label.data {
            text.style.font_family = "Source Serif Pro".into();
        }
        chip_label.name = "Chip / Label".into();
        chip_label.parent = Some(comp_root);
        insert(chip_label);
        let comp_id = ComponentId::new();

        let mut gradient_rect = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            40.0,
            40.0,
            Color::WHITE,
        )));
        if let NodeData::Vector(vector) = &mut gradient_rect.data {
            if let Some(first) = vector.fills.first_mut() {
                *first = Fill::Gradient {
                    gradient: Gradient::Linear {
                        start: [0.0, 0.0],
                        end: [1.0, 1.0],
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: Color::WHITE,
                            },
                            GradientStop {
                                position: 1.0,
                                color: Color::BLACK,
                            },
                        ],
                    },
                    blend: BlendMode::Normal,
                };
            }
            vector.fills.push(Fill::Solid {
                color: Color {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 128,
                },
                blend: BlendMode::Normal,
            });
        }
        gradient_rect.name = "Gradient".into();
        gradient_rect.parent = Some(page);
        let gradient_id = insert(gradient_rect);

        let mut frame = group(Some(page), "Masked");
        if let NodeData::Group(data) = &mut frame.data {
            data.local_size = Some([60.0, 60.0]);
        }
        frame.transform = Transform2D::translation(60.0, 0.0);
        let frame_id = insert(frame);
        let mut mask = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            30.0,
            30.0,
            Color::WHITE,
        )));
        mask.name = "Mask".into();
        mask.parent = Some(frame_id);
        mask.is_mask = true;
        let mask_id = insert(mask);
        let mut masked = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            60.0,
            60.0,
            Color::BLACK,
        )));
        masked.name = "Masked content".into();
        masked.parent = Some(frame_id);
        insert(masked);

        let mut boolean_data = BooleanNode::default();
        boolean_data.fills.push(Fill::Solid {
            color: Color::BLACK,
            blend: BlendMode::Normal,
        });
        boolean_data.baked = Some(BooleanBakedGeometry {
            vector: VectorNode {
                path: PathData::rect(0.0, 0.0, 12.0, 12.0),
                ..VectorNode::default()
            },
            source: "import".into(),
            stroke_outline: false,
        });
        let mut boolean = CanvasNode::new(NodeData::Boolean(boolean_data));
        boolean.name = "Union".into();
        boolean.parent = Some(page);
        boolean.transform = Transform2D::translation(140.0, 0.0);
        let boolean_id = insert(boolean);

        let mut instance = CanvasNode::new(NodeData::Instance(InstanceNode {
            component: comp_id,
            overrides: Vec::new(),
            prop_values: BTreeMap::new(),
            derived: Vec::new(),
            local_size: [8.0, 8.0],
        }));
        instance.name = "Chip instance".into();
        instance.parent = Some(page);
        instance.transform = Transform2D::translation(180.0, 0.0);
        insert(instance);

        doc.add_page(page);
        doc.add_page(comp_page);
        doc.components
            .defs
            .insert(comp_id, ComponentDef::new(comp_id, comp_root, "Chip"));

        let assets = BTreeMap::new();
        let dir = tempdir().unwrap();
        // No render source at all: these features must not need one (R11).
        let (_, report) = write_web_project_tree(dir.path(), &doc, &assets, None, &[]).unwrap();
        let not_drawn: Vec<_> = report
            .pages
            .iter()
            .chain(report.components.iter())
            .flat_map(|design| design.approximations.iter())
            .filter(|approximation| approximation.what.starts_with("not drawn"))
            .collect();
        assert!(
            not_drawn.is_empty(),
            "R11: none of these features may need renderer help: {not_drawn:?}"
        );

        let svg = fs::read_to_string(dir.path().join("pages/home/page.svg")).unwrap();
        assert!(
            svg.starts_with(
                "<?xml-stylesheet type=\"text/css\" href=\"../../tokens.css\"?>\n\
                 <?xml-stylesheet type=\"text/css\" href=\"page.css\"?>\n<svg "
            ),
            "a standalone open of the SVG must load the project's styling: {svg}"
        );
        assert!(svg.contains("<linearGradient id=\""), "{svg}");
        assert!(
            svg.contains(&format!("id=\"{gradient_id}-f1\"")),
            "stacked fills clone the geometry: {svg}"
        );
        assert!(svg.contains(&format!("<mask id=\"{mask_id}-mask\"")), "{svg}");
        assert!(
            svg.contains(&format!("<g mask=\"url(#{mask_id}-mask)\">")),
            "{svg}"
        );
        // The baked outline here is a rect, so it canonicalizes to <rect>.
        assert!(
            svg.contains(&format!("<rect id=\"{boolean_id}\" class=\"union\" data-name=\"Union\"")),
            "a baked boolean emits its outline geometry: {svg}"
        );
        assert!(
            svg.contains("data-virtual=\"true\""),
            "instance content emits inline, without ids: {svg}"
        );
        assert!(
            svg.contains("font-family: 'Source Serif Pro'"),
            "a spaced family in an inline style must stay XML-safe (single quotes): {svg}"
        );
        assert!(
            svg.contains("<svg xmlns=\"http://www.w3.org/2000/svg\" data-fanta=\"page\""),
            "the root element identifies the file as Fanta source and its kind: {svg}"
        );
        assert!(
            svg.contains("style=\"opacity: 0.5; fill:"),
            "a level style on instance content shares the fill's style attribute: {svg}"
        );
        let master = fs::read_to_string(dir.path().join("components/chip/master.svg")).unwrap();
        assert!(master.contains("data-fanta=\"master\""), "{master}");
        let css = fs::read_to_string(dir.path().join("pages/home/page.css")).unwrap();
        assert!(
            css.contains(&format!("fill: url(#{gradient_id}-grad);")),
            "{css}"
        );
        assert!(
            !tree_snapshot(dir.path())
                .keys()
                .any(|path| path.ends_with(".png")),
            "no raster stand-ins in storage (R11)"
        );

        let (loaded, _, warnings) = read_project_tree_with_warnings(dir.path()).unwrap();
        assert_eq!(warnings, Vec::<crate::SourceDiagnostic>::new(), "a pristine projection loads clean");
        assert_eq!(persisted(&loaded), persisted(&doc));
        let second = tempdir().unwrap();
        write_web_project_tree(second.path(), &loaded, &assets, None, &[]).unwrap();
        assert_eq!(
            tree_snapshot(second.path()),
            tree_snapshot(dir.path()),
            "byte identity across write → load → write (R5)"
        );

        // A hand edit on the stacked-fill clone element wins (R7).
        let css_path = second.path().join("pages/home/page.css");
        let css = fs::read_to_string(&css_path).unwrap();
        let marker = format!("#{gradient_id}-f1 {{\n  fill: rgba(255, 0, 0, 0.502);");
        assert!(css.contains(&marker), "{css}");
        fs::write(
            &css_path,
            css.replace("rgba(255, 0, 0, 0.502)", "#00FF00"),
        )
        .unwrap();
        let (edited, _, warnings) = read_project_tree_with_warnings(second.path()).unwrap();
        assert_eq!(warnings, Vec::<crate::SourceDiagnostic>::new(), "{warnings:?}");
        let NodeData::Vector(vector) = &edited.scene.get(gradient_id).unwrap().data else {
            panic!("the gradient rect stays a vector");
        };
        assert_eq!(
            vector.fills.get(1),
            Some(&Fill::Solid {
                color: Color::from_hex("#00FF00").unwrap(),
                blend: BlendMode::Normal,
            }),
            "the second fill takes the hand-edited color"
        );
    }

    /// Spec 0015 R11: saving a web-storage project writes FNX source and
    /// removes every web file, the root viewer files too, and the project
    /// loads property-equal. In an FNX project a root file named like a
    /// viewer file is the user's own and stays.
    #[test]
    fn converting_a_web_storage_project_to_fnx_prunes_the_web_files() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_web_project_tree(dir.path(), &f.doc, &assets, None, &[]).unwrap();
        let web = tree_snapshot(dir.path());
        assert!(web.contains_key("index.html"));
        assert!(web.keys().any(|path| path.ends_with("/page.svg")));

        let (loaded, loaded_assets) = read_project_tree(dir.path()).expect("read web storage");
        write_project_tree(dir.path(), &loaded, &loaded_assets).unwrap();
        let tree = tree_snapshot(dir.path());
        let left: Vec<_> = tree
            .keys()
            .filter(|path| is_web_storage_file(Path::new(path.as_str())))
            .collect();
        assert!(left.is_empty(), "the conversion left {left:?}");
        assert!(tree.keys().any(|path| path.ends_with("/page.fnx")));
        let manifest: Value = serde_json::from_slice(&tree["fanta.json"]).unwrap();
        assert_eq!(manifest.get("storage"), None, "{manifest}");
        let (converted, converted_assets) = read_project_tree(dir.path()).expect("read FNX");
        assert_eq!(persisted(&converted), persisted(&loaded));
        assert_eq!(converted_assets, loaded_assets);

        fs::write(dir.path().join("index.html"), "the user's page").unwrap();
        write_project_tree(dir.path(), &converted, &converted_assets).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("index.html")).unwrap(),
            "the user's page"
        );
    }

    #[test]
    fn text_path_round_trips_through_canonical_page_source() {
        let mut doc = Doc::new();
        let page = {
            let node = group(None, "Page 1");
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        doc.add_page(page);

        let mut baseline = fanta_doc::PathData::new();
        baseline
            .move_to(0.0, 10.0)
            .cubic_to(20.0, -5.0, 40.0, 25.0, 60.0, 10.0)
            .line_to(80.0, 10.0);
        let mut text_path = TextPathNode::new(baseline, "Persistent curve");
        text_path.style.font_family = "Test Sans".to_owned();
        text_path.style.size_px = 21.0;
        text_path.style_runs.push(fanta_doc::TextStyleRun {
            start: 0,
            end: 10,
            style: fanta_doc::TextStyle {
                weight: 700,
                color: fanta_doc::Color::rgb(0x12, 0x34, 0x56),
                ..fanta_doc::TextStyle::default()
            },
        });
        text_path.start = TextPathStart::new(1, 0.5).expect("valid start");
        text_path.alignment = TextPathAlignment::End;
        text_path.direction = TextPathDirection::Reverse;
        text_path.side = TextPathSide::Flipped;
        let mut node = CanvasNode::new(NodeData::TextPath(text_path.clone()));
        node.parent = Some(page);
        node.name = "Curved label".to_owned();
        let id = node.id;
        doc.scene.insert(node).unwrap();

        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();

        let page_dir = dir.path().join("pages/page-1");
        let source = fs::read_to_string(page_dir.join("page.fnx")).unwrap();
        assert!(
            source.contains("<TextPath "),
            "TextPath tag missing:\n{source}"
        );
        assert!(
            source.contains("path="),
            "owned baseline missing:\n{source}"
        );
        assert!(
            !page_dir.join("nodes").exists(),
            "TextPath must not fall back to legacy per-node JSON"
        );

        let (restored, _) = read_project_tree(dir.path()).unwrap();
        let restored = restored.scene.get(id).expect("TextPath restored");
        assert_eq!(restored.name, "Curved label");
        assert_eq!(restored.parent, Some(page));
        assert_eq!(restored.data, NodeData::TextPath(text_path));
    }

    #[test]
    fn motion_round_trips_with_interpolation_and_custom_easing() {
        let mut fixture = fixture();
        let target = fixture.frame;
        add_motion_fixture(&mut fixture.doc, target);
        let expected_motion = fixture.doc.motion.clone();
        let dir = tempdir().unwrap();

        write_project_tree(dir.path(), &fixture.doc, &BTreeMap::new()).unwrap();

        let motion_path = dir.path().join("doc/motion.json");
        let written_motion: Value =
            serde_json::from_str(&fs::read_to_string(&motion_path).unwrap()).unwrap();
        assert_eq!(
            written_motion,
            serde_json::to_value(&expected_motion).unwrap()
        );
        let (restored, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(restored.motion, expected_motion);
    }

    #[test]
    fn missing_motion_singleton_defaults_to_an_empty_library() {
        let mut fixture = fixture();
        let target = fixture.frame;
        add_motion_fixture(&mut fixture.doc, target);
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &fixture.doc, &BTreeMap::new()).unwrap();
        fs::remove_file(dir.path().join("doc/motion.json")).unwrap();

        let (restored, _) = read_project_tree(dir.path()).unwrap();

        assert!(restored.motion.is_empty());
        assert!(restored.scene.get(target).is_some());
    }

    /// A reload must not move a single float. Every coordinate imported from a
    /// `.fig` is an `f32` widened to `f64`, whose shortest exact spelling
    /// usually needs all 17 significant digits; a JSON parser that is merely
    /// accurate to within 1 ULP re-reads those one ULP away, and the next save
    /// then rewrites every line of the page it just wrote. This walks the whole
    /// projected tree, so it covers `.fnx` sources and the projected JSON
    /// files alike.
    #[test]
    fn reload_then_rewrite_is_byte_identical_for_f32_widened_floats() {
        let mut f = fixture();
        let (assets, _) = fixture_assets();
        // 21.762165_f32 and 0.30000000000000004 widened / accumulated exactly
        // as an import produces them.
        let awkward = [
            f64::from(21.762165_f32),
            f64::from(935.65722_f32),
            0.1 + 0.2,
        ];
        for (node, value) in [f.frame, f.inner, f.comp_child].iter().zip(awkward) {
            let node = f.doc.scene.get_mut(*node).expect("fixture node");
            node.transform = fanta_doc::Transform2D::translation(value, -value);
        }

        let first = tempdir().unwrap();
        write_project_tree(first.path(), &f.doc, &assets).unwrap();
        assert!(
            fs::read_to_string(first.path().join("pages/page-1/page.fnx"))
                .unwrap()
                .contains("21.762165069580078"),
            "the fixture must actually exercise a 17-digit float"
        );

        let (reloaded, reloaded_assets) = read_project_tree(first.path()).unwrap();
        let second = tempdir().unwrap();
        write_project_tree(second.path(), &reloaded, &reloaded_assets).unwrap();

        let before = tree_snapshot(first.path());
        let after = tree_snapshot(second.path());
        assert_eq!(
            before.keys().collect::<Vec<_>>(),
            after.keys().collect::<Vec<_>>()
        );
        for (relative, bytes) in &before {
            let rewritten = &after[relative];
            assert!(
                bytes == rewritten,
                "a save after a reload rewrote {relative}\n{}\n{}",
                String::from_utf8_lossy(bytes),
                String::from_utf8_lossy(rewritten)
            );
        }
    }

    /// `<Rect>` must survive a reload. The app backfills an SVG viewport onto
    /// every origin-anchored vector as it loads (`backfill_vector_viewports`),
    /// which used to block the shape sugar and degrade a readable
    /// `<Rect width height />` into a `<Vector local_size path={…} />` blob —
    /// permanently, and with a spurious diff on every rectangle in the file.
    #[test]
    fn rect_sugar_survives_a_reload_with_a_backfilled_viewport() {
        let (assets, _) = fixture_assets();
        let mut doc = Doc::new();
        let page = {
            let node = group(None, "Page 1");
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        doc.add_page(page);
        let mut rect = CanvasNode::new(NodeData::Vector(fanta_doc::VectorNode::rect_solid(
            0.0,
            0.0,
            120.0,
            80.0,
            fanta_doc::Color::rgb(255, 59, 48),
        )));
        rect.parent = Some(page);
        rect.name = "Box".into();
        doc.scene.insert(rect).unwrap();

        let first = tempdir().unwrap();
        write_project_tree(first.path(), &doc, &assets).unwrap();
        let source = first.path().join("pages/page-1/page.fnx");
        assert!(
            fs::read_to_string(&source).unwrap().contains("<Rect "),
            "a fresh rectangle is written as shape sugar"
        );

        // Reload exactly as the app does: read the tree, then backfill the
        // viewports it infers from geometry.
        let (mut reloaded, reloaded_assets) = read_project_tree(first.path()).unwrap();
        fanta_doc::backfill_vector_viewports(&mut reloaded.scene);
        let second = tempdir().unwrap();
        write_project_tree(second.path(), &reloaded, &reloaded_assets).unwrap();
        let after_reload = fs::read_to_string(second.path().join("pages/page-1/page.fnx")).unwrap();
        assert!(
            after_reload.contains("<Rect ") && !after_reload.contains("path="),
            "the rectangle must not degrade into path data:\n{after_reload}"
        );

        // And it is a fixpoint from there: reloading again changes nothing.
        let (mut again, again_assets) = read_project_tree(second.path()).unwrap();
        fanta_doc::backfill_vector_viewports(&mut again.scene);
        let third = tempdir().unwrap();
        write_project_tree(third.path(), &again, &again_assets).unwrap();
        assert_eq!(tree_snapshot(second.path()), tree_snapshot(third.path()));
    }

    #[test]
    fn write_is_deterministic() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        write_project_tree(a.path(), &f.doc, &assets).unwrap();
        write_project_tree(b.path(), &f.doc, &assets).unwrap();
        assert_eq!(tree_snapshot(a.path()), tree_snapshot(b.path()));
    }

    #[test]
    fn rewrite_removes_stale_node_and_page_files() {
        let mut f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let page1_ids = dir.path().join("pages/page-1/page.ids.json");
        let page2_dir = dir.path().join("pages/page-2");
        assert!(
            read_sidecar(&page1_ids)
                .ids
                .iter()
                .any(|e| e.id == bare(f.inner)),
            "inner is captured in page1's source before deletion"
        );
        assert!(page2_dir.is_dir());

        f.doc.scene.remove(f.inner).unwrap();
        f.doc.remove_page(f.page2);
        f.doc.scene.remove(f.page2).unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        assert!(
            !read_sidecar(&page1_ids)
                .ids
                .iter()
                .any(|e| e.id == bare(f.inner)),
            "deleted node must be gone from the page source"
        );
        assert!(!page2_dir.exists(), "deleted page's directory must be gone");
        let (doc2, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(persisted(&doc2), persisted(&f.doc));
    }

    #[test]
    fn v2_page_with_missing_fnx_errors_instead_of_loading_empty() {
        // A bad merge / partial write that drops a page's `.fnx` (keeping
        // `page.json`) must be a hard error, not a silently-empty page that the
        // next save would erase. The v1 `nodes/` fallback is version-gated.
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let page_dir = dir.path().join("pages/page-1");
        fs::remove_file(page_dir.join("page.fnx")).unwrap();
        fs::remove_file(page_dir.join("page.ids.json")).unwrap();
        assert!(
            !page_dir.join("nodes").exists(),
            "no nodes/ fallback present"
        );

        let err = read_project_tree(dir.path()).unwrap_err();
        assert!(
            matches!(err, FormatError::MissingFile { .. }),
            "expected MissingFile, got {err:?}"
        );
    }

    #[test]
    fn reads_legacy_v1_nodes_dir_layout() {
        // v1 stored one JSON file per node under `<design>/nodes/`. The v2
        // loader must still read that shape (a save then upgrades it to `.fnx`).
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let baseline = {
            let (doc2, _) = read_project_tree(dir.path()).unwrap();
            persisted(&doc2)
        };

        downgrade_to_v1(dir.path());

        let (doc_v1, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(
            persisted(&doc_v1),
            baseline,
            "v1 nodes/ fallback must read identically to the v2 .fnx tree"
        );
    }

    /// Rewrite a v2 tree into the v1 shape in place: explode each `.fnx`/`.ids`
    /// back into `<design>/nodes/<id>.json` and stamp the manifest to v1.
    fn downgrade_to_v1(root: &Path) {
        for (design_root, fnx_name, ids_name) in [
            ("pages", "page.fnx", "page.ids.json"),
            ("components", "master.fnx", "master.ids.json"),
        ] {
            let base = root.join(design_root);
            if !base.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&base).unwrap() {
                let design_dir = entry.unwrap().path();
                let fnx = design_dir.join(fnx_name);
                if !fnx.is_file() {
                    continue;
                }
                let sidecar: fanta_fnx::FnxSidecar =
                    serde_json::from_str(&fs::read_to_string(design_dir.join(ids_name)).unwrap())
                        .unwrap();
                let decoded =
                    fanta_fnx::decode_subtree(&fs::read_to_string(&fnx).unwrap(), &sidecar)
                        .unwrap();
                let nodes_dir = design_dir.join("nodes");
                fs::create_dir_all(&nodes_dir).unwrap();
                for node in decoded {
                    let id: NodeId =
                        serde_json::from_value(node.get("id").unwrap().clone()).unwrap();
                    let mut s = serde_json::to_string_pretty(&node).unwrap();
                    s.push('\n');
                    fs::write(nodes_dir.join(format!("{id}.json")), s).unwrap();
                }
                fs::remove_file(&fnx).unwrap();
                fs::remove_file(design_dir.join(ids_name)).unwrap();
            }
        }
        let manifest = root.join("fanta.json");
        let mut m: Value = serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        m["version"] = Value::from(1u32);
        let mut s = serde_json::to_string_pretty(&m).unwrap();
        s.push('\n');
        fs::write(&manifest, s).unwrap();
    }

    /// Rewrite a v3 tree into the v2 shape in place: rename each design dir
    /// from its slug to its id, strip the `page.json` "id" field, and stamp
    /// the manifest to v2.
    fn downgrade_to_v2(root: &Path) {
        let pages = root.join("pages");
        for entry in fs::read_dir(&pages).unwrap() {
            let dir = entry.unwrap().path();
            if !dir.is_dir() || dir.file_name().unwrap() == "_loose" {
                continue;
            }
            let header_path = dir.join("page.json");
            let mut header: Value =
                serde_json::from_str(&fs::read_to_string(&header_path).unwrap()).unwrap();
            let id = header.as_object_mut().unwrap().remove("id").unwrap();
            let mut s = serde_json::to_string_pretty(&header).unwrap();
            s.push('\n');
            fs::write(&header_path, s).unwrap();
            fs::rename(&dir, pages.join(id.as_str().unwrap())).unwrap();
        }
        let components = root.join("components");
        for entry in fs::read_dir(&components).unwrap() {
            let dir = entry.unwrap().path();
            if !dir.is_dir() {
                continue;
            }
            let def: Value =
                serde_json::from_str(&fs::read_to_string(dir.join("def.json")).unwrap()).unwrap();
            let key = def.get("id").unwrap().as_str().unwrap().to_owned();
            fs::rename(&dir, components.join(format!("c_{key}"))).unwrap();
        }
        let manifest = root.join("fanta.json");
        let mut m: Value = serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        m["version"] = Value::from(2u32);
        let mut s = serde_json::to_string_pretty(&m).unwrap();
        s.push('\n');
        fs::write(&manifest, s).unwrap();
    }

    #[test]
    fn reads_v2_id_named_dir_layout_and_upgrades_on_save() {
        // v2 named the design dirs by id and had no id in page.json. The v3
        // loader must read that shape identically (dir-name fallback), and the
        // next full-overwrite save must upgrade the dirs to slugs.
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let baseline = {
            let (doc2, _) = read_project_tree(dir.path()).unwrap();
            persisted(&doc2)
        };

        downgrade_to_v2(dir.path());
        assert!(
            dir.path().join(format!("pages/{}", f.page1)).is_dir(),
            "downgrade produced id-named page dirs"
        );
        assert!(
            dir.path()
                .join(format!("components/{}", f.comp_id))
                .is_dir(),
            "downgrade produced id-named component dirs"
        );

        let (doc_v2, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(
            persisted(&doc_v2),
            baseline,
            "v2 id-named dirs must read identically to the v3 slug tree"
        );

        write_project_tree(dir.path(), &doc_v2, &assets).unwrap();
        assert!(
            dir.path().join("pages/page-1/page.fnx").is_file(),
            "save upgrades page dirs to slugs"
        );
        assert!(
            !dir.path().join(format!("pages/{}", f.page1)).exists(),
            "id-named page dir is gone after the upgrade save"
        );
        assert!(
            dir.path().join("components/button/master.fnx").is_file(),
            "save upgrades component dirs to slugs"
        );
    }

    /// One page ("Home" → "Home Renamed") saved twice, with a snapshot of the
    /// first save's design dir so crash leftovers can be reconstructed.
    /// Returns the project dir, the snapshot dir, the doc in its RENAMED
    /// state, and the (page, child) ids.
    fn renamed_page_project() -> (tempfile::TempDir, tempfile::TempDir, Doc, NodeId, NodeId) {
        let mut doc = Doc::new();
        doc.metadata.created_at = 1_700_000_000;
        doc.metadata.modified_at = 1_700_000_001;
        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let page = insert(group(None, "Home"));
        let child = insert(group(Some(page), "Old Child"));
        doc.add_page(page);
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();

        let snapshot = tempdir().unwrap();
        copy_design_dir(
            &dir.path().join("pages/home"),
            &snapshot.path().join("home"),
        );

        doc.scene.get_mut(page).unwrap().name = "Home Renamed".to_owned();
        doc.scene.get_mut(child).unwrap().name = "New Child".to_owned();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();
        assert!(
            !dir.path().join("pages/home").exists(),
            "the rename save pruned the old dir"
        );
        (dir, snapshot, doc, page, child)
    }

    #[test]
    fn stale_v2_dir_from_a_crashed_rename_save_loses_to_the_fresh_v3_dir() {
        // A save that dies between writing pages/<new-slug>/ and pruning the
        // old id-named dir leaves both claiming the same page. The reader must
        // load the fresh header-carrying dir once and skip the stale node
        // batch entirely. The stale copy is deliberately NEWER on disk, so
        // only the header-over-dir-name rule can pick the winner.
        let (dir, snapshot, doc, page, child) = renamed_page_project();

        let stale = dir.path().join(format!("pages/{page}"));
        copy_design_dir(&snapshot.path().join("home"), &stale);
        let header_path = stale.join("page.json");
        let mut header: Value =
            serde_json::from_str(&fs::read_to_string(&header_path).unwrap()).unwrap();
        header.as_object_mut().unwrap().remove("id").unwrap();
        fs::write(&header_path, serde_json::to_string_pretty(&header).unwrap()).unwrap();

        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(reread.pages(), doc.pages(), "one page entry, the real id");
        assert_eq!(reread.scene.get(page).unwrap().name, "Home Renamed");
        assert_eq!(reread.scene.get(child).unwrap().name, "New Child");
        assert_eq!(persisted(&reread), persisted(&doc));
    }

    #[test]
    fn stale_v3_dir_from_a_crashed_rename_save_loses_on_freshness() {
        // A v3→v3 rename leftover carries a page.json header too, so the
        // header rule can't discriminate — the newer-mtime rule must pick the
        // replacement (a crash leftover always predates it).
        let (dir, snapshot, doc, page, child) = renamed_page_project();

        let stale = dir.path().join("pages/home");
        copy_design_dir(&snapshot.path().join("home"), &stale);
        backdate_design_dir(&stale);

        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(reread.pages(), doc.pages(), "one page entry, the real id");
        assert_eq!(reread.scene.get(page).unwrap().name, "Home Renamed");
        assert_eq!(reread.scene.get(child).unwrap().name, "New Child");
        assert_eq!(persisted(&reread), persisted(&doc));
    }

    #[test]
    fn stale_component_dir_from_a_crashed_rename_save_is_deduped() {
        let mut doc = Doc::new();
        doc.metadata.created_at = 1_700_000_000;
        doc.metadata.modified_at = 1_700_000_001;
        let mut insert = |node: CanvasNode| -> NodeId {
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let comp_page = insert(group(None, "Components"));
        let comp_root = insert(group(Some(comp_page), "Button"));
        let label = insert(group(Some(comp_root), "Old Label"));
        doc.add_page(comp_page);
        let cid = ComponentId::new();
        doc.components
            .defs
            .insert(cid, ComponentDef::new(cid, comp_root, "Button"));
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();

        let snapshot = tempdir().unwrap();
        copy_design_dir(
            &dir.path().join("components/button"),
            &snapshot.path().join("button"),
        );

        doc.components.defs.get_mut(&cid).unwrap().name = "Button Renamed".to_owned();
        doc.scene.get_mut(label).unwrap().name = "New Label".to_owned();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();
        assert!(!dir.path().join("components/button").exists());

        // The v2-style leftover: id-named dir whose def.json still carries the
        // id (defs always did) — both dirs are header-carrying, so freshness
        // must decide.
        let stale = dir.path().join(format!("components/{cid}"));
        copy_design_dir(&snapshot.path().join("button"), &stale);
        backdate_design_dir(&stale);

        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(reread.components.defs.len(), 1, "one def entry");
        assert_eq!(
            reread.components.defs.get(&cid).unwrap().name,
            "Button Renamed"
        );
        assert_eq!(reread.scene.get(label).unwrap().name, "New Label");
        assert_eq!(persisted(&reread), persisted(&doc));
    }

    /// A concurrent agent can drop a file into a directory the prune is about
    /// to remove — `fs::remove_dir` then fails (ENOTEMPTY) after the sorted
    /// snapshot was taken. Simulate the same failure deterministically by
    /// denying the prune the right to unlink entries of `pages/` itself: the
    /// stale page's files are removable but the dir removal fails, and the
    /// save must log-and-continue — completing, and still reporting what WAS
    /// removed.
    #[cfg(unix)]
    #[test]
    fn failed_dir_removal_during_prune_does_not_abort_the_save() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        f.doc.remove_page(f.page2);
        f.doc.scene.remove(f.page2).unwrap();

        let pages_root = dir.path().join("pages");
        fs::set_permissions(&pages_root, fs::Permissions::from_mode(0o555)).unwrap();
        let result = write_project_tree(dir.path(), &f.doc, &assets);
        fs::set_permissions(&pages_root, fs::Permissions::from_mode(0o755)).unwrap();

        let report = result.expect("a failed dir removal must not abort the save");
        assert_eq!(
            rel_strings(&report.removed),
            BTreeSet::from([
                "pages/page-2/page.fnx".to_owned(),
                "pages/page-2/page.ids.json".to_owned(),
                "pages/page-2/page.json".to_owned(),
            ]),
            "everything that WAS removed is still reported"
        );
        assert!(
            dir.path().join("pages/page-2").is_dir(),
            "the dir removal itself failed"
        );

        // Once the generated files are gone, an empty directory has no
        // ownership marker. Keep it rather than deleting an indistinguishable
        // user-created empty directory on a later save.
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        assert!(dir.path().join("pages/page-2").is_dir());
        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(persisted(&reread), persisted(&f.doc));
    }

    #[test]
    fn duplicate_and_unsluggable_page_names_get_stable_dirs() {
        let mut doc = Doc::new();
        doc.metadata.created_at = 1_700_000_000;
        doc.metadata.modified_at = 1_700_000_001;
        let mut add_page = |id_value: u128, name: &str| -> NodeId {
            let mut node = group(None, name);
            node.id = NodeId::from_u128(id_value);
            let id = node.id;
            doc.scene.insert(node).unwrap();
            doc.add_page(id);
            id
        };
        let low = add_page(1, "Home");
        let high = add_page(2, "Home");
        let symbols = add_page(3, "🎨🎨");
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &doc, &BTreeMap::new()).unwrap();

        // Collisions get -2, -3 suffixes in id order; unsluggable names use
        // the fallback.
        for slug in ["home", "home-2", "page"] {
            assert!(
                dir.path().join(format!("pages/{slug}/page.fnx")).is_file(),
                "missing pages/{slug}"
            );
        }
        let header_id = |slug: &str| -> String {
            let header: Value = serde_json::from_str(
                &fs::read_to_string(dir.path().join(format!("pages/{slug}/page.json"))).unwrap(),
            )
            .unwrap();
            header.get("id").unwrap().as_str().unwrap().to_owned()
        };
        assert_eq!(
            header_id("home"),
            low.to_string(),
            "lower id gets the bare slug"
        );
        assert_eq!(header_id("home-2"), high.to_string());
        assert_eq!(header_id("page"), symbols.to_string());

        let (doc2, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(persisted(&doc2), persisted(&doc));
        assert_eq!(doc2.pages(), doc.pages());
    }

    #[test]
    fn locate_sources_resolve_on_both_layouts() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        // v3 slug dirs: identity comes from the headers.
        assert_eq!(
            locate_page_source(dir.path(), f.page1),
            Some(dir.path().join("pages/page-1/page.fnx"))
        );
        assert_eq!(
            locate_master_source(dir.path(), f.comp_id),
            Some(dir.path().join("components/button/master.fnx"))
        );
        assert_eq!(locate_page_source(dir.path(), f.orphan), None);
        assert_eq!(locate_master_source(dir.path(), ComponentId::new()), None);

        // v2 id dirs: identity falls back to the directory name.
        downgrade_to_v2(dir.path());
        assert_eq!(
            locate_page_source(dir.path(), f.page1),
            Some(dir.path().join(format!("pages/{}/page.fnx", f.page1)))
        );
        assert_eq!(
            locate_master_source(dir.path(), f.comp_id),
            Some(
                dir.path()
                    .join(format!("components/{}/master.fnx", f.comp_id))
            )
        );
    }

    #[test]
    fn page_scope_of_source_resolves_on_both_layouts() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let root = dir.path().to_path_buf();
        assert_eq!(
            page_scope_of_source(&root.join("pages/page-1/page.fnx")),
            Some((root.clone(), ScopedDesign::Page(f.page1)))
        );
        assert_eq!(
            page_scope_of_source(&root.join("components/button/master.fnx")),
            Some((root.clone(), ScopedDesign::Component(f.comp_id)))
        );
        assert_eq!(page_scope_of_source(&root.join("fanta.json")), None);
        assert_eq!(
            page_scope_of_source(&root.join("pages/page-1/page.ids.json")),
            None,
            "only the .fnx source resolves"
        );

        downgrade_to_v2(dir.path());
        assert_eq!(
            page_scope_of_source(&root.join(format!("pages/{}/page.fnx", f.page1))),
            Some((root.clone(), ScopedDesign::Page(f.page1)))
        );
        assert_eq!(
            page_scope_of_source(&root.join(format!("components/{}/master.fnx", f.comp_id))),
            Some((root.clone(), ScopedDesign::Component(f.comp_id)))
        );
    }

    #[test]
    fn presence_state_never_reaches_disk_and_reads_back_as_defaults() {
        let f = fixture();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();

        for (rel, bytes) in tree_snapshot(dir.path()) {
            let text = String::from_utf8_lossy(&bytes);
            for needle in [
                "\"active_page\"",
                "\"viewport\"",
                "\"selection\"",
                "\"history\"",
            ] {
                assert!(
                    !text.contains(needle),
                    "{rel} contains presence key {needle}"
                );
            }
        }

        let (doc2, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(doc2.active_page(), None);
        assert_eq!(
            serde_json::to_value(&doc2.selection).unwrap(),
            serde_json::to_value(Selection::new()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(doc2.viewport).unwrap(),
            serde_json::to_value(Viewport::default()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&doc2.history).unwrap(),
            serde_json::to_value(History::new()).unwrap()
        );
    }

    #[test]
    fn orphan_nodes_round_trip_via_loose() {
        let f = fixture();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();

        for id in [f.orphan, f.orphan_child] {
            assert!(
                dir.path()
                    .join(format!("pages/_loose/nodes/{id}.json"))
                    .is_file(),
                "orphan {id} must file under pages/_loose/"
            );
        }
        let (doc2, _) = read_project_tree(dir.path()).unwrap();
        let orphan = doc2.scene.get(f.orphan).expect("orphan restored");
        assert_eq!(orphan.parent, None);
        assert_eq!(
            doc2.scene
                .get(f.orphan_child)
                .expect("orphan child restored")
                .parent,
            Some(f.orphan)
        );
        assert!(!doc2.pages().contains(&f.orphan), "_loose is not a page");
    }

    #[test]
    fn reading_a_non_project_dir_errors_cleanly() {
        let dir = tempdir().unwrap();
        let err = read_project_tree(dir.path()).unwrap_err();
        assert!(
            matches!(err, FormatError::NotAProject { .. }),
            "got {err:?}"
        );
        assert!(!is_project_dir(dir.path()));
    }

    #[test]
    fn newer_doc_schema_is_rejected_older_is_migrated() {
        let f = fixture();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();
        let manifest_path = dir.path().join("fanta.json");
        let manifest_text = fs::read_to_string(&manifest_path).unwrap();

        // Future doc schema → refuse to load.
        let mut v: Value = serde_json::from_str(&manifest_text).unwrap();
        v["schema_version"] = Value::from(fanta_doc::SCHEMA_VERSION + 1);
        fs::write(&manifest_path, v.to_string()).unwrap();
        let err = read_project_tree(dir.path()).unwrap_err();
        assert!(
            matches!(err, FormatError::UnsupportedSchema { found, .. }
                if found == fanta_doc::SCHEMA_VERSION + 1),
            "got {err:?}"
        );

        // Older doc schema → migrated through each adjacent step before
        // deserialization (v1→v2 is idempotent on already-v2 node shapes).
        let mut v: Value = serde_json::from_str(&manifest_text).unwrap();
        v["schema_version"] = Value::from(1);
        fs::write(&manifest_path, v.to_string()).unwrap();
        let (doc2, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(doc2.schema_version, fanta_doc::SCHEMA_VERSION);
        assert_eq!(persisted(&doc2), persisted(&f.doc));
    }

    /// `/`-joined relative path strings for report assertions.
    fn rel_strings(paths: &[std::path::PathBuf]) -> BTreeSet<String> {
        paths
            .iter()
            .map(|p| {
                p.components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect()
    }

    fn mtime(path: &Path) -> std::time::SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// A case-only rename of a design directory (hand/agent/Finder) on a
    /// case-insensitive filesystem used to alias the byte-diff while the
    /// exact-case prune deleted the live files — one successful save wiped
    /// the design. The healer renames the dir back before diffing; on a
    /// case-sensitive filesystem the odd-cased dir is genuinely stale and is
    /// pruned instead. Either way the design must survive.
    #[test]
    fn case_only_dir_rename_never_deletes_the_design() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let slugged = dir.path().join("pages/page-1");
        assert!(slugged.join("page.fnx").is_file());

        // Two-step rename so the case change applies on both fs kinds.
        let via = dir.path().join("pages/case-tmp");
        fs::rename(&slugged, &via).unwrap();
        fs::rename(&via, dir.path().join("pages/Page-1")).unwrap();

        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        assert!(
            slugged.join("page.fnx").is_file(),
            "the design's source must exist at its projected path after healing"
        );
        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert_eq!(reread.pages().len(), f.doc.pages().len());
        assert!(
            reread.scene.get(f.page1).is_some(),
            "page survived the save"
        );
    }

    /// The same holds below the design folder: an asset family folder, and a
    /// file inside a design, renamed by case only.
    #[test]
    fn case_only_renames_of_asset_folders_and_files_never_delete_them() {
        let f = fixture();
        let (assets, expected) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let rename_case = |from: &str, to: &str| {
            let via = dir.path().join("case-tmp");
            fs::rename(dir.path().join(from), &via).unwrap();
            fs::rename(&via, dir.path().join(to)).unwrap();
        };
        rename_case("assets/images", "assets/Images");
        rename_case("pages/page-1/page.fnx", "pages/page-1/Page.fnx");

        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let (image, _, extension) = expected[0];
        assert!(
            dir.path()
                .join(format!("assets/images/{image}.{extension}"))
                .is_file()
        );
        assert!(dir.path().join("pages/page-1/page.fnx").is_file());
        let (reread, reread_assets) = read_project_tree(dir.path()).unwrap();
        assert!(reread.scene.get(f.page1).is_some());
        assert_eq!(reread_assets, assets);
    }

    /// A symlink planted at a projected file path (e.g. from a cloned repo)
    /// must be replaced with a real file — never written THROUGH, which would
    /// clobber whatever the link points at outside the project.
    #[cfg(unix)]
    #[test]
    fn symlink_at_projected_file_is_replaced_not_written_through() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let outside = tempdir().unwrap();
        let target = outside.path().join("precious.txt");
        fs::write(&target, b"do not clobber").unwrap();
        let fnx = dir.path().join("pages/page-1/page.fnx");
        fs::remove_file(&fnx).unwrap();
        std::os::unix::fs::symlink(&target, &fnx).unwrap();

        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        assert_eq!(
            fs::read(&target).unwrap(),
            b"do not clobber",
            "the symlink target outside the project must be untouched"
        );
        assert!(
            !fs::symlink_metadata(&fnx).unwrap().file_type().is_symlink(),
            "the projected path holds a real file again"
        );
        read_project_tree(dir.path()).unwrap();
    }

    /// A design directory replaced by a symlink must be rebuilt as a real
    /// tree — the old behavior pruned the link (its files satisfied the
    /// byte-diff through it) and silently dropped the design.
    #[cfg(unix)]
    #[test]
    fn symlinked_design_dir_is_rebuilt_as_real_files() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let design = dir.path().join("pages/page-1");
        let external = tempdir().unwrap();
        let moved = external.path().join("page-1");
        fs::rename(&design, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &design).unwrap();

        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let metadata = fs::symlink_metadata(&design).unwrap();
        assert!(metadata.file_type().is_dir(), "real directory again");
        assert!(design.join("page.fnx").is_file());
        let (reread, _) = read_project_tree(dir.path()).unwrap();
        assert!(reread.scene.get(f.page1).is_some(), "design survived");
    }

    #[test]
    fn resave_without_changes_writes_and_removes_nothing() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let before = tree_snapshot(dir.path());
        let probe = dir.path().join("pages/page-1/page.fnx");
        let probe_mtime = mtime(&probe);

        let report = write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        assert!(report.written.is_empty(), "written: {:?}", report.written);
        assert!(report.removed.is_empty(), "removed: {:?}", report.removed);
        assert_eq!(tree_snapshot(dir.path()), before);
        assert_eq!(mtime(&probe), probe_mtime, "untouched file keeps its mtime");
    }

    #[test]
    fn editing_one_component_rewrites_only_its_files() {
        let mut f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let untouched = [
            "pages/page-1/page.fnx",
            "pages/page-1/page.ids.json",
            "pages/page-1/page.json",
            "pages/page-2/page.fnx",
        ];
        let mtimes: Vec<_> = untouched
            .iter()
            .map(|rel| mtime(&dir.path().join(rel)))
            .collect();

        f.doc.scene.get_mut(f.comp_child).unwrap().name = "Button / Relabeled".to_owned();
        f.doc.metadata.modified_at = 1_700_000_002;
        let report = write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        // The sidecar rewrites too: it fingerprints element names. `fanta.json`
        // does NOT: the manifest carries no per-save timestamp, so the project's
        // identity file stays out of the diff for an edit that did not change
        // the project's identity.
        assert_eq!(
            rel_strings(&report.written),
            BTreeSet::from([
                "components/button/master.fnx".to_owned(),
                "components/button/master.ids.json".to_owned(),
                "doc/metadata.json".to_owned(),
            ])
        );
        assert!(report.removed.is_empty(), "removed: {:?}", report.removed);
        for (rel, before) in untouched.iter().zip(&mtimes) {
            assert_eq!(
                mtime(&dir.path().join(rel)),
                *before,
                "{rel} belongs to an untouched page and must keep its mtime"
            );
        }

        // The net disk state is byte-identical to a fresh full projection.
        let fresh = tempdir().unwrap();
        write_project_tree(fresh.path(), &f.doc, &assets).unwrap();
        assert_eq!(tree_snapshot(dir.path()), tree_snapshot(fresh.path()));
    }

    #[test]
    fn renaming_a_page_moves_its_directory_and_prunes_the_old() {
        let mut f = fixture();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();
        assert!(dir.path().join("pages/page-2/page.fnx").is_file());

        f.doc.scene.get_mut(f.page2).unwrap().name = "Landing".to_owned();
        let report = write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();

        assert!(
            !dir.path().join("pages/page-2").exists(),
            "old slug directory must be pruned"
        );
        assert!(dir.path().join("pages/landing/page.fnx").is_file());
        assert_eq!(
            rel_strings(&report.written),
            BTreeSet::from([
                "pages/landing/page.fnx".to_owned(),
                "pages/landing/page.ids.json".to_owned(),
                "pages/landing/page.json".to_owned(),
            ])
        );
        assert_eq!(
            rel_strings(&report.removed),
            BTreeSet::from([
                "pages/page-2/page.fnx".to_owned(),
                "pages/page-2/page.ids.json".to_owned(),
                "pages/page-2/page.json".to_owned(),
            ])
        );

        let fresh = tempdir().unwrap();
        write_project_tree(fresh.path(), &f.doc, &BTreeMap::new()).unwrap();
        assert_eq!(tree_snapshot(dir.path()), tree_snapshot(fresh.path()));
    }

    #[test]
    fn assets_write_once_and_prune_when_removed() {
        let f = fixture();
        let (mut assets, expected) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        let (png_id, png_family, png_ext) = expected[0];
        let png_path = dir
            .path()
            .join(format!("assets/{png_family}/{png_id}.{png_ext}"));
        let png_mtime = mtime(&png_path);

        // Content-addressed: an existing asset file is never rewritten.
        let report = write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        assert!(report.written.is_empty(), "written: {:?}", report.written);
        assert_eq!(mtime(&png_path), png_mtime);

        // Dropping an asset updates the integrity index and removes its file
        // and now-empty family directory.
        let (gone_id, gone_family, gone_ext) = expected[1];
        assets.remove(&gone_id);
        let report = write_project_tree(dir.path(), &f.doc, &assets).unwrap();
        assert_eq!(
            report.written,
            vec![std::path::PathBuf::from("assets/index.json")]
        );
        assert_eq!(
            rel_strings(&report.removed),
            BTreeSet::from([format!("assets/{gone_family}/{gone_id}.{gone_ext}")])
        );
        assert!(!dir.path().join(format!("assets/{gone_family}")).exists());

        let fresh = tempdir().unwrap();
        write_project_tree(fresh.path(), &f.doc, &assets).unwrap();
        assert_eq!(tree_snapshot(dir.path()), tree_snapshot(fresh.path()));
    }

    #[test]
    fn write_preserves_git_previews_and_exports() {
        let f = fixture();
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/dev\n").unwrap();
        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();
        fs::write(dir.path().join("previews/p.png"), b"png").unwrap();
        fs::write(dir.path().join("exports/e.fant"), b"zip").unwrap();

        write_project_tree(dir.path(), &f.doc, &BTreeMap::new()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(".git/HEAD")).unwrap(),
            "ref: refs/heads/dev\n"
        );
        assert!(dir.path().join("previews/p.png").is_file());
        assert!(dir.path().join("exports/e.fant").is_file());
    }

    /// Files as the in-memory reader takes them: every regular file under
    /// `root`, keyed by its relative path.
    fn mem_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        tree_snapshot(root)
            .into_iter()
            .filter(|(path, _)| !path.ends_with('/'))
            .map(|(path, bytes)| (PathBuf::from(path), bytes))
            .collect()
    }

    /// R1 (spec 0008 T1): the in-memory reader assembles the same document,
    /// assets and warnings from the written bytes as the disk reader does.
    #[test]
    fn mem_reader_agrees_with_disk_reader() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_project_tree(dir.path(), &f.doc, &assets).unwrap();

        let (mem_doc, mem_assets, mem_warnings) = read_project_files(&mem_tree(dir.path())).unwrap();
        let (disk_doc, disk_assets, disk_warnings) =
            read_project_tree_with_warnings(dir.path()).unwrap();
        assert_eq!(persisted(&mem_doc), persisted(&disk_doc));
        assert_eq!(mem_assets, disk_assets);
        assert_eq!(mem_doc.pages(), disk_doc.pages(), "page order agrees");
        assert_eq!(mem_warnings, disk_warnings);
    }

    /// R3 (spec 0008 T1): one writer — the in-memory emitter produces exactly
    /// the disk writer's bytes, and emit after a read of those bytes is a
    /// fixed point, with no filesystem involved.
    #[test]
    fn emit_web_project_tree_matches_the_disk_writer_and_is_a_fixed_point() {
        let f = fixture();
        let (assets, _) = fixture_assets();
        let dir = tempdir().unwrap();
        write_web_project_tree(dir.path(), &f.doc, &assets, None, &[]).unwrap();

        let (emitted, _) = emit_web_project_tree(&f.doc, &assets, None, &[]).unwrap();
        let emitted: BTreeMap<PathBuf, Vec<u8>> = emitted
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        let assert_trees_equal = |left: &BTreeMap<PathBuf, Vec<u8>>,
                                  right: &BTreeMap<PathBuf, Vec<u8>>,
                                  what: &str| {
            assert_eq!(
                left.keys().collect::<Vec<_>>(),
                right.keys().collect::<Vec<_>>(),
                "{what}: file lists differ"
            );
            for (path, bytes) in left {
                assert_eq!(
                    String::from_utf8_lossy(bytes),
                    String::from_utf8_lossy(&right[path]),
                    "{what}: {} differs",
                    path.display()
                );
            }
        };
        // The disk sync also seeds editor support (AGENTS.md, .gitignore, …).
        // Those are stateful on disk — a fresh copy in the emitted map would
        // clobber a user-customized seed on write-back — so emit leaves them
        // out and everything else matches byte for byte.
        let mut disk = mem_tree(dir.path());
        for (relative, _) in layout::fresh_project_editor_support() {
            assert!(disk.remove(Path::new(relative)).is_some(), "{relative} seeded");
        }
        assert_trees_equal(&emitted, &disk, "emit vs disk writer");

        let (loaded, loaded_assets, _) = read_project_files(&emitted).unwrap();
        let (second, _) = emit_web_project_tree(&loaded, &loaded_assets, None, &[]).unwrap();
        let second: BTreeMap<PathBuf, Vec<u8>> = second
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        assert_trees_equal(&second, &emitted, "emit after a read");
    }

    /// R1 + spec 0007 R7 in memory: a hand edit inside the map — a CSS fill,
    /// SVG text content — takes the same overlay path as a disk hand edit.
    #[test]
    fn mem_reader_adopts_hand_edits() {
        use fanta_doc::{Color, TextNode, Transform2D, VectorNode};

        let mut doc = Doc::new();
        doc.metadata.title = "Hand Edits In Memory".into();
        let page = {
            let node = group(None, "Home");
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let mut place = |data: NodeData, name: &str, x: f64| -> NodeId {
            let mut node = CanvasNode::new(data);
            node.name = name.into();
            node.parent = Some(page);
            node.transform = Transform2D::translation(x, 0.0);
            let id = node.id;
            doc.scene.insert(node).unwrap();
            id
        };
        let panel = place(
            NodeData::Vector(VectorNode::rect_solid(
                0.0,
                0.0,
                64.0,
                32.0,
                Color::from_hex("#123456").unwrap(),
            )),
            "Panel",
            0.0,
        );
        let label = place(NodeData::Text(TextNode::new("Hello", 100.0, 20.0)), "Label", 80.0);
        doc.add_page(page);

        let (emitted, _) = emit_web_project_tree(&doc, &BTreeMap::new(), None, &[]).unwrap();
        let mut files: BTreeMap<PathBuf, Vec<u8>> = emitted
            .into_iter()
            .map(|(path, bytes)| (path, bytes.to_vec()))
            .collect();
        let css_path = PathBuf::from("pages/home/page.css");
        let css = String::from_utf8(files[&css_path].clone()).unwrap();
        assert!(css.contains("fill: #123456;"), "{css}");
        files.insert(
            css_path,
            css.replace("fill: #123456;", "fill: #FF0000;").into_bytes(),
        );
        let svg_path = PathBuf::from("pages/home/page.svg");
        let svg = String::from_utf8(files[&svg_path].clone()).unwrap();
        assert!(svg.contains(">Hello<"), "{svg}");
        files.insert(svg_path, svg.replace(">Hello<", ">Edited<").into_bytes());

        let (loaded, _, warnings) = read_project_files(&files).unwrap();
        assert_eq!(warnings, Vec::<crate::SourceDiagnostic>::new());
        let NodeData::Vector(vector) = &loaded.scene.get(panel).unwrap().data else {
            panic!("panel stays a vector");
        };
        assert_eq!(
            vector.fills.first(),
            Some(&fanta_doc::Fill::Solid {
                color: Color::from_hex("#FF0000").unwrap(),
                blend: fanta_doc::BlendMode::Normal,
            })
        );
        let NodeData::Text(text) = &loaded.scene.get(label).unwrap().data else {
            panic!("label stays text");
        };
        assert_eq!(text.content, "Edited");
    }
}
