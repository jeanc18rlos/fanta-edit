//! Project-tree → `Doc` projection (the inverse of [`super::write`]).
//!
//! The doc is reassembled in `serde_json::Value` space from the granular
//! files, run through the schema-migration ladder if the tree was written by
//! an older build, and only then deserialized into `Doc`, whose scene's child
//! index is rebuilt and validated. Presence state
//! (`active_page`, `selection`, `viewport`, `history`) is never on disk, so
//! the loaded doc carries serde defaults for all of it.

use crate::error::{FormatError, Result};
use crate::migrate::migrate;
use fanta_doc::{AssetId, ComponentId, Doc, DocId, NodeId, SCHEMA_VERSION};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use super::layout::{
    ACTIVE_MODES_JSON, ASSET_LIBRARY_JSON, ASSETS_DIR, COMPONENTS_DIR, DEF_JSON, DOC_DIR,
    FLOW_START_JSON, FLOWS_JSON, LOOSE_DIR, MASTER_FNX, MASTER_IDS, METADATA_JSON, MOTION_JSON,
    NODES_DIR, PAGE_FNX, PAGE_IDS, PAGE_JSON, PAGES_DIR, PRESENTATION_JSON, SET_JSON, STYLES_JSON,
    VARIABLES_JSON, id_from_key, is_project_dir, json_key, read_json_file_in,
    read_manifest_with_source_in,
};
use super::diagnostic::SourceDiagnostic;
use super::tree_source::{TreeSource, in_parallel};

/// Load a project directory back into a [`Doc`] plus its asset blobs.
///
/// Errors with [`FormatError::NotAProject`] when `dir` has no tagged
/// `fanta.json`, and [`FormatError::UnsupportedSchema`] when the tree was
/// written by a newer doc schema than this build understands. Older schemas
/// are migrated in JSON space before deserialization.
pub fn read_project_tree(dir: &Path) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>)> {
    read_project_tree_with_source_override(dir, None, None)
}

/// [`read_project_tree`], also returning the loader's findings (spec 0009
/// R2): what the load could not read or keep, such as an asset it left out or
/// a hand edit in a web-storage projection (R7). The caller reports them; a
/// save writes none of them into the project.
pub fn read_project_tree_with_warnings(
    dir: &Path,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>, Vec<SourceDiagnostic>)> {
    super::layout::with_project_read_lock(dir, || {
        let mut warnings = Vec::new();
        let (doc, assets) = read_project_tree_with_source_override_locked(
            &TreeSource::Dir,
            dir,
            None,
            None,
            None,
            None,
            Some(&mut warnings),
            None,
        )?;
        Ok((doc, assets, warnings))
    })
}

/// [`read_project_tree_with_warnings`] over an in-memory file set instead of
/// a directory: keys are the project-relative paths, exactly as
/// [`emit_web_project_tree`](super::web::emit_web_project_tree) returns them.
/// The full assembler runs — migrations, legacy FNX branches and the
/// web-storage hand-edit overlay included — so a hand-edited `page.svg` in
/// the map wins exactly as it would on disk (spec 0008 R1).
pub fn read_project_files(
    files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>, Vec<SourceDiagnostic>)> {
    let mut warnings = Vec::new();
    let (doc, assets) = read_project_tree_with_source_override_locked(
        &TreeSource::Mem(files),
        Path::new(""),
        None,
        None,
        None,
        None,
        Some(&mut warnings),
        None,
    )?;
    Ok((doc, assets, warnings))
}

pub(crate) struct LoadedSourceIdentity {
    pub(crate) source_hash: Option<[u8; 32]>,
    pub(crate) sidecar_hash: Option<[u8; 32]>,
    pub(crate) current: bool,
}

pub(crate) type LoadedSourceIdentities = BTreeMap<PathBuf, LoadedSourceIdentity>;

type LoadedFileHashes = BTreeMap<PathBuf, Option<[u8; 32]>>;

#[derive(Default)]
pub(crate) struct LoadedProjectEvidence {
    pub(crate) sources: LoadedSourceIdentities,
    pub(crate) files: LoadedFileHashes,
    pub(crate) pages: Vec<NodeId>,
    /// Loader diagnostics: web-storage hand edits that could not be kept (R7).
    pub(crate) warnings: Vec<SourceDiagnostic>,
    /// Design directories left out because a file in them does not parse or
    /// their source does not decode (spec 0009 R11). The session index skips
    /// the same ones.
    pub(crate) unavailable: BTreeSet<PathBuf>,
}

pub(crate) fn read_project_tree_with_source_identities(
    dir: &Path,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>, LoadedProjectEvidence)> {
    super::layout::with_project_read_lock(dir, || {
        let (mut collecting, parse_findings) = Collecting::after_parse_check(dir)?;
        let ((doc, assets), mut evidence) = read_collecting(&mut collecting, |collecting| {
            let mut evidence = LoadedProjectEvidence {
                warnings: parse_findings.clone(),
                ..LoadedProjectEvidence::default()
            };
            let read = read_project_tree_with_source_override_locked(
                &TreeSource::Dir,
                dir,
                None,
                None,
                Some(&mut evidence.sources),
                Some(&mut evidence.files),
                Some(&mut evidence.warnings),
                Some(collecting),
            )?;
            Ok((read, evidence))
        })?;
        evidence.warnings.extend(collecting.findings(dir));
        evidence.pages = doc.pages().to_vec();
        evidence.unavailable = collecting.unavailable;
        Ok((doc, assets, evidence))
    })
}

/// The design directories the collecting load leaves out of the project at
/// `dir` as it is on disk now, for a save that must not remove their files
/// whoever called it (spec 0009 R11). Assets are not read: no asset problem
/// leaves a design out. The caller holds the project lock.
#[cfg(feature = "native")]
pub(crate) fn designs_left_out(dir: &Path) -> Result<BTreeSet<PathBuf>> {
    let (mut collecting, _) = Collecting::after_parse_check(dir)?;
    collecting.skip_assets = true;
    read_collecting(&mut collecting, |collecting| {
        read_project_tree_with_source_override_locked(
            &TreeSource::Dir,
            dir,
            None,
            None,
            None,
            None,
            None,
            Some(collecting),
        )
    })?;
    Ok(collecting.unavailable)
}

/// Run `read` until it succeeds, leaving out each time the designs the
/// failed pass could trace its failure to.
fn read_collecting<T>(
    collecting: &mut Collecting,
    mut read: impl FnMut(&mut Collecting) -> Result<T>,
) -> Result<T> {
    // Each pass leaves out at least one more design or returns, so this
    // ends after at most one pass per design.
    loop {
        let error = match read(collecting) {
            Ok(read) => return Ok(read),
            Err(error) => error,
        };
        let mut left_out_more = false;
        for (design, reason) in std::mem::take(&mut collecting.undecoded) {
            left_out_more |= collecting.leave_out(design, reason);
        }
        if !left_out_more {
            return Err(error);
        }
    }
}

/// The collecting load's record (spec 0009 R11): which designs to leave out
/// of the document, and why the load itself left some out.
#[derive(Default)]
pub(crate) struct Collecting {
    /// Design directories to skip: those with a file that does not parse,
    /// then those this load could not decode or place.
    unavailable: BTreeSet<PathBuf>,
    /// The designs the load left out, with the reason.
    left_out: Vec<(PathBuf, String)>,
    /// The design each node was read from, by index into `designs`, so a
    /// node the document does not decode can be traced to its design.
    owners: BTreeMap<String, usize>,
    designs: Vec<PathBuf>,
    /// The designs the failed pass traced its failure to, with the reason.
    undecoded: Vec<(PathBuf, String)>,
    skip_assets: bool,
}

impl Collecting {
    /// Start from the designs holding a file that does not parse, with the
    /// findings that say so.
    #[cfg_attr(
        not(feature = "native"),
        expect(unused_variables, reason = "only the native check reads the files")
    )]
    fn after_parse_check(dir: &Path) -> Result<(Self, Vec<SourceDiagnostic>)> {
        #[cfg(feature = "native")]
        let (unavailable, findings) = super::check::unparsable_designs(dir)?;
        #[cfg(not(feature = "native"))]
        let (unavailable, findings) = (BTreeSet::new(), Vec::new());
        let collecting = Self {
            unavailable,
            ..Self::default()
        };
        Ok((collecting, findings))
    }

    /// Whether `design` was not left out before.
    fn leave_out(&mut self, design: PathBuf, reason: String) -> bool {
        let new = self.unavailable.insert(design.clone());
        if new {
            self.left_out.push((design, reason));
        }
        new
    }

    fn own(&mut self, design: &Path, nodes: &Map<String, Value>) {
        let index = self.designs.len();
        self.designs.push(design.to_path_buf());
        for key in nodes.keys() {
            self.owners.insert(key.clone(), index);
        }
    }

    /// The design whose node `error` is about: the document decode reports
    /// where it stopped as `scene.nodes.<id>…`.
    fn owner(&self, error: &serde_path_to_error::Error<serde_json::Error>) -> Option<PathBuf> {
        use serde_path_to_error::Segment;
        let mut segments = error.path().iter();
        let (
            Some(Segment::Map { key: scene }),
            Some(Segment::Map { key: nodes }),
            Some(Segment::Map { key }),
        ) = (segments.next(), segments.next(), segments.next())
        else {
            return None;
        };
        if scene != "scene" || nodes != "nodes" {
            return None;
        }
        let index = *self.owners.get(key)?;
        self.designs.get(index).cloned()
    }

    /// The designs holding a node whose parent the load did not read: a
    /// component master placed in a page or master that was left out.
    fn unplaced(&self, doc: &Doc) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        for (key, index) in &self.owners {
            let Ok(id) = id_from_key::<NodeId>(key) else {
                continue;
            };
            let Some(parent) = doc.scene.get(id).and_then(|node| node.parent) else {
                continue;
            };
            if doc.scene.contains(parent) {
                continue;
            }
            if let Some(design) = self.designs.get(*index) {
                found.push((
                    design.clone(),
                    format!("its parent node {parent} is in a page or component that is not loaded"),
                ));
            }
        }
        found
    }

    fn findings(&self, dir: &Path) -> Vec<SourceDiagnostic> {
        self.left_out
            .iter()
            .map(|(design, reason)| {
                let name = design
                    .strip_prefix(dir)
                    .unwrap_or(design)
                    .to_string_lossy()
                    .replace('\\', "/");
                let reason = without_project_path(dir, reason);
                SourceDiagnostic::error(
                    super::diagnostic::DESIGN_UNAVAILABLE,
                    format!(
                        "{name} is not loaded because {reason}; saving leaves its files as they are"
                    ),
                )
                .in_file(name)
            })
            .collect()
    }
}

fn does_not_decode(error: impl std::fmt::Display) -> String {
    format!("its source does not decode ({error})")
}

/// `text` without the project's own location: the reader's errors name files
/// by absolute path, and findings reach people without this checkout, in the
/// web export's `report.json` and the cloud engine's answers.
pub(crate) fn without_project_path(dir: &Path, text: &str) -> String {
    if dir.as_os_str().is_empty() {
        return text.to_owned();
    }
    text.replace(&dir.join("").display().to_string(), "")
        .replace(&format!("{}: ", dir.display()), "")
}

/// Add one design's nodes to the scene map. A later source overwrites both a
/// node and any earlier omission marker for it.
fn merge_design_nodes(
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    (design_nodes, omissions): DecodedDesign,
) -> Result<()> {
    for (key, node) in design_nodes {
        pending_layout.remove(&id_from_key::<NodeId>(&key)?);
        nodes.insert(key, node);
    }
    pending_layout.extend(omissions);
    Ok(())
}

/// One design's nodes and the nodes whose geometry its source left out.
type DecodedDesign = (Map<String, Value>, BTreeSet<NodeId>);

pub(super) struct FnxSourceOverride<'a> {
    pub path: &'a Path,
    pub source: &'a str,
    pub sidecar: Option<&'a fanta_fnx::FnxSidecar>,
}

/// `warnings`, when given, receives the findings about links and asset files
/// the load could not use, which then do not fail it (spec 0015 R6).
pub(super) fn read_project_tree_with_source_override(
    dir: &Path,
    source_override: Option<&FnxSourceOverride<'_>>,
    warnings: Option<&mut Vec<SourceDiagnostic>>,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>)> {
    super::layout::with_project_read_lock(dir, || {
        read_project_tree_with_source_override_locked(
            &TreeSource::Dir,
            dir,
            source_override,
            None,
            None,
            None,
            warnings,
            None,
        )
    })
}

pub(super) struct JsonSourceOverride<'a> {
    pub path: &'a Path,
    pub value: &'a Value,
}

/// `warnings` as in [`read_project_tree_with_source_override`].
pub(super) fn read_project_tree_with_json_override(
    dir: &Path,
    source_override: &JsonSourceOverride<'_>,
    warnings: Option<&mut Vec<SourceDiagnostic>>,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>)> {
    super::layout::with_project_read_lock(dir, || {
        read_project_tree_with_source_override_locked(
            &TreeSource::Dir,
            dir,
            None,
            Some(source_override),
            None,
            None,
            warnings,
            None,
        )
    })
}

fn read_project_json(
    source: &TreeSource<'_>,
    path: &Path,
    source_override: Option<&JsonSourceOverride<'_>>,
) -> Result<Value> {
    let value = match source_override.filter(|override_| override_.path == path) {
        Some(override_) => override_.value.clone(),
        None => read_json_file_in(source, path)?,
    };
    validate_project_json_shape(path, &value)?;
    Ok(value)
}

fn read_project_json_with_hash(
    source: &TreeSource<'_>,
    path: &Path,
    source_override: Option<&JsonSourceOverride<'_>>,
    capture_hash: bool,
) -> Result<(Value, Option<[u8; 32]>)> {
    if !capture_hash || source_override.is_some_and(|override_| override_.path == path) {
        return read_project_json(source, path, source_override).map(|value| (value, None));
    }
    let text = source.read_to_string(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            FormatError::MissingFile {
                name: path.display().to_string(),
            }
        } else {
            FormatError::Io(error)
        }
    })?;
    let value = serde_json::from_str(&text)
        .map_err(|error| FormatError::InvalidProjectTree(format!("{}: {error}", path.display())))?;
    validate_project_json_shape(path, &value)?;
    Ok((value, Some(Sha256::digest(text.as_bytes()).into())))
}

fn read_tracked_project_json(
    source: &TreeSource<'_>,
    path: &Path,
    fallback: Option<Value>,
    source_override: Option<&JsonSourceOverride<'_>>,
    files: Option<&mut LoadedFileHashes>,
) -> Result<Value> {
    if !source.exists(path)
        && source_override.is_none_or(|override_| override_.path != path)
        && let Some(value) = fallback
    {
        validate_project_json_shape(path, &value)?;
        if let Some(files) = files {
            files.insert(path.to_path_buf(), None);
        }
        return Ok(value);
    }
    let (value, hash) =
        read_project_json_with_hash(source, path, source_override, files.is_some())?;
    if let Some(files) = files {
        files.insert(path.to_path_buf(), hash);
    }
    Ok(value)
}

pub(super) fn validate_project_json_shape(path: &Path, value: &Value) -> Result<()> {
    let (valid, expected) = match path.file_name().and_then(|name| name.to_str()) {
        Some(FLOW_START_JSON) => (value.is_null() || value.is_string(), "a node ID or null"),
        Some(FLOWS_JSON) => (value.is_array(), "an array"),
        Some(PRESENTATION_JSON) => (value.is_null() || value.is_object(), "an object or null"),
        _ => (value.is_object(), "an object"),
    };
    if !valid {
        return Err(FormatError::InvalidProjectTree(format!(
            "{} must contain {expected}",
            path.display()
        )));
    }
    Ok(())
}

fn read_project_tree_with_source_override_locked(
    source: &TreeSource<'_>,
    dir: &Path,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    mut source_identities: Option<&mut LoadedSourceIdentities>,
    mut loaded_files: Option<&mut LoadedFileHashes>,
    mut warnings: Option<&mut Vec<SourceDiagnostic>>,
    // `Some` for the collecting load (spec 0009 R11): the design directories
    // to leave out of the document, to which a design whose source does not
    // decode is added.
    mut collecting: Option<&mut Collecting>,
) -> Result<(Doc, BTreeMap<AssetId, Vec<u8>>)> {
    if let Some(collecting) = collecting.as_deref_mut() {
        collecting.owners.clear();
        collecting.designs.clear();
    }
    let manifest = match json_override
        .filter(|override_| override_.path == dir.join(super::layout::FANTA_JSON))
    {
        Some(override_) => {
            validate_project_json_shape(override_.path, override_.value)?;
            let manifest: super::layout::ProjectManifest =
                serde_json::from_value(override_.value.clone())?;
            if manifest.format != super::layout::FORMAT_TAG {
                return Err(FormatError::NotAProject {
                    path: dir.to_path_buf(),
                });
            }
            if manifest.version > super::layout::PROJECT_VERSION {
                return Err(FormatError::UnsupportedProjectVersion {
                    found: manifest.version,
                    supported: super::layout::PROJECT_VERSION,
                });
            }
            manifest
        }
        None => {
            let (manifest, manifest_source) = read_manifest_with_source_in(source, dir)?;
            if let Some(files) = &mut loaded_files {
                files.insert(
                    dir.join(super::layout::FANTA_JSON),
                    Some(Sha256::digest(manifest_source.as_bytes()).into()),
                );
            }
            manifest
        }
    };
    if manifest.schema_version > SCHEMA_VERSION {
        return Err(FormatError::UnsupportedSchema {
            found: manifest.schema_version,
            supported: SCHEMA_VERSION,
        });
    }

    let project_id: DocId = manifest.project_id.parse().map_err(|e| {
        FormatError::InvalidProjectTree(format!(
            "fanta.json project_id {:?} is not a DocId: {e}",
            manifest.project_id
        ))
    })?;

    let mut root = Map::new();
    root.insert("id".to_owned(), serde_json::to_value(project_id)?);
    root.insert(
        "schema_version".to_owned(),
        Value::from(manifest.schema_version),
    );

    let doc_dir = dir.join(DOC_DIR);
    root.insert(
        "metadata".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(METADATA_JSON),
            None,
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    root.insert(
        "asset_library".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(ASSET_LIBRARY_JSON),
            Some(json!({})),
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    let variables = read_tracked_project_json(
        source,
        &doc_dir.join(VARIABLES_JSON),
        Some(json!({})),
        json_override,
        loaded_files.as_deref_mut(),
    )?;
    root.insert("variables".to_owned(), variables.clone());
    root.insert(
        "styles".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(STYLES_JSON),
            Some(json!({})),
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    root.insert(
        "active_modes".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(ACTIVE_MODES_JSON),
            Some(json!({})),
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    root.insert(
        "motion".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(MOTION_JSON),
            Some(json!({})),
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    let flow_start = read_tracked_project_json(
        source,
        &doc_dir.join(FLOW_START_JSON),
        Some(Value::Null),
        json_override,
        loaded_files.as_deref_mut(),
    )?;
    if !flow_start.is_null() {
        root.insert("flow_start".to_owned(), flow_start);
    }
    root.insert(
        "flows".to_owned(),
        read_tracked_project_json(
            source,
            &doc_dir.join(FLOWS_JSON),
            Some(json!([])),
            json_override,
            loaded_files.as_deref_mut(),
        )?,
    );
    let presentation = read_tracked_project_json(
        source,
        &doc_dir.join(PRESENTATION_JSON),
        Some(Value::Null),
        json_override,
        loaded_files.as_deref_mut(),
    )?;
    if !presentation.is_null() {
        root.insert("presentation".to_owned(), presentation);
    }

    // Index component defs (and the variables read above) BEFORE decoding any
    // design source: name-based references — `component="Button"`,
    // `"$Collection/Name"` binding paths — may appear in ANY page or master,
    // so the resolution vocabulary must exist first. The scan collects
    // headers only; masters materialize after pages, below, from the same
    // deduped winner set. Names are emitted back only for layout v4+ trees;
    // resolution is accepted on read regardless (like the width/height
    // sugar), so a hand-named reference in an older tree still loads.
    let none_unavailable = BTreeSet::new();
    let unavailable = collecting
        .as_deref()
        .map_or(&none_unavailable, |collecting| &collecting.unavailable);
    let component_scan = scan_components(source, dir, json_override, unavailable)?;
    let mut refs = crate::project::refs_ctx::build_ref_table_json(
        &component_scan.defs,
        &variables,
        manifest.version >= 4,
    );
    for (key, name) in &component_scan.unavailable_names {
        refs.insert_component(name, key);
    }

    let mut nodes = Map::new();
    let mut pending_layout = BTreeSet::new();
    root.insert(
        "pages".to_owned(),
        read_pages(
            source,
            dir,
            manifest.version,
            source_override,
            json_override,
            &refs,
            &mut nodes,
            &mut pending_layout,
            source_identities.as_deref_mut(),
            loaded_files.as_deref_mut(),
            collecting.as_deref_mut(),
        )?,
    );
    read_component_masters(
        source,
        &component_scan,
        manifest.version,
        source_override,
        json_override,
        &refs,
        &mut nodes,
        &mut pending_layout,
        source_identities,
        collecting.as_deref_mut(),
    )?;
    let ComponentScan {
        mut defs,
        sets,
        winner_dirs,
        unavailable_names: _,
    } = component_scan;
    if let Some(collecting) = collecting.as_deref() {
        // A component whose master was left out is left out with it.
        for (entry, _, key) in &winner_dirs {
            if collecting.unavailable.contains(entry) {
                defs.remove(key);
            }
        }
    }
    size_unsized_instances(&mut nodes, &defs, &sets);
    root.insert(
        "components".to_owned(),
        Value::Object(Map::from_iter([
            ("defs".to_owned(), Value::Object(defs)),
            ("sets".to_owned(), sets),
        ])),
    );
    let skip_assets = collecting
        .as_deref()
        .is_some_and(|collecting| collecting.skip_assets);
    let linked = resolve_linked_media(
        source,
        dir,
        &mut nodes,
        root.get_mut("asset_library"),
        !skip_assets,
        warnings.as_deref_mut(),
    )?;
    name_unnamed_nodes(&mut nodes);
    // Web storage: hand edits in the SVG and CSS win over the records (R7).
    // Diagnostics about edits that could not be kept flow to the caller, and
    // the next save writes the design as FNX source (spec 0015 R11). A caller
    // with no sink gets the overlay applied all the same.
    if manifest.storage.as_deref() == Some(super::layout::STORAGE_WEB) {
        let mut overlay_warnings = Vec::new();
        super::web_read::apply_web_overlay(
            source,
            dir,
            &mut nodes,
            &variables,
            &linked.paths,
            &mut pending_layout,
            &mut overlay_warnings,
            collecting
                .as_deref()
                .map_or(&none_unavailable, |collecting| &collecting.unavailable),
        )?;
        if let Some(warnings) = warnings.as_deref_mut() {
            warnings.extend(overlay_warnings);
        }
    }

    root.insert(
        "scene".to_owned(),
        Value::Object(Map::from_iter([("nodes".to_owned(), Value::Object(nodes))])),
    );

    let mut value = Value::Object(root);
    if manifest.schema_version < SCHEMA_VERSION {
        value = migrate(value, manifest.schema_version, SCHEMA_VERSION)?;
    }
    let mut assets = if skip_assets {
        BTreeMap::new()
    } else {
        // A directory load with a findings sink reports an asset file it
        // cannot use (spec 0015 R6): every save to a directory keeps such a
        // file. An in-memory load fails on it, because a host writing the
        // emitted files back would drop the file's index record.
        let mut problems = Vec::new();
        let tolerant = warnings.is_some() && matches!(source, TreeSource::Dir);
        let assets = read_assets(
            source,
            dir,
            json_override,
            loaded_files,
            &linked.files,
            tolerant.then_some(&mut problems),
        )?;
        if let Some(warnings) = warnings
            && !problems.is_empty()
            && let Some(Value::Object(nodes)) = value
                .get_mut("scene")
                .and_then(|scene| scene.get_mut("nodes"))
        {
            warnings.extend(asset_findings(dir, nodes, problems));
        }
        assets
    };
    for (id, bytes) in linked.bytes {
        assets.entry(id).or_insert(bytes);
    }
    fanta_doc::prepare_doc_json(&mut value)
        .map_err(|error| FormatError::InvalidProjectTree(format!("{}: {error}", dir.display())))?;
    // Consume the assembled values so geometry JSON is released as typed
    // paths are built. The manifest gate and migration above already establish
    // the current schema; path-aware deserialization retains field diagnostics.
    let mut doc = match serde_path_to_error::deserialize::<_, Doc>(value) {
        Ok(doc) => doc,
        Err(error) => {
            if let Some(collecting) = collecting.as_deref_mut()
                && let Some(design) = collecting.owner(&error)
            {
                collecting.undecoded.push((design, does_not_decode(&error)));
            }
            return Err(FormatError::InvalidProjectTree(format!(
                "{}: {error}",
                dir.display()
            )));
        }
    };
    doc.scene.rebuild_child_index();
    if let Err(error) = doc.scene.validate() {
        if let Some(collecting) = collecting {
            let unplaced = collecting.unplaced(&doc);
            collecting.undecoded.extend(unplaced);
        }
        return Err(FormatError::InvalidProjectTree(format!(
            "{}: {}",
            dir.display(),
            fanta_doc::DocLoadError::InvalidScene(error)
        )));
    }
    doc.pending_layout = pending_layout;
    Ok((doc, assets))
}

/// Scan `pages/`: collect every page's nodes into `nodes` and rebuild the
/// `doc.pages` array by sorting the page headers on their `order` field
/// (dir name breaks ties, for stability). `_loose` contributes nodes only.
///
/// Identity comes from the header: v3 stores the page's id in `page.json`;
/// v2/v1 trees (slug-less, id-named directories) fall back to parsing the
/// directory name and upgrade on the next full-overwrite save.
///
/// A save that fails between its write and prune phases can leave TWO
/// directories for the same page (the pre-rename dir plus its replacement).
/// Directories are deduped by page id via [`select_design_winners`]; a losing
/// directory contributes nothing — no `doc.pages` entry and, crucially, no
/// nodes, so its stale batch can never overwrite the fresh dir's nodes in the
/// shared scene map.
#[expect(
    clippy::too_many_arguments,
    reason = "combined loading adds optional exact-byte evidence to the existing reader context"
)]
fn read_pages(
    source: &TreeSource<'_>,
    dir: &Path,
    version: u32,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    mut source_identities: Option<&mut LoadedSourceIdentities>,
    mut loaded_files: Option<&mut LoadedFileHashes>,
    mut collecting: Option<&mut Collecting>,
) -> Result<Value> {
    struct PageDir {
        id: NodeId,
        id_from_header: bool,
        entry: PathBuf,
        name: String,
        header: Value,
        header_hash: Option<[u8; 32]>,
    }
    let pages_dir = dir.join(PAGES_DIR);
    let mut pages: Vec<(u64, String, Value)> = Vec::new();
    if source.is_dir(&pages_dir) {
        let mut candidates: Vec<PageDir> = Vec::new();
        for entry in source.sorted_entries(&pages_dir)? {
            if !source.is_dir(&entry) {
                continue;
            }
            let name = dir_name(&entry)?;
            if name == LOOSE_DIR {
                // Orphans are kept as per-node JSON (they need not form a tree).
                read_nodes_into(source, &entry.join(NODES_DIR), json_override, nodes, pending_layout)?;
                continue;
            }
            if !source.is_file(&entry.join(PAGE_JSON))
                || collecting
                    .as_deref()
                    .is_some_and(|collecting| collecting.unavailable.contains(&entry))
            {
                continue;
            }
            let (header, header_hash) = read_project_json_with_hash(
                source,
                &entry.join(PAGE_JSON),
                json_override,
                loaded_files.is_some(),
            )?;
            let (id, id_from_header) = match header.get("id").and_then(Value::as_str) {
                Some(id) => {
                    let id = id.parse().map_err(|e| {
                        FormatError::InvalidProjectTree(format!(
                            "page {name}: page.json id {id:?} is not a NodeId: {e}"
                        ))
                    })?;
                    (id, true)
                }
                // No header id: a v2 tree names the dir by the id — and a
                // hand-edited v3 page.json that dropped the id still recovers
                // it from the sidecar's root entry (pre-order first = the
                // page root). Headers are metadata, not identity of record.
                None => match name
                    .parse::<NodeId>()
                    .ok()
                    .or_else(|| sidecar_root_id_in(source, &entry))
                {
                    Some(id) => (id, false),
                    None => {
                        return Err(FormatError::InvalidProjectTree(format!(
                            "page dir {name:?}: no id in page.json, the dir name, or the sidecar"
                        )));
                    }
                },
            };
            candidates.push(PageDir {
                id,
                id_from_header,
                entry,
                name,
                header,
                header_hash,
            });
        }
        let ranked: Vec<(NodeId, bool, &Path)> = candidates
            .iter()
            .map(|candidate| {
                (
                    candidate.id,
                    candidate.id_from_header,
                    candidate.entry.as_path(),
                )
            })
            .collect();
        let winners = select_design_winners_in(source, &ranked);
        drop(ranked);
        for (index, candidate) in candidates.into_iter().enumerate() {
            if !winners.contains(&index) {
                continue;
            }
            let read = read_page_design(
                source,
                &candidate.entry,
                &candidate.name,
                candidate.id,
                &candidate.header,
                version,
                source_override,
                json_override,
                refs,
                source_identities.as_deref_mut(),
            );
            let (order, design) = match (read, collecting.as_deref_mut()) {
                (Ok(read), _) => read,
                (Err(error), Some(collecting)) => {
                    collecting.leave_out(candidate.entry, does_not_decode(error));
                    continue;
                }
                (Err(error), None) => return Err(error),
            };
            if let Some(collecting) = collecting.as_deref_mut() {
                collecting.own(&candidate.entry, &design.0);
            }
            merge_design_nodes(nodes, pending_layout, design)?;
            if let Some(files) = &mut loaded_files {
                files.insert(candidate.entry.join(PAGE_JSON), candidate.header_hash);
            }
            pages.push((order, candidate.name, serde_json::to_value(candidate.id)?));
        }
    }
    pages.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(Value::Array(
        pages.into_iter().map(|(_, _, id)| id).collect(),
    ))
}

/// One page's nodes and its `order`, from its folder.
#[expect(
    clippy::too_many_arguments,
    reason = "internal plumbing fn; a params struct would only rename the reader context"
)]
fn read_page_design(
    source: &TreeSource<'_>,
    entry: &Path,
    name: &str,
    id: NodeId,
    header: &Value,
    version: u32,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    source_identities: Option<&mut LoadedSourceIdentities>,
) -> Result<(u64, DecodedDesign)> {
    let order = header.get("order").and_then(Value::as_u64).ok_or_else(|| {
        FormatError::InvalidProjectTree(format!("page {name}: page.json missing order"))
    })?;
    let mut nodes = Map::new();
    let mut pending_layout = BTreeSet::new();
    // A page always has at least its root node, so a missing `.fnx`
    // (with no `nodes/` fallback) in a v2 tree is corruption, not empty.
    let decoded_root = read_design_nodes(
        source,
        entry,
        PAGE_FNX,
        PAGE_IDS,
        version,
        true,
        source_override,
        json_override,
        refs,
        &mut nodes,
        &mut pending_layout,
        source_identities,
    )?;
    if let Some(decoded_root) = decoded_root
        && decoded_root != id
    {
        return Err(FormatError::InvalidProjectTree(format!(
            "page {name}: page.json id {id} differs from FNX root {decoded_root}"
        )));
    }
    // A page root is an unsized, unclipped group by invariant — its
    // background is the canvas color filling the whole viewport, and
    // sizing it would clip the page and demote that background to a
    // frame fill. Authored `width`/`height` sugar (or a stray
    // `clip_size`) on the root element must not break that. A root of
    // any other TAG is rejected here with a clear error: the page id
    // is referenced across the project, so decoding a type-flipped
    // node under it would misbind references (or fail the whole doc
    // with a cryptic missing-field error).
    if let Some(Value::Object(root)) = nodes.get_mut(&json_key(&id)?) {
        match root.get("type").and_then(Value::as_str) {
            Some("group") => {
                root.remove("clip_size");
                root.remove("local_size");
            }
            ty => {
                let found = ty
                    .and_then(fanta_fnx::tag_for_type)
                    .map_or_else(|| format!("type {ty:?}"), |tag| format!("<{tag}>"));
                return Err(FormatError::InvalidProjectTree(format!(
                    "page {name}: the root element of page.fnx must be a <Frame>, found {found}"
                )));
            }
        }
    }
    Ok((order, (nodes, pending_layout)))
}

/// Resolve duplicate design directories to one winner per design id.
///
/// A save that fails between writing a renamed design's new directory and
/// pruning the old one leaves both on disk claiming the same id. Preference,
/// in order:
/// 1. a directory whose id came from its JSON header (v3) beats one whose id
///    was parsed from the directory name (v2) — the header-carrying layout is
///    the newer write;
/// 2. the directory with the newest file mtime beats an older one — a crash
///    leftover predates the replacement that superseded it;
/// 3. the first directory in the (sorted) candidate order — arbitrary, but
///    deterministic.
/// Returns the winning indices; each losing directory is logged and must be
/// skipped entirely by the caller.
pub(super) fn select_design_winners<Id: Ord + Copy>(
    candidates: &[(Id, bool, &Path)],
) -> HashSet<usize> {
    select_design_winners_in(&TreeSource::Dir, candidates)
}

pub(super) fn select_design_winners_in<Id: Ord + Copy>(
    source: &TreeSource<'_>,
    candidates: &[(Id, bool, &Path)],
) -> HashSet<usize> {
    let mut groups: BTreeMap<Id, Vec<usize>> = BTreeMap::new();
    for (index, (id, _, _)) in candidates.iter().enumerate() {
        groups.entry(*id).or_default().push(index);
    }
    let mut winners = HashSet::new();
    for group in groups.values() {
        if let [only] = group.as_slice() {
            winners.insert(*only);
            continue;
        }
        let best = group.iter().copied().max_by_key(|&index| {
            let (_, id_from_header, dir) = candidates[index];
            (id_from_header, source.newest_mtime(dir), std::cmp::Reverse(index))
        });
        let Some(best) = best else {
            continue;
        };
        for &index in group {
            if index != best {
                tracing::warn!(
                    target: "fanta::format",
                    "two design dirs claim one id (a crashed save's leftover): ignoring stale {} in favor of {}",
                    candidates[index].2.display(),
                    candidates[best].2.display(),
                );
            }
        }
        winners.insert(best);
    }
    winners
}

/// The header half of a `components/` scan: every winning directory's def (the
/// `ComponentLibrary` JSON) plus the directories whose `master.fnx` still
/// needs materializing. Split from node reading so the defs can seed the
/// name-reference table BEFORE any design source is decoded.
struct ComponentScan {
    defs: Map<String, Value>,
    sets: Value,
    /// Winning component directories, in def order — the set
    /// [`read_component_masters`] materializes — with the def's expected
    /// root and its key in `defs`.
    winner_dirs: Vec<(PathBuf, Option<NodeId>, String)>,
    /// The (key, name) of each component left out whose `def.json` reads,
    /// so a reference to it by name still resolves.
    unavailable_names: Vec<(String, String)>,
}

/// Scan `components/`: `sets.json` plus one `def.json` per component
/// directory. Node piles are NOT read here — see [`ComponentScan`].
///
/// The `def.json` id is authoritative (dir names are v3 slugs); id-named v2
/// directories whose def somehow lacks an id fall back to the dir name.
///
/// Like [`read_pages`], directories are deduped by component id (a failed
/// slug-changing save can leave the old and the new dir side by side); losing
/// directories contribute neither a def nor nodes — see
/// [`select_design_winners`].
fn scan_components(
    source: &TreeSource<'_>,
    dir: &Path,
    json_override: Option<&JsonSourceOverride<'_>>,
    unavailable: &BTreeSet<PathBuf>,
) -> Result<ComponentScan> {
    struct ComponentDir {
        id: ComponentId,
        id_from_header: bool,
        entry: PathBuf,
        def: Value,
    }
    let comp_dir = dir.join(COMPONENTS_DIR);
    let mut defs = Map::new();
    let mut sets = json!({});
    let mut winner_dirs = Vec::new();
    let mut unavailable_names = Vec::new();
    if source.is_dir(&comp_dir) {
        // v5 keeps a variant set's variants inside its folder beside its
        // `set.json`; v4 kept them flat with every set in `sets.json`.
        let scanned = super::component_dirs::scan_component_dirs_in(source, dir)?;
        let set_files = scanned
            .set_files
            .iter()
            .map(|path| Ok((path.clone(), read_project_json(source, path, json_override)?)))
            .collect::<Result<Vec<_>>>()?;
        sets = super::component_dirs::merge_set_files(&set_files)?;
        let mut candidates: Vec<ComponentDir> = Vec::new();
        let read = in_parallel(&scanned.component_dirs, |entry| {
            read_project_json(source, &entry.join(DEF_JSON), json_override)
        });
        for (entry, def) in scanned.component_dirs.into_iter().zip(read) {
            if unavailable.contains(&entry) {
                // Only this design is left out: a page that names the
                // component still decodes, with an unresolved instance.
                if let Ok(def) = def
                    && let (Some(key), Some(name)) = (
                        def.get("id").and_then(Value::as_str),
                        def.get("name").and_then(Value::as_str),
                    )
                {
                    unavailable_names.push((key.to_owned(), name.to_owned()));
                }
                continue;
            }
            let name = dir_name(&entry)?;
            let def = def?;
            let (id, id_from_header) = match def.get("id").and_then(Value::as_str) {
                Some(key) => {
                    let id = id_from_key(key).map_err(|e| {
                        FormatError::InvalidProjectTree(format!(
                            "component {name}: def.json id is not a ComponentId: {e}"
                        ))
                    })?;
                    (id, true)
                }
                None => {
                    let id = name.parse().map_err(|e| {
                        FormatError::InvalidProjectTree(format!(
                            "component dir {name:?} is not a ComponentId and def.json has no id: {e}"
                        ))
                    })?;
                    (id, false)
                }
            };
            candidates.push(ComponentDir {
                id,
                id_from_header,
                entry,
                def,
            });
        }
        let ranked: Vec<(ComponentId, bool, &Path)> = candidates
            .iter()
            .map(|candidate| {
                (
                    candidate.id,
                    candidate.id_from_header,
                    candidate.entry.as_path(),
                )
            })
            .collect();
        let winners = select_design_winners_in(source, &ranked);
        drop(ranked);
        for (index, candidate) in candidates.into_iter().enumerate() {
            if !winners.contains(&index) {
                continue;
            }
            let expected_root = candidate
                .def
                .get("root")
                .map(|value| {
                    serde_json::from_value::<NodeId>(value.clone()).map_err(|error| {
                        FormatError::InvalidProjectTree(format!(
                            "{}: def.json root is invalid: {error}",
                            candidate.entry.display()
                        ))
                    })
                })
                .transpose()?;
            let key = json_key(&candidate.id)?;
            defs.insert(key.clone(), candidate.def);
            winner_dirs.push((candidate.entry, expected_root, key));
        }
    }
    Ok(ComponentScan {
        defs,
        sets,
        winner_dirs,
        unavailable_names,
    })
}

/// Materialize the master subtrees of a completed [`scan_components`] pass
/// into the shared scene map. Runs after pages so both decode with the same
/// fully-populated reference table. A collecting load leaves out a master
/// that does not decode instead of failing.
#[expect(
    clippy::too_many_arguments,
    reason = "combined loading adds optional exact-byte evidence to the existing reader context"
)]
fn read_component_masters(
    source: &TreeSource<'_>,
    scan: &ComponentScan,
    version: u32,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    source_identities: Option<&mut LoadedSourceIdentities>,
    mut collecting: Option<&mut Collecting>,
) -> Result<()> {
    // wasm has no threads; spawn failure there would abort an otherwise
    // loadable project, so take the serial path outright.
    if cfg!(target_arch = "wasm32") || version < 5 || scan.winner_dirs.len() < 256 {
        return read_component_masters_serial(
            source,
            scan,
            version,
            source_override,
            json_override,
            refs,
            nodes,
            pending_layout,
            source_identities,
            collecting,
        );
    }
    let collect_identities = source_identities.is_some();
    let keep_going = collecting.is_some();
    let decoded = std::thread::scope(|scope| {
        let mut workers = Vec::new();
        let mut spawn_error = None;
        let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let chunk_size = scan.winner_dirs.len().div_ceil(cores);
        for (worker, chunk) in scan.winner_dirs.chunks(chunk_size).enumerate() {
            let spawned = std::thread::Builder::new()
                .name(format!("fanta-master-read-{worker}"))
                .spawn_scoped(scope, move || {
                    let mut decoded = Vec::<Result<DecodedDesign>>::with_capacity(chunk.len());
                    let mut identities = LoadedSourceIdentities::new();
                    for design in chunk {
                        let read = read_component_master(
                            source,
                            design,
                            version,
                            source_override,
                            json_override,
                            refs,
                            collect_identities.then_some(&mut identities),
                        );
                        if let Err(error) = read {
                            if !keep_going {
                                return Err(error);
                            }
                            decoded.push(Err(error));
                            continue;
                        }
                        decoded.push(read);
                    }
                    Ok::<_, FormatError>((decoded, identities))
                });
            match spawned {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    spawn_error = Some(FormatError::InvalidProjectTree(format!(
                        "cannot start component reader: {error}"
                    )));
                    break;
                }
            }
        }
        let mut decoded = Vec::with_capacity(workers.len());
        for worker in workers {
            decoded.push(match worker.join() {
                Ok(result) => result,
                Err(_) => Err(FormatError::InvalidProjectTree(
                    "component reader panicked".into(),
                )),
            });
        }
        if let Some(error) = spawn_error {
            decoded.push(Err(error));
        }
        // Join every worker before returning an error, and select errors by
        // source order rather than the nondeterministic completion order.
        decoded.into_iter().collect::<Result<Vec<_>>>()
    })?;
    let mut source_identities = source_identities;
    let mut reads = Vec::with_capacity(scan.winner_dirs.len());
    for (chunk, identities) in decoded {
        reads.extend(chunk);
        if let Some(source_identities) = &mut source_identities {
            source_identities.extend(identities);
        }
    }
    // Every worker read its whole chunk, so the reads line up with the
    // designs in source order.
    for (design, read) in scan.winner_dirs.iter().zip(reads) {
        add_component_master(nodes, pending_layout, collecting.as_deref_mut(), &design.0, read)?;
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "combined loading adds optional exact-byte evidence to the existing reader context"
)]
fn read_component_masters_serial(
    source: &TreeSource<'_>,
    scan: &ComponentScan,
    version: u32,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    mut source_identities: Option<&mut LoadedSourceIdentities>,
    mut collecting: Option<&mut Collecting>,
) -> Result<()> {
    for design in &scan.winner_dirs {
        let read = read_component_master(
            source,
            design,
            version,
            source_override,
            json_override,
            refs,
            source_identities.as_deref_mut(),
        );
        add_component_master(nodes, pending_layout, collecting.as_deref_mut(), &design.0, read)?;
    }
    Ok(())
}

/// Merge one master's nodes into the scene map, or, in a collecting load,
/// leave out a master that did not decode.
fn add_component_master(
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    collecting: Option<&mut Collecting>,
    entry: &Path,
    read: Result<DecodedDesign>,
) -> Result<()> {
    match (read, collecting) {
        (Ok(design), Some(collecting)) => {
            collecting.own(entry, &design.0);
            merge_design_nodes(nodes, pending_layout, design)
        }
        (Ok(design), None) => merge_design_nodes(nodes, pending_layout, design),
        (Err(error), Some(collecting)) => {
            collecting.leave_out(entry.to_path_buf(), does_not_decode(error));
            Ok(())
        }
        (Err(error), None) => Err(error),
    }
}

fn read_component_master(
    source: &TreeSource<'_>,
    (entry, expected_root, _): &(PathBuf, Option<NodeId>, String),
    version: u32,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    source_identities: Option<&mut LoadedSourceIdentities>,
) -> Result<DecodedDesign> {
    let mut nodes = Map::new();
    let mut pending_layout = BTreeSet::new();
    // A dangling definition can legitimately have no remaining master source.
    let decoded_root = read_design_nodes(
        source,
        entry,
        MASTER_FNX,
        MASTER_IDS,
        version,
        false,
        source_override,
        json_override,
        refs,
        &mut nodes,
        &mut pending_layout,
        source_identities,
    )?;
    if let (Some(expected_root), Some(decoded_root)) = (expected_root, decoded_root)
        && *expected_root != decoded_root
    {
        return Err(FormatError::InvalidProjectTree(format!(
            "{}: def.json root {expected_root} differs from FNX root {decoded_root}",
            entry.display()
        )));
    }
    Ok((nodes, pending_layout))
}

/// Read a design's nodes into the flat scene map. v2 decodes the `.fnx` source
/// and its `.ids` sidecar; the v1 fallback reads the per-node `nodes/` JSON pile
/// (so older project trees still load and upgrade to `.fnx` on the next save).
#[expect(
    clippy::too_many_arguments,
    reason = "internal plumbing fn; a params struct would only rename the seven call-site facts"
)]
fn read_design_nodes(
    source: &TreeSource<'_>,
    design_dir: &Path,
    fnx_name: &str,
    ids_name: &str,
    version: u32,
    required: bool,
    source_override: Option<&FnxSourceOverride<'_>>,
    json_override: Option<&JsonSourceOverride<'_>>,
    refs: &fanta_fnx::RefTable,
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
    source_identities: Option<&mut LoadedSourceIdentities>,
) -> Result<Option<NodeId>> {
    let fnx_path = design_dir.join(fnx_name);
    let source_override = source_override.filter(|source| source.path == fnx_path);
    if source_override.is_none() && !source.is_file(&fnx_path) {
        if let Some(source_identities) = source_identities {
            let sidecar_hash = match source.read(&design_dir.join(ids_name)) {
                Ok(bytes) => Some(Sha256::digest(&bytes).into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            source_identities.insert(
                fnx_path.clone(),
                LoadedSourceIdentity {
                    source_hash: None,
                    sidecar_hash,
                    current: false,
                },
            );
        }
        // Web storage (spec 0007): the design's complete records live in one
        // `nodes.json` beside its SVG; the SVG and CSS are the readable
        // projection (their parsed fields win from T3's hand-edit contract
        // onward).
        let records_path = design_dir.join(super::web::NODES_JSON);
        if source.is_file(&records_path) {
            let Value::Object(records) = read_project_json(source, &records_path, json_override)? else {
                return Err(FormatError::InvalidProjectTree(format!(
                    "{} must be an object keyed by node id",
                    records_path.display()
                )));
            };
            // The design root is the one record whose parent lies outside the
            // record set (a page root has no parent; a component master's
            // parent is its page).
            let mut roots = Vec::new();
            for (key, record) in &records {
                let id = id_from_key::<NodeId>(key).map_err(|error| {
                    FormatError::InvalidProjectTree(format!(
                        "{}: key {key:?}: {error}",
                        records_path.display()
                    ))
                })?;
                pending_layout.remove(&id);
                let parent_inside = record
                    .get("parent")
                    .and_then(Value::as_str)
                    .is_some_and(|parent| records.contains_key(parent));
                if !parent_inside {
                    roots.push(id);
                }
            }
            for (key, record) in records {
                nodes.insert(key, record);
            }
            return Ok(match roots.as_slice() {
                [root] => Some(*root),
                _ => None,
            });
        }

        // No `.fnx`. A `nodes/` dir means either a v1 tree or a v2 design that
        // fell back to per-node JSON (an un-encodable bucket) — read it either
        // way. With neither file present, a `required` design (a page) in a v2
        // tree is corruption (a dropped `.fnx` from a bad merge/partial write),
        // NOT a silently-empty page that the next save would erase forever.
        let nodes_dir = design_dir.join(NODES_DIR);
        if source.is_dir(&nodes_dir) {
            read_nodes_into(source, &nodes_dir, json_override, nodes, pending_layout)?;
            return Ok(None);
        }
        if required && version >= 2 {
            return Err(FormatError::MissingFile {
                name: fnx_path.display().to_string(),
            });
        }
        return Ok(None);
    }
    let text = match source_override {
        Some(source_override) => source_override.source.to_owned(),
        None => source.read_to_string(&fnx_path)?,
    };
    let source_hash = Sha256::digest(text.as_bytes()).into();
    let text = super::styles::joined(&fnx_path, text, |path| source.read_to_string(path))?;
    let mut root = fanta_fnx::parse_doc(&text).map_err(|error| {
        FormatError::InvalidProjectTree(format!("{}: {error}", fnx_path.display()))
    })?;
    let mut identity_current = false;
    let mut sidecar_hash = None;
    let mut minted = BTreeSet::new();
    let sidecar: fanta_fnx::FnxSidecar = match source_override
        .and_then(|source_override| source_override.sidecar)
    {
        Some(sidecar) => reconcile_fnx_sidecar_from_tree(&text, &root, sidecar, &mut minted),
        None => {
            let sidecar_path = design_dir.join(ids_name);
            let bytes =
                if let Some(source) = json_override.filter(|source| source.path == sidecar_path) {
                    Some(serde_json::to_vec(source.value)?)
                } else {
                    match source.read(&sidecar_path) {
                        Ok(bytes) => Some(bytes),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                        Err(error) => return Err(error.into()),
                    }
                };
            if source_identities.is_some() {
                sidecar_hash = bytes.as_deref().map(|bytes| Sha256::digest(bytes).into());
            }
            persisted_fnx_sidecar_from_tree(
                &text,
                &root,
                bytes.as_deref(),
                source_identities.as_ref().map(|_| &mut identity_current),
                &mut minted,
            )
        }
    }
    .map_err(|error| FormatError::InvalidProjectTree(format!("{}: {error}", fnx_path.display())))?;
    if let Some(source_identities) = source_identities {
        source_identities.insert(
            fnx_path.clone(),
            LoadedSourceIdentity {
                source_hash: Some(source_hash),
                sidecar_hash,
                current: identity_current,
            },
        );
    }
    fanta_fnx::desugar_refs(&mut root, refs)
        .map_err(|e| FormatError::InvalidProjectTree(format!("{}: {e}", fnx_path.display())))?;
    let decoded =
        fanta_fnx::nodes_from_tree_owned(root, &sidecar.ids, sidecar.root_parent.as_deref())
            .map_err(|e| FormatError::InvalidProjectTree(format!("{}: {e}", fnx_path.display())))?;
    let decoded_root: NodeId = serde_json::from_value(
        decoded
            .first()
            .and_then(|node| node.get("id"))
            .cloned()
            .ok_or_else(|| {
                FormatError::InvalidProjectTree(format!(
                    "{}: decoded FNX has no root id",
                    fnx_path.display()
                ))
            })?,
    )
    .map_err(|error| {
        FormatError::InvalidProjectTree(format!(
            "{}: invalid FNX root id: {error}",
            fnx_path.display()
        ))
    })?;
    let mut omissions =
        pending_layout_from_nodes(&decoded, (fnx_name == PAGE_FNX).then_some(decoded_root))?;
    // A layer without an id was written by hand or by an agent and no save has
    // solved it yet, so the geometry it states is a guess, not saved geometry.
    omissions.extend(minted);
    for mut node in decoded {
        backfill_required_geometry(&mut node);
        let key = node
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                FormatError::InvalidProjectTree(format!(
                    "{}: decoded node missing id",
                    fnx_path.display()
                ))
            })?
            .to_owned();
        pending_layout.remove(&serde_json::from_value::<NodeId>(Value::String(
            key.clone(),
        ))?);
        nodes.insert(key, node);
    }
    pending_layout.extend(omissions);
    Ok(Some(decoded_root))
}

pub(crate) fn pending_layout_from_nodes(
    nodes: &[Value],
    unsized_root: Option<NodeId>,
) -> Result<BTreeSet<NodeId>> {
    let by_id: BTreeMap<_, _> = nodes
        .iter()
        .filter_map(|node| Some((node.get("id")?.as_str()?, node)))
        .collect();
    let mut pending = BTreeSet::new();
    for node in nodes {
        let identifier: NodeId =
            serde_json::from_value(node.get("id").cloned().ok_or_else(|| {
                FormatError::InvalidProjectTree("source node missing id".into())
            })?)?;
        let missing = |key| node.get(key).is_none_or(Value::is_null);
        let missing_size = match node.get("type").and_then(Value::as_str) {
            Some("text") => missing("local_size"),
            Some("group") => {
                Some(identifier) != unsized_root
                    && node.get("auto_layout").is_some_and(Value::is_object)
                    && missing("clip_size")
                    && missing("local_size")
            }
            _ => false,
        };
        let missing_flow_position = missing("transform")
            && node
                .get("parent")
                .and_then(Value::as_str)
                .and_then(|parent| by_id.get(parent))
                .and_then(|parent| parent.get("auto_layout"))
                .filter(|layout| layout.is_object())
                .is_some_and(|layout| {
                    layout.get("child_layout").and_then(Value::as_bool) == Some(false)
                        || node
                            .get("layout_child")
                            .and_then(|child| child.get("absolute"))
                            .and_then(Value::as_bool)
                            != Some(true)
                });
        if missing_size || missing_flow_position {
            pending.insert(identifier);
        }
    }
    Ok(pending)
}

/// Backfill `local_size` on decoded nodes whose payload struct requires it.
/// `.fnx` source is hand- and agent-editable; an authored `<Text>` (or media /
/// `<Instance>`) element that omits both `local_size` and the `width`/`height`
/// sugar must still reassemble instead of failing the whole design with
/// "missing field `local_size`". Media nodes fall back to their intrinsic
/// `natural_size`; text estimates a box from its style and content; everything
/// else gets a visible placeholder box the user can resize.
/// Replace geometry that is not a finite number. JSON has no NaN/Infinity, so
/// `serde_json` writes a non-finite `f64` as `null`, and a `null` where the schema
/// wants a number fails the whole project on read. Projects written before the
/// importer's guards (`fanta-fig-interop` `read_transform`) carry such values on
/// degenerate Figma nodes. A broken transform becomes identity and a broken size
/// is dropped (an optional size reads as unset; a required one is backfilled).
/// Returns whether anything was repaired.
pub(crate) fn repair_non_finite_geometry(node: &mut Value) -> bool {
    let Some(obj) = node.as_object_mut() else {
        return false;
    };
    fn broken(obj: &Map<String, Value>, key: &str) -> bool {
        obj.get(key).and_then(Value::as_array).is_some_and(|items| {
            !items
                .iter()
                .all(|value| value.as_f64().is_some_and(f64::is_finite))
        })
    }
    let mut repaired = Vec::new();
    if broken(obj, "transform") {
        obj.insert(
            "transform".to_owned(),
            json!([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        );
        repaired.push("transform");
    }
    for key in ["clip_size", "local_size", "natural_size"] {
        if broken(obj, key) {
            obj.remove(key);
            repaired.push(key);
        }
    }
    // A Figma boolean whose bbox fallback had a non-finite size: its rectangle
    // path carries the same nulls. Zero them, leaving an empty shape.
    let mut path_repaired = false;
    if let Some(segments) = obj
        .get_mut("path")
        .and_then(|path| path.get_mut("segments"))
        .and_then(Value::as_array_mut)
    {
        for point in segments
            .iter_mut()
            .filter_map(Value::as_object_mut)
            .flat_map(|segment| segment.values_mut())
            .filter_map(Value::as_array_mut)
        {
            for coordinate in point.iter_mut() {
                if !coordinate.as_f64().is_some_and(f64::is_finite) {
                    *coordinate = json!(0.0);
                    path_repaired = true;
                }
            }
        }
    }
    if path_repaired {
        repaired.push("path");
    }
    if repaired.is_empty() {
        return false;
    }
    let id = obj.get("id").and_then(Value::as_str).unwrap_or("<no id>");
    tracing::warn!(
        target: "fanta::format",
        node = id,
        fields = ?repaired,
        "replaced non-finite geometry"
    );
    true
}

pub(crate) fn backfill_required_geometry(node: &mut Value) {
    repair_non_finite_geometry(node);
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    hug_unsized_axes(obj);
    let needs_local_size = matches!(
        obj.get("type").and_then(Value::as_str),
        Some(
            "text"
                | "bitmap"
                | "video"
                | "audio"
                | "node_graph"
                | "model3d"
                | "ai_artifact"
                | "embed"
        )
    );
    if needs_local_size && !obj.get("local_size").is_some_and(|v| !v.is_null()) {
        let natural = obj
            .get("natural_size")
            .and_then(Value::as_array)
            .and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]))
            .filter(|[w, h]| *w >= 1.0 && *h >= 1.0);
        let stated = stated_sides(obj);
        let size = if obj.get("type").and_then(Value::as_str) == Some("text") {
            if let [Some(_), None] = stated {
                // Text given a width wraps in it and grows down.
                obj.entry("auto_resize").or_insert(json!("height"));
            }
            estimate_text_box(obj, stated[0])
        } else {
            match (natural, stated) {
                (Some([width, height]), [Some(side), None]) => [side, side * height / width],
                (Some([width, height]), [None, Some(side)]) => [side * width / height, side],
                (natural, _) => natural.unwrap_or([200.0, 100.0]),
            }
        };
        obj.insert("local_size".to_owned(), json!(with_stated(size, stated)));
    }
    // A source may leave an image's pixel size out (spec 0015 R4): the node's
    // own size stands in until a host reads the file's.
    if matches!(
        obj.get("type").and_then(Value::as_str),
        Some("bitmap" | "video")
    ) && obj.get("natural_size").is_none_or(Value::is_null)
        && let Some([width, height]) = obj
            .get("local_size")
            .and_then(Value::as_array)
            .and_then(|size| Some([size.first()?.as_f64()?, size.get(1)?.as_f64()?]))
    {
        let pixels = |length: f64| length.round().max(1.0) as u32;
        obj.insert(
            "natural_size".to_owned(),
            json!([pixels(width), pixels(height)]),
        );
    }
}

/// A lone `width` or `height`, which `fanta-fnx` folds into no size.
fn stated_sides(obj: &Map<String, Value>) -> [Option<f64>; 2] {
    ["width", "height"].map(|key| {
        obj.get(key)
            .and_then(Value::as_f64)
            .filter(|length| length.is_finite())
    })
}

fn with_stated(size: [f64; 2], stated: [Option<f64>; 2]) -> [f64; 2] {
    [stated[0].unwrap_or(size[0]), stated[1].unwrap_or(size[1])]
}

/// The box of an instance whose source gives no size and whose component has
/// none, or is not there.
const UNSIZED_INSTANCE: [f64; 2] = [200.0, 100.0];

#[cfg(feature = "native")]
pub(crate) fn unsized_instance(node: &Value) -> Value {
    json!(with_stated(
        UNSIZED_INSTANCE,
        node.as_object().map(stated_sides).unwrap_or_default()
    ))
}

/// Give every instance written without a size its component's, on each side
/// the source leaves out.
fn size_unsized_instances(
    nodes: &mut Map<String, Value>,
    defs: &Map<String, Value>,
    sets: &Value,
) {
    let sized = |node: &Value| {
        ["clip_size", "local_size"]
            .into_iter()
            .find_map(|key| node.get(key).filter(|size| !size.is_null()).cloned())
    };
    let sizes: Vec<(String, Value)> = nodes
        .iter()
        .filter(|(_, node)| {
            node.get("type").and_then(Value::as_str) == Some("instance") && sized(node).is_none()
        })
        .map(|(id, node)| {
            let component = node.get("component").and_then(Value::as_str);
            let size = component
                .and_then(|id| {
                    defs.get(id)
                        .or_else(|| defs.get(sets.get(id)?.get("default_variant")?.as_str()?))
                })
                .and_then(|def| nodes.get(def.get("root")?.as_str()?))
                .and_then(sized)
                .and_then(|size| serde_json::from_value(size).ok())
                .unwrap_or(UNSIZED_INSTANCE);
            let stated = node.as_object().map(stated_sides).unwrap_or_default();
            (id.clone(), json!(with_stated(size, stated)))
        })
        .collect();
    for (id, size) in sizes {
        if let Some(node) = nodes.get_mut(&id).and_then(Value::as_object_mut) {
            node.insert("local_size".to_owned(), size);
        }
    }
}

/// An auto-layout frame written without a size fits its content on each axis
/// the source says nothing about: fixed at no size, it would be zero pixels.
fn hug_unsized_axes(obj: &mut Map<String, Value>) {
    let states = |key: &str| obj.get(key).is_some_and(|value| !value.is_null());
    if obj.get("type").and_then(Value::as_str) != Some("group")
        || states("clip_size")
        || states("local_size")
    {
        return;
    }
    let stated = stated_sides(obj);
    let Some(layout) = obj.get_mut("auto_layout").and_then(Value::as_object_mut) else {
        return;
    };
    let axes = if layout.get("mode").and_then(Value::as_str) == Some("vertical") {
        ["counter_sizing", "primary_sizing"]
    } else {
        ["primary_sizing", "counter_sizing"]
    };
    for (axis, stated) in axes.into_iter().zip(stated) {
        if stated.is_none() && layout.get(axis).is_none_or(Value::is_null) {
            layout.insert(axis.to_owned(), json!("hug"));
        }
    }
    if stated.iter().any(Option::is_some) {
        obj.insert(
            "clip_size".to_owned(),
            json!(with_stated([0.0; 2], stated)),
        );
    }
}

/// A crude but stable text-box estimate from the node's own style + content:
/// wide enough for the longest line at ~0.6em per character, tall enough for
/// every line at the style's line height. Only used when the source omitted
/// the size entirely; the canvas layout takes over once the node is edited.
fn estimate_text_box(obj: &Map<String, Value>, width: Option<f64>) -> [f64; 2] {
    let size_px = obj
        .get("style")
        .and_then(|s| s.get("size_px"))
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(16.0);
    let line_height = obj
        .get("style")
        .and_then(|s| s.get("line_height"))
        .and_then(Value::as_f64)
        .filter(|l| l.is_finite() && *l > 0.0)
        .unwrap_or(1.2);
    let content = obj.get("content").and_then(Value::as_str).unwrap_or("");
    let widths = || {
        content
            .lines()
            .map(|line| (line.chars().count() as f64 * size_px * 0.6).max(size_px))
    };
    let lines: f64 = match width.filter(|width| *width > 0.0) {
        Some(width) => widths().map(|line| (line / width).ceil()).sum(),
        None => content.lines().count() as f64,
    };
    let lines = lines.max(1.0);
    [
        widths().fold(size_px, f64::max),
        lines * size_px * line_height,
    ]
}

pub(super) fn reconcile_fnx_sidecar(
    _fnx_path: &Path,
    source: &str,
    sidecar: &fanta_fnx::FnxSidecar,
) -> Result<fanta_fnx::FnxSidecar> {
    let root = fanta_fnx::parse_doc(source)
        .map_err(|error| FormatError::InvalidProjectTree(error.to_string()))?;
    reconcile_fnx_sidecar_from_tree(source, &root, sidecar, &mut BTreeSet::new())
}

fn reconcile_fnx_sidecar_from_tree(
    source: &str,
    root: &fanta_fnx::FnxElement,
    sidecar: &fanta_fnx::FnxSidecar,
    minted: &mut BTreeSet<NodeId>,
) -> Result<fanta_fnx::FnxSidecar> {
    let mut identity_generator: Option<([u8; 32], u64, HashSet<String>)> = None;
    fanta_fnx::reconcile_sidecar_from_tree(root, sidecar, || {
        // Most loads preserve every identity. Hashing the whole source and
        // copying its ids only helps when reconciliation must mint a new id.
        let (seed, ordinal, used_ids) = identity_generator.get_or_insert_with(|| {
            let mut seed_hasher = Sha256::new();
            seed_hasher.update(b"fanta-fnx-node-ids-v2");
            seed_hasher.update((source.len() as u64).to_le_bytes());
            seed_hasher.update(source.as_bytes());
            for entry in &sidecar.ids {
                seed_hasher.update((entry.id.len() as u64).to_le_bytes());
                seed_hasher.update(entry.id.as_bytes());
            }
            (
                seed_hasher.finalize().into(),
                sidecar.ids.len() as u64,
                sidecar.ids.iter().map(|entry| entry.id.clone()).collect(),
            )
        });
        loop {
            let mut id_hasher = Sha256::new();
            id_hasher.update(*seed);
            id_hasher.update(ordinal.to_le_bytes());
            *ordinal += 1;
            let digest = id_hasher.finalize();
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&digest[..16]);
            let node_id = NodeId::from_u128(u128::from_be_bytes(bytes));
            let id = node_id.0.to_string();
            if used_ids.insert(id.clone()) {
                minted.insert(node_id);
                break id;
            }
        }
    })
    .map_err(|error| FormatError::InvalidProjectTree(error.to_string()))
}

pub(super) fn read_fnx_sidecar(
    source_path: &Path,
    source: &str,
    sidecar_path: &Path,
) -> Result<fanta_fnx::FnxSidecar> {
    let bytes = match std::fs::read(sidecar_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    persisted_fnx_sidecar(source, bytes.as_deref()).map_err(|error| {
        FormatError::InvalidProjectTree(format!("{}: {error}", source_path.display()))
    })
}

pub(crate) fn persisted_fnx_sidecar(
    source: &str,
    bytes: Option<&[u8]>,
) -> Result<fanta_fnx::FnxSidecar> {
    let root = fanta_fnx::parse_doc(source)
        .map_err(|error| FormatError::InvalidProjectTree(error.to_string()))?;
    persisted_fnx_sidecar_from_tree(source, &root, bytes, None, &mut BTreeSet::new())
}

fn persisted_fnx_sidecar_from_tree(
    source: &str,
    root: &fanta_fnx::FnxElement,
    bytes: Option<&[u8]>,
    mut identity_current: Option<&mut bool>,
    minted: &mut BTreeSet<NodeId>,
) -> Result<fanta_fnx::FnxSidecar> {
    let persisted = bytes
        .ok_or_else(|| FormatError::InvalidProjectTree("missing identity sidecar".into()))
        .and_then(|bytes| {
            serde_json::from_slice::<fanta_fnx::FnxSidecar>(bytes).map_err(|error| {
                FormatError::InvalidProjectTree(format!("invalid identity sidecar: {error}"))
            })
        });
    let result = persisted
        .as_ref()
        .map_err(|error| error.to_string())
        .and_then(|sidecar| {
            if sidecar.ids.iter().any(|entry| {
                id_from_key::<NodeId>(&entry.id).is_err()
                    || (!entry.index.is_null() && !entry.index.is_number())
            }) || sidecar
                .root_parent
                .as_ref()
                .is_some_and(|parent| id_from_key::<NodeId>(parent).is_err())
            {
                return Err("invalid node identity or sibling order in identity sidecar".into());
            }
            let matches = parsed_tree_matches_sidecar(root, sidecar);
            if let Some(current) = &mut identity_current {
                **current = matches;
            }
            if matches {
                return Ok(sidecar.clone());
            }
            reconcile_fnx_sidecar_from_tree(source, root, sidecar, minted)
                .map_err(|error| error.to_string())
        });
    match result {
        Ok(sidecar) => Ok(sidecar),
        Err(error) => {
            // Modern source pins every identity itself. Reconstruct its order
            // from nesting rather than letting a damaged compatibility file
            // make the whole project unopenable or invent legacy identities.
            fn has_explicit_id(element: &fanta_fnx::FnxElement) -> bool {
                element
                    .attrs
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id_from_key::<NodeId>(id).is_ok())
            }
            fn has_explicit_ids(element: &fanta_fnx::FnxElement) -> bool {
                has_explicit_id(element) && element.children.iter().all(has_explicit_ids)
            }
            // The older layout has no sidecar and pins ids inline: an element
            // added by hand gets a minted id, as it would with a sidecar.
            let inline_identities = bytes.is_none() && has_explicit_id(root);
            if !inline_identities && !has_explicit_ids(root) {
                return Err(FormatError::InvalidProjectTree(format!(
                    "{error}; restore the sidecar for source without explicit node IDs"
                )));
            }
            let root_parent = persisted
                .ok()
                .and_then(|sidecar| sidecar.root_parent)
                .filter(|parent| id_from_key::<NodeId>(parent).is_ok());
            reconcile_fnx_sidecar_from_tree(
                source,
                root,
                &fanta_fnx::FnxSidecar {
                    root_parent,
                    ids: Vec::new(),
                },
                minted,
            )
        }
    }
}

fn parsed_tree_matches_sidecar(
    root: &fanta_fnx::FnxElement,
    sidecar: &fanta_fnx::FnxSidecar,
) -> bool {
    // Parsing already validated every attribute and desugared geometry. Only
    // exact modern identity fingerprints can replace the indexer's second
    // source scan; legacy or repaired sidecars remain unverified for saving.
    let mut pending = vec![(root, None)];
    let mut identities = HashSet::with_capacity(sidecar.ids.len());
    let mut position = 0usize;
    while let Some((element, parent)) = pending.pop() {
        let Some(entry) = sidecar.ids.get(position) else {
            return false;
        };
        if element.attrs.get("id").and_then(Value::as_str) != Some(entry.id.as_str())
            || entry.tag.as_deref() != Some(element.tag.as_str())
            || entry.name.as_deref() != element.attrs.get("name").and_then(Value::as_str)
            || entry.parent_index != parent
            || !identities.insert(entry.id.as_str())
        {
            return false;
        }
        let Ok(parent) = u32::try_from(position) else {
            return false;
        };
        pending.extend(
            element
                .children
                .iter()
                .rev()
                .map(|child| (child, Some(parent))),
        );
        position += 1;
    }
    position == sidecar.ids.len()
}

/// Read every `<node-id>.json` in `nodes_dir` into the flat scene map, keyed
/// by the id's serde form. The filename is the id of record.
fn read_nodes_into(
    source: &TreeSource<'_>,
    nodes_dir: &Path,
    json_override: Option<&JsonSourceOverride<'_>>,
    nodes: &mut Map<String, Value>,
    pending_layout: &mut BTreeSet<NodeId>,
) -> Result<()> {
    if !source.is_dir(nodes_dir) {
        return Ok(());
    }
    for path in source.sorted_entries(nodes_dir)? {
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let id: NodeId = stem.parse().map_err(|e| {
            FormatError::InvalidProjectTree(format!("node file {stem:?} is not a NodeId: {e}"))
        })?;
        pending_layout.remove(&id);
        nodes.insert(json_key(&id)?, read_project_json(source, &path, json_override)?);
    }
    Ok(())
}

/// Media the designs link by project path (ADR 0033), as one load resolved
/// them.
#[derive(Default)]
pub(super) struct LinkedMedia {
    /// The bytes of each linked file the load read.
    bytes: BTreeMap<AssetId, Vec<u8>>,
    /// The project-relative paths of those files.
    files: BTreeSet<PathBuf>,
    /// The path each linked asset was read from, or stands for when it was
    /// not read.
    pub(super) paths: BTreeMap<AssetId, String>,
}

/// Resolve every `asset` that names a file by its project-relative path:
/// read the file, give it the id its path and content mint, and record the
/// path in the asset library, from which a save writes the link back
/// (ADR 0033). A path that leaves the project is never read, and a file
/// that cannot be read, or is not an image, video or sound by both its
/// extension and its content, keeps a placeholder id made from its path, so
/// the link survives a save. Each is a finding; none fails the load. Without
/// `read_files` every link gets its placeholder.
fn resolve_linked_media(
    source: &TreeSource<'_>,
    dir: &Path,
    nodes: &mut Map<String, Value>,
    library: Option<&mut Value>,
    read_files: bool,
    mut findings: Option<&mut Vec<SourceDiagnostic>>,
) -> Result<LinkedMedia> {
    use super::diagnostic::{ASSET_DAMAGED, REF_ASSET_OUTSIDE_PROJECT, REF_MISSING_ASSET};
    use super::media::{
        for_each_asset_reference, is_asset_id, is_linkable_media, library_kind, linked_asset_id,
        linked_path, placeholder_asset_id,
    };

    let Some(Value::Object(library)) = library else {
        return Err(FormatError::InvalidProjectTree(
            "doc/asset_library.json must contain an object".into(),
        ));
    };
    // The library holds the links this load finds, so a file no design
    // links any more drops out of it.
    let mut described = BTreeMap::new();
    library.retain(|_, entry| {
        let Some(path) = entry.get("path").and_then(Value::as_str) else {
            return true;
        };
        if let Ok(asset) = serde_json::from_value::<fanta_doc::ProjectAsset>(entry.clone()) {
            described.insert(path.to_owned(), asset);
        }
        false
    });

    let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (key, node) in nodes.iter_mut() {
        for_each_asset_reference(node, &mut |asset| {
            if let Some(value) = asset.as_str()
                && !is_asset_id(value)
            {
                users
                    .entry(value.to_owned())
                    .or_default()
                    .insert(key.clone());
            }
        });
    }
    let mut linked = LinkedMedia::default();
    let mut ids = BTreeMap::new();
    for (value, keys) in &users {
        let relative = linked_path(value);
        let read = match &relative {
            Some(relative) if read_files => source.read_contained(dir, relative).map_err(Some),
            _ => Err(None),
        };
        let id = match read {
            // Only media loads: any other file a design names, such as `.env`
            // or `.git/config`, must never reach a copy or an export.
            Ok(Some(bytes)) if is_linkable_media(value, &bytes) => {
                let id = linked_asset_id(value, &bytes);
                linked.bytes.entry(id).or_insert(bytes);
                linked.files.extend(relative);
                id
            }
            unread => {
                if let Some(findings) = findings.as_deref_mut()
                    && read_files
                {
                    for key in keys {
                        let (display, label) = node_label(nodes, key);
                        let file = relative
                            .as_ref()
                            .map(|relative| relative.to_string_lossy().replace('\\', "/"));
                        let finding = match (file, &unread) {
                            (Some(file), Ok(Some(_))) => SourceDiagnostic::error(
                                ASSET_DAMAGED,
                                format!(
                                    "{label} links {file}, which is not an image, video or sound file with a matching extension; it is not loaded, and the node shows a placeholder"
                                ),
                            )
                            .in_file(file),
                            (Some(file), Err(Some(error))) => {
                                let problem = if error.kind() == std::io::ErrorKind::NotFound {
                                    "which is not in the project".to_owned()
                                } else {
                                    format!("which cannot be read ({error})")
                                };
                                SourceDiagnostic::error(
                                    REF_MISSING_ASSET,
                                    format!(
                                        "{label} links {file}, {problem}; it shows a placeholder until the file is back"
                                    ),
                                )
                                .in_file(file)
                            }
                            _ => SourceDiagnostic::error(
                                REF_ASSET_OUTSIDE_PROJECT,
                                format!(
                                    "{label} links {value:?}, which is not a file inside the project; it is not read, and the node shows a placeholder"
                                ),
                            ),
                        };
                        findings.push(finding.for_node(display));
                    }
                }
                placeholder_asset_id(value)
            }
        };
        ids.insert(value.clone(), serde_json::to_value(id)?);
        linked.paths.entry(id).or_insert_with(|| value.clone());
    }
    if ids.is_empty() {
        return Ok(linked);
    }
    for node in nodes.values_mut() {
        for_each_asset_reference(node, &mut |asset| {
            if let Some(id) = asset.as_str().and_then(|value| ids.get(value)) {
                *asset = id.clone();
            }
        });
    }
    for (id, path) in &linked.paths {
        let asset = described
            .remove(path)
            .unwrap_or_else(|| fanta_doc::ProjectAsset {
                name: Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
                kind: library_kind(linked.bytes.get(id).map(Vec::as_slice)),
                path: Some(path.clone()),
            });
        library.insert(json_key(id)?, serde_json::to_value(asset)?);
    }
    Ok(linked)
}

/// Give an element written without a `name`, which the source allows, the
/// name a new node of its kind gets. It runs after linked media resolve,
/// because the kind is read from the decoded payload; a payload that does
/// not decode is left for the document decode to report.
fn name_unnamed_nodes(nodes: &mut Map<String, Value>) {
    for node in nodes.values_mut() {
        if let Some(object) = node.as_object_mut()
            && !object.contains_key("name")
            && let Ok(data) =
                serde_json::from_value::<fanta_doc::NodeData>(Value::Object(object.clone()))
        {
            object.insert("name".to_owned(), Value::from(data.default_name()));
        }
    }
}

/// Whether a decoded node holds what only the full reader resolves: an
/// `asset` that links a file by path, or no `name`.
#[cfg(feature = "native")]
pub(crate) fn needs_full_reader(node: &mut Value) -> bool {
    let mut linked = false;
    super::media::for_each_asset_reference(node, &mut |asset| {
        linked |= asset
            .as_str()
            .is_some_and(|value| !super::media::is_asset_id(value));
    });
    linked || node.get("name").is_none()
}

/// A node as a finding names it: its `n_…` id, and that id with its name.
fn node_label(nodes: &Map<String, Value>, key: &str) -> (String, String) {
    let display = id_from_key::<NodeId>(key).map_or_else(|_| key.to_owned(), |id| id.to_string());
    let name = nodes
        .get(key)
        .and_then(|node| node.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let label = format!("{display} \"{name}\"");
    (display, label)
}

/// A file in the `assets/` store that the collecting load could not use as
/// it is (spec 0015 R5, R6).
enum AssetProblem {
    /// Not in the index: loaded, and the next save lists it.
    Unindexed(PathBuf),
    /// Its bytes differ from its index record: not loaded.
    Damaged(AssetId, PathBuf),
    /// A symbolic link that resolves outside the project: never read, as
    /// spec 0015 R3 has it for linked paths, so a project cannot pull a file
    /// from elsewhere on the disk into what it exports.
    Outside(AssetId, PathBuf),
    /// Listed in the index, with no file.
    Missing(AssetId),
}

/// Findings for the asset files the collecting load could not use, each
/// naming the nodes that paint the asset.
fn asset_findings(
    dir: &Path,
    nodes: &mut Map<String, Value>,
    problems: Vec<AssetProblem>,
) -> Vec<SourceDiagnostic> {
    use super::diagnostic::{ASSET_DAMAGED, ASSET_UNINDEXED, REF_MISSING_ASSET};
    let file_name = |path: &Path| {
        path.strip_prefix(dir)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let keys: BTreeSet<String> = problems
        .iter()
        .filter_map(|problem| match problem {
            AssetProblem::Damaged(id, _)
            | AssetProblem::Outside(id, _)
            | AssetProblem::Missing(id) => json_key(id).ok(),
            AssetProblem::Unindexed(_) => None,
        })
        .collect();
    let mut users: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if !keys.is_empty() {
        for (key, node) in nodes.iter_mut() {
            super::media::for_each_asset_reference(node, &mut |asset| {
                if let Some(asset) = asset.as_str().filter(|asset| keys.contains(*asset)) {
                    users
                        .entry(asset.to_owned())
                        .or_default()
                        .insert(key.clone());
                }
            });
        }
    }
    let mut findings = Vec::new();
    for problem in problems {
        let (id, code, file, message) = match problem {
            AssetProblem::Unindexed(path) => {
                let file = file_name(&path);
                findings.push(
                    SourceDiagnostic::warning(
                        ASSET_UNINDEXED,
                        format!(
                            "{file} is not listed in assets/index.json; it is loaded, and the next save lists it"
                        ),
                    )
                    .in_file(file),
                );
                continue;
            }
            AssetProblem::Damaged(id, path) => {
                let file = file_name(&path);
                let message = format!(
                    "{file} does not match its record in assets/index.json, so it is not loaded, and a save leaves it as it is"
                );
                (id, ASSET_DAMAGED, file, message)
            }
            AssetProblem::Outside(id, path) => {
                let file = file_name(&path);
                let message = format!(
                    "{file} links to a file outside the project, so it is not read, and a save leaves it as it is"
                );
                (id, ASSET_DAMAGED, file, message)
            }
            AssetProblem::Missing(id) => (
                id,
                REF_MISSING_ASSET,
                "assets/index.json".to_owned(),
                format!("asset {id} is listed in assets/index.json but its file is missing"),
            ),
        };
        match json_key(&id).ok().and_then(|key| users.get(&key)) {
            Some(keys) => {
                for key in keys {
                    let (display, label) = node_label(nodes, key);
                    findings.push(
                        SourceDiagnostic::error(
                            code,
                            format!("{message}; {label} shows a placeholder"),
                        )
                        .in_file(file.clone())
                        .for_node(display),
                    );
                }
            }
            None => findings.push(SourceDiagnostic::error(code, message).in_file(file)),
        }
    }
    findings
}

/// Scan `assets/**` and parse each filename stem back into an [`AssetId`].
/// Family folder and extension are projections only; files whose stem isn't an
/// id (OS noise like `.DS_Store`) are skipped with a warning.
fn read_assets(
    source: &TreeSource<'_>,
    dir: &Path,
    json_override: Option<&JsonSourceOverride<'_>>,
    mut loaded_files: Option<&mut LoadedFileHashes>,
    // Files a design links by path: they are the link's, and the store's
    // index does not speak for them.
    linked: &BTreeSet<PathBuf>,
    // Where a file the load cannot use goes; `None` fails the read on it.
    mut problems: Option<&mut Vec<AssetProblem>>,
) -> Result<BTreeMap<AssetId, Vec<u8>>> {
    let mut assets = BTreeMap::new();
    let assets_dir = dir.join(ASSETS_DIR);
    let linked: BTreeSet<PathBuf> = linked.iter().map(|relative| dir.join(relative)).collect();
    if source.is_dir(&assets_dir) {
        let index_path = assets_dir.join(super::media::ASSET_INDEX_FILE);
        let index = match json_override.filter(|override_| override_.path == index_path) {
            Some(override_) => Some(super::media::read_asset_index(&serde_json::to_vec(
                override_.value,
            )?)?),
            None => {
                let bytes = source
                    .is_file(&index_path)
                    .then(|| source.read(&index_path))
                    .transpose()?;
                if let Some(files) = &mut loaded_files {
                    files.insert(
                        index_path,
                        bytes.as_deref().map(|bytes| Sha256::digest(bytes).into()),
                    );
                }
                bytes
                    .map(|bytes| super::media::read_asset_index(&bytes))
                    .transpose()?
            }
        };
        let mut present = BTreeSet::new();
        collect_assets(
            source,
            dir,
            &assets_dir,
            &mut assets,
            &mut present,
            index.as_ref(),
            loaded_files,
            &linked,
            problems.as_deref_mut(),
        )?;
        if let Some(index) = index {
            match problems {
                Some(problems) => {
                    problems.extend(index.missing(&present).map(AssetProblem::Missing))
                }
                None => index.verify_complete(&assets)?,
            }
        }
    }
    Ok(assets)
}

/// Read the asset files under `dir`, in the project at `root`, into
/// `assets`, noting every id found in `present`, the files left out because
/// they do not verify or link out of the project included.
#[expect(
    clippy::too_many_arguments,
    reason = "internal recursion over one reader context"
)]
fn collect_assets(
    source: &TreeSource<'_>,
    root: &Path,
    dir: &Path,
    assets: &mut BTreeMap<AssetId, Vec<u8>>,
    present: &mut BTreeSet<AssetId>,
    index: Option<&super::media::AssetIndex>,
    mut loaded_files: Option<&mut LoadedFileHashes>,
    linked: &BTreeSet<PathBuf>,
    mut problems: Option<&mut Vec<AssetProblem>>,
) -> Result<()> {
    for path in source.sorted_entries(dir)? {
        if source.is_dir(&path) {
            collect_assets(
                source,
                root,
                &path,
                assets,
                present,
                index,
                loaded_files.as_deref_mut(),
                linked,
                problems.as_deref_mut(),
            )?;
            continue;
        }
        if path.parent() == Some(dir)
            && path
                .file_name()
                .is_some_and(|name| name == super::media::ASSET_INDEX_FILE)
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(id) = stem.parse::<AssetId>() else {
            tracing::warn!(path = %path.display(), "skipping non-asset file in assets/");
            continue;
        };
        let read = source.read_contained(root, path.strip_prefix(root).unwrap_or(&path))?;
        if !present.insert(id) {
            return Err(FormatError::InvalidProjectTree(format!(
                "duplicate asset id {id} at {}",
                path.display()
            )));
        }
        let Some(bytes) = read else {
            match problems.as_deref_mut() {
                Some(problems) => problems.push(AssetProblem::Outside(id, path)),
                None => {
                    return Err(FormatError::InvalidProjectTree(format!(
                        "{} links to a file outside the project, which is not read",
                        path.display()
                    )));
                }
            }
            continue;
        };
        if let Some(index) = index {
            let linked = linked.contains(&path);
            match (index.matches(id, &bytes), problems.as_deref_mut()) {
                (Some(true), _) => {}
                // A linked file is the link's, which loads it under its own
                // id: no save lists it.
                _ if linked => continue,
                (None, Some(problems)) => problems.push(AssetProblem::Unindexed(path.clone())),
                (Some(false), Some(problems)) => {
                    problems.push(AssetProblem::Damaged(id, path));
                    continue;
                }
                (_, None) => index.verify_entry(id, &bytes)?,
            }
        }
        if let Some(files) = &mut loaded_files {
            files.insert(path, Some(Sha256::digest(&bytes).into()));
        }
        assets.insert(id, bytes);
    }
    Ok(())
}

/// Final path component as UTF-8, or an [`FormatError::InvalidProjectTree`].
fn dir_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("non-UTF-8 directory name: {}", path.display()))
        })
}

// ---- source resolvers -------------------------------------------------------
//
// v3 directory names are slugs, so the editor can no longer derive a design's
// source path from its id. These resolvers scan the design directories and
// take identity from the JSON headers (`page.json` "id" / `def.json`), falling
// back to the v2 dir-name-as-id convention, so callers never need to know the
// slug rules.

/// The design a project `.fnx` source belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopedDesign {
    Page(NodeId),
    Component(ComponentId),
}

/// The identity of the page directory at `design_dir`: `page.json`'s `"id"`
/// (v3), or the directory name parsed as a `NodeId` (v2). `None` when neither
/// yields an id.
pub fn page_id_of_dir(design_dir: &Path) -> Option<NodeId> {
    let header: Option<Value> = std::fs::read_to_string(design_dir.join(PAGE_JSON))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    if let Some(id) = header
        .as_ref()
        .and_then(|header| header.get("id"))
        .and_then(Value::as_str)
    {
        return id.parse().ok();
    }
    design_dir
        .file_name()?
        .to_str()?
        .parse()
        .ok()
        .or_else(|| sidecar_root_id(design_dir))
}

/// The page root id recovered from the `.ids` sidecar (its pre-order first
/// entry IS the design root) — the identity of last resort when a hand-edited
/// `page.json` dropped the `id` and the dir is a v3 slug.
fn sidecar_root_id(design_dir: &Path) -> Option<NodeId> {
    sidecar_root_id_in(&TreeSource::Dir, design_dir)
}

fn sidecar_root_id_in(source: &TreeSource<'_>, design_dir: &Path) -> Option<NodeId> {
    let sidecar: fanta_fnx::FnxSidecar = source
        .read_to_string(&design_dir.join(PAGE_IDS))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    let root = sidecar.ids.first()?;
    id_from_key(&root.id).ok()
}

/// The identity of the component directory at `design_dir`: `def.json`'s `id`
/// (authoritative), or the directory name parsed as a `ComponentId` (v2).
pub fn component_id_of_dir(design_dir: &Path) -> Option<ComponentId> {
    let def: Option<Value> = std::fs::read_to_string(design_dir.join(DEF_JSON))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    if let Some(key) = def
        .as_ref()
        .and_then(|def| def.get("id"))
        .and_then(Value::as_str)
    {
        return id_from_key(key).ok();
    }
    design_dir.file_name()?.to_str()?.parse().ok()
}

fn locate_design_source<Id: Copy + PartialEq>(
    designs_dir: &Path,
    fnx_name: &str,
    web_name: &str,
    target: Id,
    id_of_dir: impl Fn(&Path) -> Option<Id>,
) -> Option<PathBuf> {
    let entries = std::fs::read_dir(designs_dir).ok()?;
    for entry in entries.flatten() {
        let design_dir = entry.path();
        if !design_dir.is_dir() {
            continue;
        }
        if id_of_dir(&design_dir) == Some(target) {
            // FNX first (spec 0015 R10); a web-storage project not saved
            // since has only the SVG.
            for name in [fnx_name, web_name] {
                let path = design_dir.join(name);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Find the readable source of `page` under `project_root` — `page.fnx`, or
/// `page.svg` in a web-storage project not saved since — whatever the page's
/// directory is named (v3 slug or v2 id). `None` when the page has no source
/// file on disk.
pub fn locate_page_source(project_root: &Path, page: NodeId) -> Option<PathBuf> {
    locate_design_source(
        &project_root.join(PAGES_DIR),
        PAGE_FNX,
        crate::project::web::PAGE_SVG,
        page,
        page_id_of_dir,
    )
}

/// Find the readable source of `component` — `master.fnx`, or `master.svg`
/// in a web-storage project not saved since — whatever the component's
/// directory is named (v3 slug or v2 id), standalone or a variant inside its
/// set's folder (v5).
pub fn locate_master_source(project_root: &Path, component: ComponentId) -> Option<PathBuf> {
    let dir = super::component_dirs::scan_component_dirs(project_root)
        .ok()?
        .component_dirs
        .into_iter()
        .find(|dir| component_id_of_dir(dir) == Some(component))?;
    [MASTER_FNX, crate::project::web::MASTER_SVG]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// Resolve which project and design a `.fnx` source path belongs to.
///
/// Given a path ending in `pages/<dir>/page.fnx` or
/// `components/<dir>/master.fnx`, returns the project root and the design's
/// id, read from the adjacent header (`page.json` / `def.json`) with the v2
/// dir-name fallback. `None` when the path has the wrong shape, the root is
/// not a project directory, or no id can be resolved.
pub fn page_scope_of_source(path: &Path) -> Option<(PathBuf, ScopedDesign)> {
    let file_name = path.file_name()?.to_str()?;
    let design_dir = path.parent()?;
    let mut designs_dir = design_dir.parent()?;
    let page_source = file_name == PAGE_FNX || file_name == crate::project::web::PAGE_SVG;
    let master_source = file_name == MASTER_FNX || file_name == crate::project::web::MASTER_SVG;
    // A variant's master sits one folder deeper, in its set's folder (v5).
    if master_source
        && designs_dir.join(SET_JSON).is_file()
        && let Some(components) = designs_dir.parent()
        && components
            .file_name()
            .is_some_and(|name| name == COMPONENTS_DIR)
    {
        designs_dir = components;
    }
    let designs_dir_name = designs_dir.file_name()?.to_str()?;
    let project_root = designs_dir.parent()?;
    let design = if designs_dir_name == PAGES_DIR && page_source {
        ScopedDesign::Page(page_id_of_dir(design_dir)?)
    } else if designs_dir_name == COMPONENTS_DIR && master_source {
        ScopedDesign::Component(component_id_of_dir(design_dir)?)
    } else {
        return None;
    };
    if !is_project_dir(project_root) {
        return None;
    }
    Some((project_root.to_path_buf(), design))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanta_doc::node::{CanvasNode, GroupNode, NodeData, VectorNode};
    use fanta_doc::{Color, IndexKey, UnitInterval};

    fn large_master_fixture() -> std::result::Result<
        (tempfile::TempDir, ComponentScan, Vec<NodeId>, NodeId),
        Box<dyn std::error::Error>,
    > {
        let directory = tempfile::tempdir()?;
        let duplicate = NodeId::new();
        let mut roots = Vec::new();
        let mut winner_dirs = Vec::new();
        for index in 0..260 {
            let design = directory.path().join(format!("master-{index:04}"));
            std::fs::create_dir(&design)?;
            let root = NodeId::new();
            roots.push(root);
            winner_dirs.push((design.clone(), Some(root), format!("{index}")));
            if index == 259 {
                continue;
            }
            let text = if matches!(index, 64 | 130 | 195) {
                duplicate
            } else {
                NodeId::new()
            };
            let size = if index % 3 == 0 || matches!(index, 130 | 195) {
                " local_size={[20, 10]}"
            } else {
                ""
            };
            let vector = NodeId::new();
            let source = format!(
                "<Frame id=\"{}\" name=\"Master {index}\"><Text id=\"{}\" name=\"Label {index}\" content=\"雪🙂 {index}\"{size} /><Rect id=\"{}\" name=\"Box\" width={{20}} height={{10}} /></Frame>",
                root.0, text.0, vector.0
            );
            let sidecar = persisted_fnx_sidecar(&source, None)?;
            std::fs::write(design.join(MASTER_FNX), source)?;
            std::fs::write(design.join(MASTER_IDS), serde_json::to_vec(&sidecar)?)?;
        }
        Ok((
            directory,
            ComponentScan {
                defs: Map::new(),
                sets: json!({}),
                winner_dirs,
                unavailable_names: Vec::new(),
            },
            roots,
            duplicate,
        ))
    }

    #[test]
    fn parallel_master_loading_matches_serial_order_overrides_and_layout_omissions()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let (_directory, scan, roots, duplicate) = large_master_fixture()?;
        let source_path = scan
            .winner_dirs
            .get(200)
            .ok_or("override design")?
            .0
            .join(MASTER_FNX);
        let mut root = fanta_fnx::parse_doc(&std::fs::read_to_string(&source_path)?)?;
        root.attrs
            .insert("name".into(), Value::from("Source override 雪🙂"));
        let source = fanta_fnx::print_doc("Overridden", &root);
        let source_override = FnxSourceOverride {
            path: &source_path,
            source: &source,
            sidecar: None,
        };
        let ids_path = scan
            .winner_dirs
            .get(65)
            .ok_or("identity override")?
            .0
            .join(MASTER_IDS);
        let mut ids: Value = serde_json::from_slice(&std::fs::read(&ids_path)?)?;
        *ids.pointer_mut("/ids/1/index").ok_or("fractional order")? = json!(0.9999999999999999);
        let json_override = JsonSourceOverride {
            path: &ids_path,
            value: &ids,
        };
        let refs = fanta_fnx::RefTable::new(true);
        let initial = CanvasNode::new(NodeData::Group(GroupNode::default()));
        let mut previous_duplicate = CanvasNode::new(NodeData::Group(GroupNode::default()));
        previous_duplicate.id = duplicate;
        let initial_nodes = Map::from_iter([
            (initial.id.0.to_string(), serde_json::to_value(&initial)?),
            (
                duplicate.0.to_string(),
                serde_json::to_value(previous_duplicate)?,
            ),
        ]);
        let initial_pending =
            BTreeSet::from([initial.id, duplicate, *roots.get(200).ok_or("root")?]);
        let mut serial_nodes = initial_nodes.clone();
        let mut serial_pending = initial_pending.clone();
        read_component_masters_serial(
            &TreeSource::Dir,
            &scan,
            5,
            Some(&source_override),
            Some(&json_override),
            &refs,
            &mut serial_nodes,
            &mut serial_pending,
            None,
            None,
        )?;
        let mut parallel_nodes = initial_nodes;
        let mut parallel_pending = initial_pending;
        read_component_masters(
            &TreeSource::Dir,
            &scan,
            5,
            Some(&source_override),
            Some(&json_override),
            &refs,
            &mut parallel_nodes,
            &mut parallel_pending,
            None,
            None,
        )?;
        assert_eq!(parallel_nodes, serial_nodes);
        assert_eq!(
            serde_json::to_vec(&parallel_nodes)?,
            serde_json::to_vec(&serial_nodes)?
        );
        assert_eq!(parallel_pending, serial_pending);
        assert!(parallel_pending.contains(&initial.id));
        assert!(
            !parallel_pending.contains(&duplicate),
            "the later sized source must clear an earlier omission"
        );
        assert!(!parallel_pending.contains(roots.get(200).ok_or("root")?));
        assert!(!parallel_nodes.contains_key(&roots.last().ok_or("dangling root")?.0.to_string()));
        assert_eq!(
            parallel_nodes
                .get(&duplicate.0.to_string())
                .and_then(|node| node.get("name")),
            Some(&Value::from("Label 195"))
        );
        let assemble = |nodes| -> std::result::Result<Doc, Box<dyn std::error::Error>> {
            let mut value = serde_json::to_value(Doc::new())?;
            *value.pointer_mut("/scene/nodes").ok_or("scene map")? = Value::Object(nodes);
            let mut document: Doc = serde_json::from_value(value)?;
            document.scene.rebuild_child_index();
            document.scene.validate()?;
            Ok(document)
        };
        let serial = assemble(serial_nodes)?;
        let parallel = assemble(parallel_nodes)?;
        assert_eq!(
            serde_json::to_value(&parallel.scene)?,
            serde_json::to_value(&serial.scene)?
        );
        assert_eq!(parallel.scene.roots(), serial.scene.roots());
        for root in roots {
            assert_eq!(
                parallel.scene.children_of(Some(root)),
                serial.scene.children_of(Some(root))
            );
        }
        Ok(())
    }

    #[test]
    fn parallel_master_loading_reports_the_earliest_invalid_source_across_chunks()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let (_directory, scan, _, _) = large_master_fixture()?;
        for index in [7, 137] {
            let source = scan
                .winner_dirs
                .get(index)
                .ok_or("invalid design")?
                .0
                .join(MASTER_FNX);
            std::fs::write(source, "<Frame name=\"Broken\" opacity={invalid_json} />")?;
        }
        let refs = fanta_fnx::RefTable::new(true);
        let expected = read_component_masters_serial(
            &TreeSource::Dir,
            &scan,
            5,
            None,
            None,
            &refs,
            &mut Map::new(),
            &mut BTreeSet::new(),
            None,
            None,
        )
        .expect_err("invalid serial source")
        .to_string();
        let mut nodes = Map::new();
        let mut pending = BTreeSet::new();
        let actual =
            read_component_masters(&TreeSource::Dir, &scan, 5, None, None, &refs, &mut nodes, &mut pending, None, None)
                .expect_err("invalid parallel source")
                .to_string();
        assert_eq!(actual, expected);
        assert!(actual.contains("master-0007"), "{actual}");
        assert!(!actual.contains("master-0137"), "{actual}");
        assert!(
            nodes.is_empty() && pending.is_empty(),
            "failed workers cannot publish a partial scene"
        );
        Ok(())
    }

    #[test]
    fn exact_modern_sidecar_reuse_preserves_order_parent_and_duplicate_checks()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        let child_id = "01ARZ3NDEKTSV4RRFFQ69G5FAW";
        let source = format!(
            "<Frame id=\"{root_id}\" name=\"Root\"><Text id=\"{child_id}\" name=\"Child\" content=\"雪\" future_hint={{[1,2,3]}} /></Frame>"
        );
        let parent = "01ARZ3NDEKTSV4RRFFQ69G5FAX";
        let mut sidecar = fanta_fnx::reconcile_sidecar(
            &source,
            &fanta_fnx::FnxSidecar {
                root_parent: Some(parent.into()),
                ids: Vec::new(),
            },
            || NodeId::new().0.to_string(),
        )?;
        sidecar.ids.first_mut().ok_or("root identity")?.index = json!(0.125);
        sidecar.ids.get_mut(1).ok_or("child identity")?.index = json!(7.75);
        let parsed = fanta_fnx::parse_doc(&source)?;
        let expected = fanta_fnx::reconcile_sidecar_from_tree(&parsed, &sidecar, || {
            NodeId::new().0.to_string()
        })?;
        let bytes = serde_json::to_vec(&sidecar)?;
        let mut current = false;
        let actual = persisted_fnx_sidecar_from_tree(
            &source,
            &parsed,
            Some(&bytes),
            Some(&mut current),
            &mut BTreeSet::new(),
        )?;
        assert!(current);
        assert_eq!(actual, sidecar);
        assert_eq!(actual, expected);
        assert_eq!(actual.root_parent.as_deref(), Some(parent));

        let legacy = source.replace(&format!("id=\"{child_id}\""), "");
        let mut current = true;
        assert_eq!(
            persisted_fnx_sidecar_from_tree(
                &legacy,
                &fanta_fnx::parse_doc(&legacy)?,
                Some(&bytes),
                Some(&mut current),
                &mut BTreeSet::new(),
            )?,
            sidecar
        );
        assert!(
            !current,
            "missing explicit identities require reconciliation"
        );
        // No sidecar and an inline root id: the older layout. The element
        // without an id gets one minted from the source, the same each load.
        let minted = persisted_fnx_sidecar(&legacy, None)?;
        assert_eq!(minted.ids.len(), 2);
        assert_eq!(minted.ids.first().ok_or("root identity")?.id, root_id);
        let child = &minted.ids.get(1).ok_or("child identity")?.id;
        assert!(id_from_key::<NodeId>(child).is_ok(), "{child}");
        assert_ne!(child, child_id);
        assert_eq!(persisted_fnx_sidecar(&legacy, None)?, minted);

        let duplicate = source.replace(child_id, root_id);
        let mut duplicate_sidecar = sidecar;
        duplicate_sidecar.ids.get_mut(1).ok_or("child identity")?.id = root_id.into();
        let mut current = true;
        let error = persisted_fnx_sidecar_from_tree(
            &duplicate,
            &fanta_fnx::parse_doc(&duplicate)?,
            Some(&serde_json::to_vec(&duplicate_sidecar)?),
            Some(&mut current),
            &mut BTreeSet::new(),
        )
        .expect_err("duplicate explicit ids must not take the exact-match path");
        assert!(!current);
        assert!(error.to_string().contains("duplicate explicit node id"));
        Ok(())
    }

    #[test]
    fn deferred_identity_generation_preserves_deterministic_missing_ids()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let source = "<Frame id=\"01ARZ3NDEKTSV4RRFFQ69G5FAV\" name=\"Root\"><Text id=\"01ARZ3NDEKTSV4RRFFQ69G5FAW\" name=\"Kept\" content=\"a\" /><Text name=\"New 雪\" content=\"b\" /></Frame>";
        let baseline = "<Frame id=\"01ARZ3NDEKTSV4RRFFQ69G5FAV\" name=\"Root\"><Text id=\"01ARZ3NDEKTSV4RRFFQ69G5FAW\" name=\"Kept\" content=\"a\" /></Frame>";
        let sidecar = fanta_fnx::reconcile_sidecar(
            baseline,
            &fanta_fnx::FnxSidecar {
                root_parent: Some("01ARZ3NDEKTSV4RRFFQ69G5FAX".into()),
                ids: Vec::new(),
            },
            || NodeId::new().0.to_string(),
        )?;
        let parsed = fanta_fnx::parse_doc(source)?;
        let mut minted = BTreeSet::new();
        let actual = reconcile_fnx_sidecar_from_tree(source, &parsed, &sidecar, &mut minted)?;
        let expected = fanta_fnx::reconcile_sidecar_from_tree(&parsed, &sidecar, || {
            "5C7N6VFCCQAMM0V3VJGS4B5JB8".into()
        })?;
        assert_eq!(actual, expected);
        assert_eq!(actual.root_parent, sidecar.root_parent);
        assert_eq!(
            actual.ids.get(2).ok_or("inserted identity")?.id,
            "5C7N6VFCCQAMM0V3VJGS4B5JB8"
        );
        assert_eq!(
            minted,
            BTreeSet::from([id_from_key("5C7N6VFCCQAMM0V3VJGS4B5JB8")?]),
            "only the new element counts as never saved"
        );
        assert_eq!(
            reconcile_fnx_sidecar_from_tree(source, &parsed, &sidecar, &mut BTreeSet::new())?,
            actual
        );
        Ok(())
    }

    #[test]
    fn design_load_reuses_parsed_tree_for_identity_repair_and_named_references()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let page = NodeId::new();
        let vector = NodeId::new();
        let text = NodeId::new();
        let instance = NodeId::new();
        let component = ComponentId::new();
        let source = format!(
            "<Frame id=\"{}\" name=\"Root 雪\"><Rect id=\"{}\" name=\"Box\" width={{10}} height={{20}} /><Text id=\"{}\" name=\"Label\" content=\"héllo 雪🙂\" /><Instance id=\"{}\" name=\"Button\" component=\"Button\" local_size={{[20, 10]}} /></Frame>",
            page.0, vector.0, text.0, instance.0
        );
        let sidecar = persisted_fnx_sidecar(&source, None)?;
        let mut stale = sidecar.clone();
        stale.ids.first_mut().ok_or("missing root")?.id = NodeId::new().0.to_string();
        let mut refs = fanta_fnx::RefTable::new(true);
        refs.insert_component("Button", &component.0.to_string());
        let source_path = directory.path().join(PAGE_FNX);
        let sidecar_path = directory.path().join(PAGE_IDS);
        for variant in 0..5 {
            let mut current = source.clone();
            if variant == 4 {
                for entry in &sidecar.ids {
                    current = current.replace(&format!("id=\"{}\"", entry.id), "");
                }
            }
            let bytes = match variant {
                0 => None,
                1 => Some(b"{".to_vec()),
                2 => Some(serde_json::to_vec(&stale)?),
                _ => Some(serde_json::to_vec(&sidecar)?),
            };
            std::fs::write(&source_path, &current)?;
            match &bytes {
                Some(bytes) => std::fs::write(&sidecar_path, bytes)?,
                None if sidecar_path.exists() => std::fs::remove_file(&sidecar_path)?,
                None => {}
            }
            let expected_sidecar = persisted_fnx_sidecar(&current, bytes.as_deref())?;
            let mut expected = fanta_fnx::decode_subtree_with(&current, &expected_sidecar, &refs)?;
            let expected_pending = pending_layout_from_nodes(&expected, Some(page))?;
            for node in &mut expected {
                backfill_required_geometry(node);
            }
            let mut nodes = Map::new();
            let mut pending = BTreeSet::new();
            let mut identities = LoadedSourceIdentities::new();
            let root = read_design_nodes(
                &TreeSource::Dir,
                directory.path(),
                PAGE_FNX,
                PAGE_IDS,
                5,
                true,
                None,
                None,
                &refs,
                &mut nodes,
                &mut pending,
                Some(&mut identities),
            )?;
            assert_eq!(root, Some(page));
            let identity = identities
                .get(&source_path)
                .ok_or("loaded source identity")?;
            assert_eq!(identity.current, variant == 3);
            assert_eq!(
                identity.source_hash,
                Some(<[u8; 32]>::from(Sha256::digest(current.as_bytes())))
            );
            assert_eq!(
                identity.sidecar_hash,
                bytes.as_deref().map(|bytes| Sha256::digest(bytes).into())
            );
            assert_eq!(pending, expected_pending);
            for node in expected {
                let key = node.get("id").and_then(Value::as_str).ok_or("node id")?;
                assert_eq!(nodes.get(key), Some(&node));
            }
            assert_eq!(std::fs::read_to_string(&source_path)?, current);
            let saved_sidecar = match std::fs::read(&sidecar_path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            assert_eq!(saved_sidecar, bytes);
        }

        std::fs::write(&source_path, &source)?;
        std::fs::write(&sidecar_path, serde_json::to_vec(&sidecar)?)?;
        let mut nodes = Map::new();
        let mut pending = BTreeSet::new();
        let supplied = FnxSourceOverride {
            path: &source_path,
            source: &source,
            sidecar: Some(&sidecar),
        };
        assert_eq!(
            read_design_nodes(
                &TreeSource::Dir,
                directory.path(),
                PAGE_FNX,
                PAGE_IDS,
                5,
                true,
                Some(&supplied),
                None,
                &refs,
                &mut nodes,
                &mut pending,
                None,
            )?,
            Some(page)
        );
        let error = read_design_nodes(
            &TreeSource::Dir,
            directory.path(),
            PAGE_FNX,
            PAGE_IDS,
            5,
            true,
            None,
            None,
            &fanta_fnx::RefTable::new(true),
            &mut Map::new(),
            &mut BTreeSet::new(),
            None,
        )
        .expect_err("unknown component still fails after identity recovery");
        assert!(error.to_string().contains("Button"), "{error}");
        assert!(
            error
                .to_string()
                .contains(&source_path.display().to_string()),
            "{error}"
        );
        let legacy = source.replace(&format!("id=\"{}\"", page.0), "");
        assert!(
            persisted_fnx_sidecar(&legacy, None)
                .expect_err("legacy needs a sidecar")
                .to_string()
                .contains("restore the sidecar")
        );
        Ok(())
    }

    #[test]
    fn assembled_project_load_preserves_content_and_saved_bytes()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let mut doc = Doc::new();
        let parent = CanvasNode::new(NodeData::Group(GroupNode::default()));
        let parent_id = parent.id;
        doc.scene.insert(parent)?;
        doc.pages.push(parent_id);
        let mut later = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            20.0,
            30.0,
            Color::BLACK,
        )));
        later.parent = Some(parent_id);
        later.index = IndexKey::from_raw(2.0000000000000004);
        later.opacity = UnitInterval::new(0.35179502);
        let later_id = later.id;
        doc.scene.insert(later)?;
        let mut earlier = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            1.0,
            2.0,
            3.0,
            4.0,
            Color::BLACK,
        )));
        earlier.parent = Some(parent_id);
        earlier.index = IndexKey::from_raw(0.9999999999999999);
        let earlier_id = earlier.id;
        doc.scene.insert(earlier)?;
        doc.metadata.title = "JSON value load 雪".into();
        doc.metadata.created_at = 9_007_199_254_740_993;
        let assets = BTreeMap::new();
        crate::write_project_tree(directory.path(), &doc, &assets)?;

        let (loaded, loaded_assets) = read_project_tree(directory.path())?;
        assert_eq!(serde_json::to_value(&loaded)?, serde_json::to_value(&doc)?);
        assert_eq!(
            loaded.scene.children_of(Some(parent_id)),
            &[earlier_id, later_id]
        );
        assert!(loaded.pending_layout.is_empty());
        assert_eq!(loaded_assets, assets);
        let report = crate::write_project_tree(directory.path(), &loaded, &loaded_assets)?;
        assert!(report.written.is_empty(), "{:?}", report.written);
        assert!(report.removed.is_empty(), "{:?}", report.removed);

        let manifest_path = directory.path().join(super::super::layout::FANTA_JSON);
        let mut manifest = read_json_file_in(&TreeSource::Dir, &manifest_path)?;
        *manifest.get_mut("schema_version").ok_or("missing schema")? = 2.into();
        let (migrated, migrated_assets) = read_project_tree_with_json_override(
            directory.path(),
            &JsonSourceOverride {
                path: &manifest_path,
                value: &manifest,
            },
            None,
        )?;
        assert_eq!(
            serde_json::to_value(&migrated)?,
            serde_json::to_value(&doc)?
        );
        assert_eq!(
            migrated.scene.children_of(Some(parent_id)),
            &[earlier_id, later_id]
        );
        assert_eq!(migrated_assets, assets);
        Ok(())
    }

    #[test]
    fn assembled_project_load_preserves_field_diagnostics_and_schema_gate()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let doc = Doc::new();
        crate::write_project_tree(directory.path(), &doc, &BTreeMap::new())?;
        let metadata_path = directory.path().join(DOC_DIR).join(METADATA_JSON);
        let mut metadata = serde_json::to_value(&doc.metadata)?;
        *metadata.get_mut("title").ok_or("missing title")? = false.into();
        let result = read_project_tree_with_json_override(
            directory.path(),
            &JsonSourceOverride {
                path: &metadata_path,
                value: &metadata,
            },
            None,
        );
        match result {
            Err(FormatError::InvalidProjectTree(message)) => {
                assert!(message.starts_with(&directory.path().display().to_string()));
                assert!(message.contains("metadata.title"), "{message}");
                assert!(message.contains("invalid type: boolean"), "{message}");
            }
            other => return Err(format!("unexpected malformed metadata result: {other:?}").into()),
        }
        let manifest_path = directory.path().join(super::super::layout::FANTA_JSON);
        let mut manifest = read_json_file_in(&TreeSource::Dir, &manifest_path)?;
        *manifest.get_mut("schema_version").ok_or("missing schema")? = (SCHEMA_VERSION + 1).into();
        assert!(matches!(
            read_project_tree_with_json_override(
                directory.path(),
                &JsonSourceOverride { path: &manifest_path, value: &manifest },
                None,
            ),
            Err(FormatError::UnsupportedSchema { found, supported })
                if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
        ));
        let (unchanged, _) = read_project_tree(directory.path())?;
        assert_eq!(serde_json::to_value(unchanged)?, serde_json::to_value(doc)?);
        Ok(())
    }

    #[test]
    fn assembled_project_load_keeps_scene_validation_errors()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let mut doc = Doc::new();
        let page = doc
            .scene
            .insert(CanvasNode::new(NodeData::Group(GroupNode::default())))?;
        doc.add_page(page);
        crate::write_project_tree(directory.path(), &doc, &BTreeMap::new())?;
        let source_path = crate::locate_page_source(directory.path(), page).ok_or("page source")?;
        let sidecar_path = source_path.with_file_name(PAGE_IDS);
        let mut sidecar: fanta_fnx::FnxSidecar =
            serde_json::from_slice(&std::fs::read(&sidecar_path)?)?;
        let missing_parent = NodeId::new();
        sidecar.root_parent = Some(missing_parent.0.to_string());
        std::fs::write(&sidecar_path, serde_json::to_vec(&sidecar)?)?;

        let mut expected_value = serde_json::to_value(&doc)?;
        let page_key = json_key(&page)?;
        *expected_value
            .pointer_mut(&format!("/scene/nodes/{page_key}/parent"))
            .ok_or("page parent")? = serde_json::to_value(missing_parent)?;
        let expected = Doc::from_json_value(&mut expected_value)
            .expect_err("missing parent is invalid")
            .to_string();
        let error = read_project_tree(directory.path())
            .expect_err("project scene must still be validated")
            .to_string();
        assert!(error.contains(&expected), "{error}");
        assert!(
            error.contains(&directory.path().display().to_string()),
            "{error}"
        );
        Ok(())
    }
}
