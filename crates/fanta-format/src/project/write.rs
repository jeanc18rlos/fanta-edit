//! `Doc` → project-tree projection.
//!
//! The projection is computed **in memory** as a pure function of the doc —
//! every file the tree should contain, byte-exact — and then applied to disk
//! as a **diff**: a file is written only when its bytes differ, and generated
//! files no longer in the projection are pruned. User files inside managed
//! directories are preserved. The generated disk state matches a full overwrite, but an
//! edit to one component touches only that component's files — file watchers
//! (and agents tailing them) see just the real change. `.git/`, `previews/`,
//! `exports/`, and root-level seeded/user files (`AGENTS.md`, `fnx.d.ts`,
//! prettier configs, …) are never touched. The projection is deterministic —
//! identical doc + assets produce a byte-identical tree (sorted iteration
//! everywhere, pretty JSON with a trailing newline, timestamps sourced from
//! the doc).
//!
//! Presence/UI state (`active_page`, `selection`, `viewport`, `history`) is
//! deliberately **not** written: spec 09 §A.2 moves it out of the persisted
//! schema entirely.
//!
//! ## Incremental projection
//!
//! The disk diff was always incremental; the in-memory projection was not —
//! every save re-serialized the whole document and re-printed every `.fnx`
//! even when one node moved, which on a 30k-node document costs seconds of
//! CPU and gigabytes of transient `serde_json::Value`. [`ProjectWriteCache`]
//! fixes that: nodes are bucketed by walking the typed scene, each design is
//! fingerprinted by streaming its nodes' serialization through a hash (no
//! `Value` is built for it), and a design whose fingerprint is unchanged
//! reuses the bytes produced last time. The bytes are exactly what a cold
//! projection yields, so the byte-determinism contract and the disk diff
//! semantics are untouched — a hit still runs through the on-disk byte check.

use crate::error::{FormatError, Result};
use fanta_doc::{AssetId, ComponentId, Doc, DocId, NodeId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
#[cfg(feature = "native")]
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(feature = "native")]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use super::layout::{
    ACTIVE_MODES_JSON, ASSET_LIBRARY_JSON, ASSETS_DIR, COMPONENTS_DIR, DEF_JSON, DOC_DIR,
    FANTA_JSON, FLOW_START_JSON, FLOWS_JSON, LOOSE_DIR, MASTER_FNX, MASTER_FSS, MASTER_IDS,
    METADATA_JSON,
    MOTION_JSON, NODES_DIR, PAGE_FNX, PAGE_FSS, PAGE_IDS, PAGE_JSON, PAGES_DIR, PRESENTATION_JSON,
    PROJECT_VERSION, ProjectManifest, SET_JSON, SETS_JSON, STYLES_JSON, VARIABLES_JSON,
    WORKSPACE_FNX, id_from_key, json_bytes, json_key, slugify, sorted_entries,
};
#[cfg(feature = "native")]
use super::layout::STORAGE_WEB;
#[cfg(feature = "native")]
use super::layout::{EXPORTS_DIR, PREVIEWS_DIR};
#[cfg(feature = "native")]
use super::media::asset_index_bytes;
use super::media::{ASSET_INDEX_FILE, MediaRegistry, sniff_media};

const TRANSACTION_DIR: &str = ".fanta-transaction";
static PROJECT_LOCKS: OnceLock<Mutex<BTreeMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();
thread_local! {
    static SUCCESSFUL_PROJECT_SYNCS: Cell<usize> = const { Cell::new(0) };
    static HELD_PROJECT_READ_LOCKS: RefCell<BTreeSet<PathBuf>> = const { RefCell::new(BTreeSet::new()) };
}

fn project_lock_key(dir: &Path) -> PathBuf {
    fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

fn project_lock(dir: &Path) -> Result<Arc<Mutex<()>>> {
    let key = project_lock_key(dir);
    let mut locks = PROJECT_LOCKS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .map_err(|_| FormatError::InvalidProjectTree("project lock registry is poisoned".into()))?;
    if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
        return Ok(lock);
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    Ok(lock)
}

struct ProjectReadScope(PathBuf);

impl Drop for ProjectReadScope {
    fn drop(&mut self) {
        HELD_PROJECT_READ_LOCKS.with(|held| {
            held.borrow_mut().remove(&self.0);
        });
    }
}

pub(crate) fn with_project_read_lock<T, E>(
    dir: &Path,
    read: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<T, E>
where
    E: From<FormatError>,
{
    let key = project_lock_key(dir);
    if HELD_PROJECT_READ_LOCKS.with(|held| held.borrow().contains(&key)) {
        return read();
    }
    let lock = project_lock(dir).map_err(E::from)?;
    let guard = lock.lock().map_err(|_| {
        E::from(FormatError::InvalidProjectTree(
            "project I/O lock is poisoned".to_owned(),
        ))
    })?;
    recover_project_transaction_locked(dir, true).map_err(E::from)?;
    HELD_PROJECT_READ_LOCKS.with(|held| {
        held.borrow_mut().insert(key.clone());
    });
    let scope = ProjectReadScope(key);
    let result = read();
    drop(scope);
    drop(guard);
    result
}

/// Run `read` on `dir` while this thread holds the project lock as its
/// writer, so the reader does not wait for the lock it would take.
#[cfg(feature = "native")]
fn read_while_writing<T>(dir: &Path, read: impl FnOnce() -> Result<T>) -> Result<T> {
    let key = project_lock_key(dir);
    let marked = HELD_PROJECT_READ_LOCKS.with(|held| held.borrow_mut().insert(key.clone()));
    let _scope = marked.then(|| ProjectReadScope(key));
    read()
}

/// What one [`write_project_tree`] call actually changed on disk. Paths are
/// relative to the project directory; both lists are sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// Files created, or rewritten because their projected bytes differed.
    pub written: Vec<PathBuf>,
    /// Expected content hashes for written paths, for exact own-write watcher suppression.
    pub written_hashes: BTreeMap<PathBuf, [u8; 32]>,
    /// Stale files deleted because the projection no longer contains them.
    pub removed: Vec<PathBuf>,
    /// Successful file and directory `sync_all` calls during this save, including
    /// transaction recovery and editor-support writes. Platform no-ops are excluded.
    pub sync_count: usize,
}

/// The in-memory projection: every non-asset file the tree should contain,
/// keyed by project-relative path. Bytes are shared with the
/// [`ProjectWriteCache`] so a cache hit costs a refcount, not a copy.
pub(crate) type ProjectedFiles = BTreeMap<PathBuf, Arc<Vec<u8>>>;

/// Memo of the per-design projection across successive writes of the same
/// document. Owned by whoever saves repeatedly (the editor's autosave);
/// keyed by document id and reset when a different document is written
/// through it. Holding it is purely an optimization: a stale or fresh cache
/// yields byte-identical output, because an entry is only reused when the
/// design's content fingerprint matches.
#[derive(Default)]
pub struct ProjectWriteCache {
    doc_id: Option<DocId>,
    designs: BTreeMap<PathBuf, CachedDesign>,
    /// The project written to, whose stylesheets a reprinted design keeps.
    root: Option<PathBuf>,
}

struct CachedDesign {
    fingerprint: [u8; 32],
    files: Vec<(PathBuf, Arc<Vec<u8>>)>,
}

impl ProjectWriteCache {
    /// Number of designs whose projected bytes are currently memoized.
    pub fn cached_designs(&self) -> usize {
        self.designs.len()
    }

    fn retarget(&mut self, doc: DocId) {
        if self.doc_id != Some(doc) {
            self.designs.clear();
            self.doc_id = Some(doc);
        }
    }
}

/// Project `doc` + `assets` onto the directory tree at `dir` as FNX source
/// and JSON (spec 09 §A.2, spec 0015 R10).
///
/// Creates `dir` if needed. Reconciles `fanta.json` and generated files under
/// `doc/`, `pages/`, `components/`, and `assets/`. Only differing files are
/// written, and only stale generated files are removed. Existing user files
/// and custom `.gitignore` rules are preserved. Asset bytes are compared before
/// skipping a write, including when the on-disk file has the expected length.
/// A project saved as web storage converts on this save (spec 0015 R11).
///
/// Projects from scratch; a caller that saves the same document repeatedly
/// should use [`write_project_tree_cached`].
#[cfg(feature = "native")]
pub fn write_project_tree(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
) -> Result<WriteReport> {
    write_project_tree_with_warnings(dir, doc, assets, &[])
}

/// [`write_project_tree`] given the findings of the load that produced
/// `doc`: a design it reported as `design.unavailable` keeps its files, and a
/// design that would be written into its folder is refused (spec 0009 R11).
#[cfg(feature = "native")]
pub fn write_project_tree_with_warnings(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    warnings: &[super::diagnostic::SourceDiagnostic],
) -> Result<WriteReport> {
    write_project_tree_impl(
        dir,
        doc,
        assets,
        &mut ProjectWriteCache::default(),
        &BTreeMap::new(),
        None,
        warnings,
    )
}

/// [`write_project_tree`] reusing the bytes of every design `cache` holds
/// unchanged from an earlier write of the same document.
#[cfg(feature = "native")]
pub fn write_project_tree_cached(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    cache: &mut ProjectWriteCache,
) -> Result<WriteReport> {
    write_project_tree_impl(dir, doc, assets, cache, &BTreeMap::new(), None, &[])
}

/// [`write_project_tree`] with the projection cache, validated authored
/// source overrides and disk preconditions.
#[cfg(feature = "native")]
pub fn write_project_tree_checked(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    cache: &mut ProjectWriteCache,
    sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>,
    expected_disk: &BTreeMap<PathBuf, Option<[u8; 32]>>,
) -> Result<WriteReport> {
    write_project_tree_impl(dir, doc, assets, cache, sources, Some(expected_disk), &[])
}

#[cfg(feature = "native")]
pub(crate) fn write_project_artifacts_checked(
    dir: &Path,
    doc: &Doc,
    artifact_files: &BTreeMap<PathBuf, Vec<u8>>,
    expected_disk: &BTreeMap<PathBuf, Option<[u8; 32]>>,
) -> Result<(WriteReport, BTreeMap<PathBuf, [u8; 32]>)> {
    let syncs_before = SUCCESSFUL_PROJECT_SYNCS.get();
    validate_expected_disk_paths(expected_disk)?;
    let mut files = ProjectedFiles::new();
    files.insert(
        PathBuf::from(FANTA_JSON),
        Arc::new(json_bytes(&serde_json::to_value(
            ProjectManifest::for_doc(doc),
        )?)?),
    );
    project_doc_singletons(&mut files, doc)?;
    for (relative, bytes) in artifact_files {
        if !expected_disk.contains_key(relative) || !is_generated_artifact(relative) {
            return Err(FormatError::InvalidProjectTree(format!(
                "incremental save has no reconciled artifact path {}",
                relative.display()
            )));
        }
        files.insert(relative.clone(), Arc::new(bytes.clone()));
    }
    if let Some(relative) = files
        .keys()
        .find(|relative| !expected_disk.contains_key(*relative))
    {
        return Err(FormatError::InvalidProjectTree(format!(
            "incremental save has no reconciled file {}",
            relative.display()
        )));
    }
    let lock = project_lock(dir)?;
    let guard = lock
        .lock()
        .map_err(|_| FormatError::InvalidProjectTree("project I/O lock is poisoned".to_owned()))?;
    recover_project_transaction_locked(dir, true)?;
    for relative in files.keys() {
        ensure_no_symlink_ancestors(dir, relative)?;
    }
    let keep = expected_disk.keys().map(PathBuf::as_path).collect();
    if let Some(untracked) = stale_managed_files(dir, &keep)?.first() {
        return Err(FormatError::InvalidProjectTree(format!(
            "{} requires full project-tree reconciliation",
            untracked.relative.display()
        )));
    }
    let mut writes = Vec::new();
    for (relative, bytes) in &files {
        plan_write(dir, relative, bytes, &mut writes)?;
    }
    // Planning only reads disk. Check the complete baseline after those reads,
    // immediately before mutation, instead of reading every file twice here.
    validate_expected_disk_content(dir, expected_disk)?;
    let projected_hashes = files
        .iter()
        .map(|(relative, bytes)| (relative.clone(), Sha256::digest(bytes.as_slice()).into()))
        .collect();
    let mut report = WriteReport {
        written: writes.iter().map(|write| write.relative.clone()).collect(),
        written_hashes: writes
            .iter()
            .map(|write| (write.relative.clone(), write.new_hash))
            .collect(),
        ..WriteReport::default()
    };
    if writes.len() == 1 {
        apply_single_change(dir, &writes, &[])?;
    } else if !writes.is_empty() {
        apply_project_transaction(dir, &writes, &[])?;
    }
    drop(guard);
    crate::project::layout::ensure_project_editor_support(dir)?;
    report.written.sort();
    report.sync_count = SUCCESSFUL_PROJECT_SYNCS.get().wrapping_sub(syncs_before);
    Ok((report, projected_hashes))
}


/// Populate an owned, empty, unpublished staging directory without durability
/// calls. The caller must durably flush the complete staged filesystem before
/// exclusively publishing this directory, then durably flush its parent.
/// Existing projects must use the transactional writer instead.
#[cfg(feature = "native")]
pub fn stage_new_project_tree(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
) -> Result<WriteReport> {
    if !fs::symlink_metadata(dir)?.file_type().is_dir()
        || fs::read_dir(dir)?.next().transpose()?.is_some()
    {
        return Err(FormatError::InvalidProjectTree(
            "new-project staging requires an owned empty directory".into(),
        ));
    }
    let syncs_before = SUCCESSFUL_PROJECT_SYNCS.get();
    let doc = with_absent_links_stored(dir, doc, assets);
    let mut files = project_files_cached_with_sources(
        &doc,
        &mut ProjectWriteCache::default(),
        &BTreeMap::new(),
    )?;
    let managed = managed_assets(&doc, assets);
    files.insert(
        PathBuf::from(ASSETS_DIR).join(ASSET_INDEX_FILE),
        Arc::new(asset_index_bytes(&managed)?),
    );
    let asset_files = project_asset_files(&managed, None)?;
    super::layout::scaffold_project_directories(dir)?;
    let mut report = WriteReport::default();
    for (relative, bytes) in files
        .iter()
        .map(|(path, bytes)| (path, bytes.as_slice()))
        .chain(asset_files.iter().map(|(path, bytes)| (path, *bytes)))
    {
        write_unpublished_file(&dir.join(relative), |file| file.write_all(bytes))?;
        report.written.push(relative.clone());
        report
            .written_hashes
            .insert(relative.clone(), Sha256::digest(bytes).into());
    }
    for (relative, bytes) in super::layout::fresh_project_editor_support() {
        write_unpublished_file(&dir.join(relative), |file| file.write_all(bytes))?;
    }
    report.written.sort();
    report.sync_count = SUCCESSFUL_PROJECT_SYNCS.get().wrapping_sub(syncs_before);
    Ok(report)
}

#[cfg(feature = "native")]
fn write_unpublished_file(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<()> {
    ensure_parent_directories(path)?;
    let parent = path.parent().ok_or_else(|| {
        FormatError::InvalidProjectTree("staged project file has no parent".into())
    })?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    if let Err(error) = write(temporary.as_file_mut()) {
        return Err(discard_project_temporary(temporary, error).into());
    }
    if let Err(error) = temporary.persist_noclobber(path) {
        return Err(discard_project_temporary(error.file, error.error).into());
    }
    Ok(())
}

#[cfg(feature = "native")]
fn write_project_tree_impl(
    dir: &Path,
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    cache: &mut ProjectWriteCache,
    sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>,
    expected_disk: Option<&BTreeMap<PathBuf, Option<[u8; 32]>>>,
    warnings: &[super::diagnostic::SourceDiagnostic],
) -> Result<WriteReport> {
    let media_registry: Option<&MediaRegistry> = None;
    validate_source_override_keys(sources)?;
    if let Some(expected_disk) = expected_disk {
        validate_expected_disk_paths(expected_disk)?;
    }
    let doc = with_absent_links_stored(dir, doc, assets);
    cache.root = Some(dir.to_path_buf());
    let mut files = project_files_cached_with_sources(&doc, cache, sources)?;
    let managed = managed_assets(&doc, assets);
    files.insert(
        PathBuf::from(ASSETS_DIR).join(ASSET_INDEX_FILE),
        Arc::new(asset_index_bytes(&managed)?),
    );
    let asset_files = project_asset_files(&managed, media_registry)?;
    let mut kept = unavailable_designs(&files, warnings)?;
    kept.extend(linked_asset_files(&doc, assets).into_keys());
    sync_project_files(
        dir,
        &files,
        &asset_files,
        expected_disk,
        &kept,
        &unverified_assets(warnings),
        true,
    )
}

/// The design directories the load left out (spec 0009 R11), from its
/// `design.unavailable` findings. They are not in the document, yet their
/// files are not stale: they are what the user has to repair. A projection
/// that would write into one is refused.
#[cfg(feature = "native")]
pub(crate) fn unavailable_designs(
    files: &ProjectedFiles,
    warnings: &[super::diagnostic::SourceDiagnostic],
) -> Result<Vec<PathBuf>> {
    let unavailable: Vec<PathBuf> = warnings
        .iter()
        .filter(|finding| finding.code == super::diagnostic::DESIGN_UNAVAILABLE)
        .filter_map(|finding| finding.file.as_deref().map(PathBuf::from))
        .collect();
    if let Some(taken) = files
        .keys()
        .find(|path| unavailable.iter().any(|design| path.starts_with(design)))
    {
        return Err(FormatError::InvalidProjectTree(format!(
            "{} would overwrite a design that could not be loaded; repair its files or rename the new design",
            taken.display()
        )));
    }
    Ok(unavailable)
}

/// Bring the tree at `dir` to exactly `files` + `asset_files`: plan the byte
/// diff, apply it transactionally under the project lock, prune stale managed
/// files, and, in a project, seed editor support. Shared by every on-disk
/// format the writer projects (FNX and web), so the locking, symlink defense,
/// case healing and stale pruning never fork.
#[cfg(feature = "native")]
pub(crate) fn sync_project_files(
    dir: &Path,
    files: &ProjectedFiles,
    asset_files: &BTreeMap<PathBuf, &[u8]>,
    expected_disk: Option<&BTreeMap<PathBuf, Option<[u8; 32]>>>,
    // Design directories (spec 0009 R11) and linked files (ADR 0033) whose
    // files are never removed.
    unavailable: &[PathBuf],
    // Asset files the load reported as damaged: kept, with their index
    // records (spec 0015 R6).
    unverified: &BTreeSet<PathBuf>,
    // Whether `dir` is a project, which gets the agent guide, the editor
    // support files and its output folders. The web export is not one (spec
    // 0015 R14).
    project: bool,
) -> Result<WriteReport> {
    // The writer is synchronous; a per-thread delta includes shared recovery and
    // editor-support helpers without counting concurrent saves on other threads.
    let syncs_before = SUCCESSFUL_PROJECT_SYNCS.get();
    fs::create_dir_all(dir)?;

    if project {
        fs::create_dir_all(dir.join(PREVIEWS_DIR))?;
        fs::create_dir_all(dir.join(EXPORTS_DIR))?;
    }

    let lock = project_lock(dir)?;
    let guard = lock
        .lock()
        .map_err(|_| FormatError::InvalidProjectTree("project I/O lock is poisoned".to_owned()))?;
    recover_project_transaction_locked(dir, true)?;
    if let Some(expected_disk) = expected_disk {
        validate_expected_disk_content(dir, expected_disk)?;
    }

    // Do not traverse a planted symlink or case-aliased design directory.
    heal_path_case(dir, files.keys().chain(asset_files.keys()));
    remove_symlinks_on_projected_paths(dir, files.keys().chain(asset_files.keys()))?;

    let keep: BTreeSet<&Path> = files
        .keys()
        .chain(asset_files.keys())
        .map(PathBuf::as_path)
        .collect();

    let mut removals = stale_managed_files(dir, &keep)?;
    // A web-storage project converts on this save (spec 0015 R11), root viewer
    // files included. Only then: in an FNX project a root `index.html` is the
    // user's own.
    let web_storage = web_storage_on_disk(dir);
    if web_storage {
        removals.extend(stale_web_root_files(dir, &keep)?);
        removals.sort_by(|left, right| left.relative.cmp(&right.relative));
    }
    let web_design_files: Vec<PathBuf> = removals
        .iter()
        .filter(|removal| is_web_design_file(&removal.relative))
        .map(|removal| removal.relative.clone())
        .collect();
    removals.retain(|removal| {
        !unavailable
            .iter()
            .any(|design| removal.relative.starts_with(design))
    });
    // Orphans under `pages/_loose` belong to no design.
    let loose = Path::new(PAGES_DIR).join(LOOSE_DIR);
    let in_a_design = |removal: &PlannedRemoval| {
        (removal.relative.starts_with(PAGES_DIR) || removal.relative.starts_with(COMPONENTS_DIR))
            && !removal.relative.starts_with(&loose)
    };
    if removals.iter().any(in_a_design) {
        // A design the load leaves out is kept whoever the caller is: a
        // session opened after the load does not always carry its findings.
        match read_while_writing(dir, || super::read::designs_left_out(dir)) {
            Ok(left_out) => removals.retain(|removal| {
                let absolute = dir.join(&removal.relative);
                !left_out.iter().any(|design| absolute.starts_with(design))
            }),
            // Which designs read cannot be told, so none is removed, except
            // the web files of a design this save writes: the document holds
            // it, and its new source replaces them (spec 0015 R11).
            Err(error) => {
                tracing::warn!(
                    target: "fanta::format",
                    "keeping every stale design file that this save does not replace: the project on disk does not load ({error})"
                );
                removals.retain(|removal| {
                    !in_a_design(removal) || replaced_web_file(files, &removal.relative)
                });
            }
        }
    }
    let index_path = Path::new(ASSETS_DIR).join(ASSET_INDEX_FILE);
    let kept_index =
        keep_unverified_assets(dir, &mut removals, files.get(&index_path), unverified)?;
    // A design left out of the conversion keeps its web files, which the
    // loader reads only in web storage.
    let kept_manifest = match files.get(Path::new(FANTA_JSON)) {
        Some(projected)
            if web_storage
                && web_design_files
                    .iter()
                    .any(|path| !removals.iter().any(|removal| removal.relative == *path)) =>
        {
            Some(manifest_in_web_storage(projected)?)
        }
        _ => None,
    };
    let mut writes = Vec::new();
    for (relative, bytes) in files.iter() {
        let bytes = match (&kept_index, &kept_manifest) {
            (Some(kept_index), _) if *relative == index_path => kept_index,
            (_, Some(kept_manifest)) if relative == Path::new(FANTA_JSON) => kept_manifest,
            _ => bytes,
        };
        plan_write(dir, relative, bytes, &mut writes)?;
    }
    for (relative, bytes) in asset_files.iter() {
        plan_write(dir, relative, bytes, &mut writes)?;
    }
    if let Some(expected_disk) = expected_disk {
        if let Some(untracked) = removals
            .iter()
            .find(|removal| !expected_disk.contains_key(&removal.relative))
        {
            return Err(FormatError::InvalidProjectTree(format!(
                "{} would be removed without a reconciled disk precondition",
                untracked.relative.display()
            )));
        }
        validate_expected_disk_content(dir, expected_disk)?;
    }
    let mut written: Vec<PathBuf> = writes.iter().map(|write| write.relative.clone()).collect();
    let written_hashes: BTreeMap<PathBuf, [u8; 32]> = writes
        .iter()
        .map(|write| (write.relative.clone(), write.new_hash))
        .collect();
    let mut removed: Vec<PathBuf> = removals
        .iter()
        .map(|remove| remove.relative.clone())
        .collect();

    if writes.len() + removals.len() == 1 {
        apply_single_change(dir, &writes, &removals)?;
    } else if !writes.is_empty() || !removals.is_empty() {
        apply_project_transaction(dir, &writes, &removals)?;
    }
    prune_removed_artifact_directories(dir, &removals)?;
    fs::create_dir_all(dir.join(ASSETS_DIR))?;
    drop(guard);

    if project {
        crate::project::layout::ensure_project_editor_support(dir)?;
    }

    written.sort();
    removed.sort();
    Ok(WriteReport {
        written,
        written_hashes,
        removed,
        sync_count: SUCCESSFUL_PROJECT_SYNCS.get().wrapping_sub(syncs_before),
    })
}

/// Whether the manifest on disk says web storage (spec 0007). Read directly:
/// `read_manifest` recovers transactions, which takes the lock the writer
/// holds. An unreadable manifest is not web storage, so nothing at the root
/// is removed.
#[cfg(feature = "native")]
fn web_storage_on_disk(dir: &Path) -> bool {
    fs::read(dir.join(FANTA_JSON))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ProjectManifest>(&bytes).ok())
        .is_some_and(|manifest| manifest.storage.as_deref() == Some(STORAGE_WEB))
}

/// The root viewer files of web storage on disk that `keep` does not hold.
#[cfg(feature = "native")]
fn stale_web_root_files(dir: &Path, keep: &BTreeSet<&Path>) -> Result<Vec<PlannedRemoval>> {
    let mut removals = Vec::new();
    for name in WEB_ROOT_FILES {
        let relative = PathBuf::from(name);
        let path = dir.join(&relative);
        if keep.contains(relative.as_path())
            || !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
        {
            continue;
        }
        removals.push(PlannedRemoval {
            old: file_state(&path)?,
            relative,
        });
    }
    Ok(removals)
}

/// Whether the project-relative `relative` is a file only web storage (spec
/// 0007) writes, which saving such a project removes (spec 0015 R11).
pub fn is_web_storage_file(relative: &Path) -> bool {
    relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .is_some_and(|parts| is_web_artifact(&parts))
}

/// A web-storage file inside one design's folder, which the loader overlays.
#[cfg(feature = "native")]
fn is_web_design_file(relative: &Path) -> bool {
    relative.components().count() > 1 && is_web_storage_file(relative)
}

/// A web-storage file in the folder of a design `files` writes (its
/// `page.json` or `def.json` is among them): the document holds that design,
/// so what the save writes for it replaces the file.
#[cfg(feature = "native")]
fn replaced_web_file(files: &ProjectedFiles, relative: &Path) -> bool {
    is_web_design_file(relative)
        && [PAGE_JSON, DEF_JSON]
            .iter()
            .any(|header| files.contains_key(&relative.with_file_name(header)))
}

/// The projected manifest, still marked as web storage.
#[cfg(feature = "native")]
fn manifest_in_web_storage(projected: &[u8]) -> Result<Arc<Vec<u8>>> {
    let mut manifest: ProjectManifest = serde_json::from_slice(projected)?;
    manifest.storage = Some(STORAGE_WEB.to_owned());
    Ok(Arc::new(json_bytes(&serde_json::to_value(manifest)?)?))
}

/// Rename every folder or file on a projected path whose on-disk name differs
/// from the projected one only by ASCII case. On a case-insensitive filesystem
/// (APFS, NTFS) such an entry ALIASES the projected path: the byte-diff
/// succeeds through the alias while the exact-case prune deletes the live
/// files, so a case-only rename of a design, variant or asset folder would
/// silently destroy it. Healing is a two-step rename (via a temp name, since a
/// direct case-only rename is a no-op-or-error on some filesystems). On a
/// case-sensitive filesystem an entry with the exact name is a different file,
/// so the differently-cased one is left for the prune as the stale entry it
/// really is.
fn heal_path_case<'a>(dir: &Path, projected: impl IntoIterator<Item = &'a PathBuf>) {
    // List each parent once and index it by lowercase name: listing it again
    // for every design made this quadratic (2.5 s per save on a project with
    // ~2,400 components).
    let mut listings: BTreeMap<PathBuf, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
    for relative in projected {
        let mut parent = PathBuf::new();
        for component in relative.components() {
            let Some(name) = component.as_os_str().to_str() else {
                break;
            };
            let path = parent.join(name);
            if visited.insert(path.clone()) {
                let listing = listings
                    .entry(parent.clone())
                    .or_insert_with(|| names_by_lowercase(&dir.join(&parent)));
                if let Some(names) = listing.get(&name.to_ascii_lowercase())
                    && !names.iter().any(|existing| existing == name)
                    && let Some(existing) = names.first()
                {
                    rename_case(&dir.join(&parent), existing, name);
                }
            }
            parent = path;
        }
    }
}

fn names_by_lowercase(dir: &Path) -> BTreeMap<String, Vec<String>> {
    let mut by_lowercase: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(name) = entry.file_name().into_string() {
                by_lowercase
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(name);
            }
        }
    }
    for names in by_lowercase.values_mut() {
        names.sort();
    }
    by_lowercase
}

fn rename_case(parent: &Path, existing: &str, projected: &str) {
    let from = parent.join(existing);
    let via = parent.join(format!("{projected}.case-heal"));
    let to = parent.join(projected);
    match fs::rename(&from, &via) {
        Ok(()) => {
            if let Err(error) = fs::rename(&via, &to) {
                tracing::warn!(
                    target: "fanta::format",
                    "healing case for {} failed ({error}); restoring",
                    from.display()
                );
                if let Err(error) = fs::rename(&via, &from) {
                    tracing::warn!(
                        target: "fanta::format",
                        "restoring {} after failed case heal failed: {error}",
                        from.display()
                    );
                }
            }
        }
        Err(error) => tracing::warn!(
            target: "fanta::format",
            "case heal of {} skipped: {error}",
            from.display()
        ),
    }
}

/// Unlink any symlink sitting on (or on an ancestor of) a projected path, so
/// no read or write ever travels through one. The subsequent diff then sees
/// the files as missing and rebuilds them as real files — the same net state
/// the old full-overwrite writer produced. Only the LINK is removed, never
/// its target.
fn remove_symlinks_on_projected_paths<'a>(
    dir: &Path,
    paths: impl Iterator<Item = &'a PathBuf>,
) -> Result<()> {
    let mut vetted: BTreeSet<PathBuf> = BTreeSet::new();
    for relative in paths {
        let mut ancestry = PathBuf::new();
        for component in relative.components() {
            ancestry.push(component);
            if !vetted.insert(ancestry.clone()) {
                continue;
            }
            let absolute = dir.join(&ancestry);
            if let Ok(metadata) = fs::symlink_metadata(&absolute)
                && metadata.file_type().is_symlink()
            {
                fs::remove_file(&absolute)?;
            }
        }
    }
    Ok(())
}

/// The complete in-memory projection of `doc`, computed from scratch.
#[cfg(test)]
fn project_files(doc: &Doc) -> Result<ProjectedFiles> {
    project_files_cached(doc, &mut ProjectWriteCache::default())
}

/// The complete in-memory projection of `doc`: every non-asset file the tree
/// should contain, keyed by project-relative path, with the exact bytes the
/// tree should hold. Designs whose fingerprint matches `cache` reuse their
/// previous bytes; everything else is (re)generated. The cache is left
/// holding exactly the designs this projection contains.
#[cfg(test)]
fn project_files_cached(doc: &Doc, cache: &mut ProjectWriteCache) -> Result<ProjectedFiles> {
    project_files_cached_with_sources(doc, cache, &BTreeMap::new())
}

fn project_files_cached_with_sources(
    doc: &Doc,
    cache: &mut ProjectWriteCache,
    sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>,
) -> Result<ProjectedFiles> {
    cache.retarget(doc.id);
    let mut files = ProjectedFiles::new();
    files.insert(
        PathBuf::from(FANTA_JSON),
        Arc::new(json_bytes(&serde_json::to_value(
            ProjectManifest::for_doc(doc),
        )?)?),
    );
    project_doc_singletons(&mut files, doc)?;
    // Name-based reference emission follows the manifest this write stamps:
    // the tree is written at PROJECT_VERSION, and v4 is the layout where
    // `component="Button"` / `"$Collection/Name"` spellings became part of
    // the on-disk vocabulary. (`>=` so the guard reads as the layout rule,
    // not as a tautology of the current constant.)
    let refs = crate::project::refs_ctx::build_ref_table(
        &doc.components,
        &doc.variables,
        PROJECT_VERSION >= 4,
    );
    project_designs(&mut files, doc, &refs, cache, sources)?;
    Ok(files)
}

/// The small, mergeable doc-level files under `doc/`. Note what is *absent*:
/// `active_page`, `selection`, `viewport`, and `history` are presence state
/// and never reach disk.
///
/// Each file holds the field exactly as `Doc`'s own serialization would emit
/// it, including the `skip_serializing_if` cases, where the whole-document
/// projection had no key and the writer substituted an empty object — the
/// bytes must not move when a document gains or loses its first variable.
pub(crate) fn project_doc_singletons(files: &mut ProjectedFiles, doc: &Doc) -> Result<()> {
    let doc_dir = PathBuf::from(DOC_DIR);
    if !doc.styles.is_empty() {
        files.insert(
            doc_dir.join(STYLES_JSON),
            Arc::new(json_bytes(&serde_json::to_value(&doc.styles)?)?),
        );
    }
    let variables = if doc.variables.is_empty() {
        json!({})
    } else {
        serde_json::to_value(&doc.variables)?
    };
    let motion = if doc.motion.is_empty() {
        json!({})
    } else {
        serde_json::to_value(&doc.motion)?
    };
    let singletons = [
        (METADATA_JSON, serde_json::to_value(&doc.metadata)?),
        (
            ASSET_LIBRARY_JSON,
            serde_json::to_value(&doc.asset_library)?,
        ),
        (VARIABLES_JSON, variables),
        (ACTIVE_MODES_JSON, serde_json::to_value(&doc.active_modes)?),
        (MOTION_JSON, motion),
        (FLOW_START_JSON, serde_json::to_value(doc.flow_start)?),
        (FLOWS_JSON, serde_json::to_value(&doc.flows)?),
        (PRESENTATION_JSON, serde_json::to_value(&doc.presentation)?),
    ];
    for (name, value) in singletons {
        files.insert(doc_dir.join(name), Arc::new(json_bytes(&value)?));
    }
    Ok(())
}

/// Where one node's file belongs in the tree.
#[derive(Clone)]
enum Bucket {
    /// `components/<slug>/` — the nearest ancestor-or-self is a
    /// `ComponentDef.root`.
    Component(String),
    /// `pages/<slug>/` — the parent chain tops out at a page root.
    Page(String),
    /// `pages/_loose/nodes/` — orphans: neither of the above.
    Loose,
}

/// Assign every design a unique directory slug from its name. Collisions get
/// deterministic `-2`, `-3`, … suffixes in id order, so the slug set is a pure
/// function of the doc (the byte-determinism contract).
pub(crate) fn design_slugs<Id: Ord + Copy>(
    named: impl IntoIterator<Item = (Id, String)>,
    fallback: &str,
) -> BTreeMap<Id, String> {
    let mut items: Vec<(Id, String)> = named.into_iter().collect();
    items.sort_by_key(|(id, _)| *id);
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut slugs = BTreeMap::new();
    for (id, name) in items {
        let base = slugify(&name, fallback);
        let mut slug = base.clone();
        let mut suffix = 2u64;
        while !used.insert(slug.clone()) {
            slug = format!("{base}-{suffix}");
            suffix += 1;
        }
        slugs.insert(id, slug);
    }
    slugs
}

/// What [`upgrade_project`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectUpgrade {
    /// The layout version the project had.
    pub from: u32,
    /// The layout version it has now ([`PROJECT_VERSION`] after an upgrade).
    pub to: u32,
}

/// Bring a project folder up to the current layout now, instead of on its
/// next save: read it at whatever layout it has and write it back, which
/// moves files to where the current layout keeps them and removes the old
/// ones (layout v5 moves each component set's variants into the set's folder
/// and drops `components/sets.json`). A project already at the current
/// layout is left untouched. Nothing is lost: every design, asset and
/// workspace file round-trips.
#[cfg(feature = "native")]
pub fn upgrade_project(dir: &Path) -> Result<ProjectUpgrade> {
    let from = super::layout::read_manifest(dir)?.version;
    if from >= PROJECT_VERSION {
        return Ok(ProjectUpgrade { from, to: from });
    }
    let (doc, assets) = super::read::read_project_tree(dir)?;
    write_project_tree(dir, &doc, &assets)?;
    Ok(ProjectUpgrade {
        from,
        to: super::layout::read_manifest(dir)?.version,
    })
}

/// Predicted page and component directories for a document. Session source
/// buffers use stable ids; this maps them to the writer's current name slugs
/// before a save, including after a canvas rename.
pub fn projected_design_dirs(
    doc: &Doc,
) -> (BTreeMap<NodeId, PathBuf>, BTreeMap<ComponentId, PathBuf>) {
    let pages = design_slugs(
        doc.pages.iter().map(|page| {
            let name = doc
                .scene
                .get(*page)
                .map(|node| node.name.clone())
                .unwrap_or_default();
            (*page, name)
        }),
        "page",
    )
    .into_iter()
    .map(|(id, slug)| (id, PathBuf::from(PAGES_DIR).join(slug)))
    .collect();
    let components = super::component_dirs::component_dirs(doc).components;
    (pages, components)
}

/// Everything a writer needs to place nodes in the tree: directory slugs for
/// pages, components and sets, and every scene node grouped by the design
/// directory it belongs to, in sorted-key order (the determinism contract).
/// Shared by the FNX projection and the web projection, so both formats file
/// every node in the same place.
pub(crate) struct DesignGrouping {
    pub(crate) page_slugs: BTreeMap<NodeId, String>,
    pub(crate) component_slugs: BTreeMap<ComponentId, String>,
    pub(crate) set_dirs: BTreeMap<ComponentId, PathBuf>,
    /// Component design root → its directory under `components/`.
    pub(crate) component_roots: BTreeMap<NodeId, String>,
    /// Page slug → the page's nodes.
    pub(crate) page_nodes: BTreeMap<String, Vec<NodeId>>,
    /// Component directory → the design's nodes.
    pub(crate) comp_nodes: BTreeMap<String, Vec<NodeId>>,
    pub(crate) loose: Vec<NodeId>,
}

pub(crate) fn design_grouping(doc: &Doc) -> Result<DesignGrouping> {
    // v3: design directories are named by a slug of the design's name; the
    // ids move into the JSON headers (`page.json` "id", `def.json`).
    let page_slugs: BTreeMap<NodeId, String> = design_slugs(
        doc.pages.iter().map(|page| {
            let name = doc
                .scene
                .get(*page)
                .map(|node| node.name.clone())
                .unwrap_or_default();
            (*page, name)
        }),
        "page",
    );
    // v5: a standalone component is `components/<slug>/`; a variant is
    // `components/<set>/<variant>/` beside its set's `set.json`. The bucket
    // key is the path under `components/`.
    let component_dirs = super::component_dirs::component_dirs(doc);
    let component_slugs: BTreeMap<ComponentId, String> = component_dirs
        .components
        .iter()
        .map(|(cid, dir)| {
            let under = dir.strip_prefix(COMPONENTS_DIR).unwrap_or(dir);
            (*cid, under.to_string_lossy().replace('\\', "/"))
        })
        .collect();

    // Design root → directory slug for the two kinds of design roots.
    let mut component_roots: BTreeMap<NodeId, String> = BTreeMap::new();
    for (cid, def) in &doc.components.defs {
        let slug = component_slugs.get(cid).ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("component {cid} has no directory slug"))
        })?;
        component_roots.insert(def.root, slug.clone());
    }
    let mut page_dirs: BTreeMap<NodeId, String> = BTreeMap::new();
    for page in &doc.pages {
        let slug = page_slugs.get(page).ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("page {page} has no directory slug"))
        })?;
        page_dirs.insert(*page, slug.clone());
    }

    // Keys are sorted (determinism contract) then grouped by their design.
    let mut keyed_nodes: Vec<(String, NodeId)> = Vec::with_capacity(doc.scene.len());
    for id in scene_node_ids(doc)? {
        keyed_nodes.push((json_key(&id)?, id));
    }
    keyed_nodes.sort();
    let mut page_nodes: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
    let mut comp_nodes: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
    let mut loose: Vec<NodeId> = Vec::new();
    let mut classified = BTreeMap::new();
    for (_, id) in keyed_nodes {
        match classify(
            &doc.scene,
            id,
            &component_roots,
            &page_dirs,
            &mut classified,
        ) {
            Bucket::Component(cdir) => comp_nodes.entry(cdir).or_default().push(id),
            Bucket::Page(pdir) => page_nodes.entry(pdir).or_default().push(id),
            Bucket::Loose => loose.push(id),
        }
    }
    Ok(DesignGrouping {
        page_slugs,
        component_slugs,
        set_dirs: component_dirs.sets,
        component_roots,
        page_nodes,
        comp_nodes,
        loose,
    })
}

/// `pages/<slug>/page.json`, `components/…/def.json` and
/// `components/<set>/set.json` — the design headers both formats share.
pub(crate) fn project_design_headers(
    files: &mut ProjectedFiles,
    doc: &Doc,
    grouping: &DesignGrouping,
) -> Result<()> {
    // pages/<slug>/page.json — id + name + order. The id is the page's
    // identity of record (the directory name is only a readable projection).
    // `order` is the position in `doc.pages` today; the fractional-IndexKey
    // ordering discipline (spec 02 §1, a shared prerequisite of spec 09)
    // replaces this u32 with an order key string when that migration lands.
    for (order, page) in doc.pages.iter().enumerate() {
        let mut header = Map::new();
        header.insert("id".to_owned(), Value::from(page.to_string()));
        if let Some(node) = doc.scene.get(*page) {
            header.insert("name".to_owned(), Value::from(node.name.clone()));
        }
        header.insert("order".to_owned(), Value::from(order as u32));
        let slug = grouping.page_slugs.get(page).ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("page {page} has no directory slug"))
        })?;
        files.insert(
            PathBuf::from(PAGES_DIR).join(slug).join(PAGE_JSON),
            Arc::new(json_bytes(&Value::Object(header))?),
        );
    }

    // components/…/def.json + components/<set>/set.json — each def and set
    // exactly as `Doc` serializes it (both carry their id).
    for (cid, def) in &doc.components.defs {
        let slug = grouping.component_slugs.get(cid).ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("component {cid} has no directory slug"))
        })?;
        files.insert(
            PathBuf::from(COMPONENTS_DIR).join(slug).join(DEF_JSON),
            Arc::new(json_bytes(&serde_json::to_value(def)?)?),
        );
    }
    for (set_id, set) in &doc.components.sets {
        let set_dir = grouping.set_dirs.get(set_id).ok_or_else(|| {
            FormatError::InvalidProjectTree(format!("set {set_id} has no directory"))
        })?;
        files.insert(
            set_dir.join(SET_JSON),
            Arc::new(json_bytes(&serde_json::to_value(set)?)?),
        );
    }
    Ok(())
}

/// `pages/_loose/nodes/<id>.json` for orphans, which need not form a
/// single-rooted tree.
pub(crate) fn project_loose_nodes(
    files: &mut ProjectedFiles,
    doc: &Doc,
    loose: &[NodeId],
) -> Result<()> {
    for id in loose {
        let node = doc
            .scene
            .get(*id)
            .ok_or_else(|| FormatError::InvalidProjectTree(format!("node {id} vanished")))?;
        files.insert(
            PathBuf::from(PAGES_DIR)
                .join(LOOSE_DIR)
                .join(NODES_DIR)
                .join(format!("{id}.json")),
            Arc::new(json_bytes(&{
                let mut value = serde_json::to_value(node)?;
                crate::project::read::repair_non_finite_geometry(&mut value);
                value
            })?),
        );
    }
    Ok(())
}

/// Page headers, component defs/sets, and one source (or fallback node file)
/// per design.
fn project_designs(
    files: &mut ProjectedFiles,
    doc: &Doc,
    refs: &fanta_fnx::RefTable,
    cache: &mut ProjectWriteCache,
    sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>,
) -> Result<()> {
    let grouping = design_grouping(doc)?;
    project_design_headers(files, doc, &grouping)?;

    // v2: one readable `.fnx` source + an `.ids` sidecar per page / component
    // (was one JSON file per node); `_loose` orphans stay per-node JSON.
    let refs_digest = ref_table_digest(doc);
    let linked = linked_asset_paths(doc)?;
    let page_by_slug: BTreeMap<&String, NodeId> = grouping
        .page_slugs
        .iter()
        .map(|(id, slug)| (slug, *id))
        .collect();
    let component_by_slug: BTreeMap<&String, ComponentId> = grouping
        .component_slugs
        .iter()
        .map(|(id, slug)| (slug, *id))
        .collect();
    let mut live_designs: BTreeSet<PathBuf> = BTreeSet::new();
    for (pdir, group) in &grouping.page_nodes {
        let name = page_by_slug
            .get(pdir)
            .and_then(|id| doc.scene.get(*id))
            .map(|n| n.name.as_str());
        let design_dir = PathBuf::from(PAGES_DIR).join(pdir);
        project_design_cached(
            files,
            doc,
            cache,
            &design_dir,
            PAGE_FNX,
            PAGE_IDS,
            group,
            &design_name(name, "Page"),
            refs,
            &refs_digest,
            &linked,
            sources,
        )
        .map_err(|e| FormatError::InvalidProjectTree(format!("page {pdir}: {e}")))?;
        live_designs.insert(design_dir);
    }
    for (cdir, group) in &grouping.comp_nodes {
        let name = component_by_slug
            .get(cdir)
            .and_then(|id| doc.components.defs.get(id))
            .map(|d| d.name.as_str());
        let design_dir = PathBuf::from(COMPONENTS_DIR).join(cdir);
        project_design_cached(
            files,
            doc,
            cache,
            &design_dir,
            MASTER_FNX,
            MASTER_IDS,
            group,
            &design_name(name, "Component"),
            refs,
            &refs_digest,
            &linked,
            sources,
        )
        .map_err(|e| FormatError::InvalidProjectTree(format!("component {cdir}: {e}")))?;
        live_designs.insert(design_dir);
    }
    cache
        .designs
        .retain(|design_dir, _| live_designs.contains(design_dir));
    if let Some(unknown) = sources
        .keys()
        .find(|design_dir| !live_designs.contains(*design_dir))
    {
        return Err(FormatError::InvalidProjectTree(format!(
            "source override names unknown design {}",
            unknown.display()
        )));
    }
    project_loose_nodes(files, doc, &grouping.loose)
}

/// Every node id in the scene. The scene exposes no whole-map iterator, so
/// the ids are gathered by walking down from the roots; a scene whose nodes
/// are all reachable (the invariant `Scene::validate` enforces on load and
/// `Scene::insert` on edit) is covered exactly. Should the counts disagree —
/// a node whose parent was edited out from under it — fall back to the
/// serialized key set so no node is silently dropped from the tree.
fn scene_node_ids(doc: &Doc) -> Result<Vec<NodeId>> {
    let scene = &doc.scene;
    let mut ids: Vec<NodeId> = Vec::with_capacity(scene.len());
    for root in scene.roots() {
        ids.extend(scene.descendants_of(*root));
    }
    if ids.len() == scene.len() {
        return Ok(ids);
    }
    tracing::warn!(
        target: "fanta::format",
        reachable = ids.len(),
        total = scene.len(),
        "scene has nodes unreachable from its roots; projecting from the serialized key set"
    );
    let value = serde_json::to_value(scene)?;
    let nodes = value
        .get("nodes")
        .and_then(Value::as_object)
        .ok_or_else(|| FormatError::InvalidProjectTree("scene projection missing nodes".into()))?;
    nodes.keys().map(|key| id_from_key(key)).collect()
}

/// A digest of everything besides the nodes that shapes a design's `.fnx`
/// text: the name↔id vocabulary the [`fanta_fnx::RefTable`] is built from,
/// the layout version that decides whether names are emitted at all, and
/// the paths written for linked assets. Mirrors
/// [`crate::project::refs_ctx::build_ref_table`] input for input.
fn ref_table_digest(doc: &Doc) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PROJECT_VERSION.to_le_bytes());
    for (id, def) in &doc.components.defs {
        hasher.update(id.0.to_string().as_bytes());
        hasher.update([0]);
        hasher.update(def.name.as_bytes());
        hasher.update([0]);
    }
    for variable in doc.variables.variables.values() {
        let Some(collection) = doc.variables.collections.get(&variable.collection) else {
            continue;
        };
        hasher.update(variable.id.0.to_string().as_bytes());
        hasher.update([0]);
        hasher.update(collection.name.as_bytes());
        hasher.update([b'/']);
        hasher.update(variable.name.as_bytes());
        hasher.update([0]);
    }
    for (id, asset) in &doc.asset_library {
        if let Some(path) = &asset.path {
            hasher.update(id.0.to_string().as_bytes());
            hasher.update([0]);
            hasher.update(path.as_bytes());
            hasher.update([0]);
        }
    }
    hasher.finalize().into()
}

/// Content fingerprint of one design: its kind, display name, the ref-table
/// digest, and every node's serialization streamed straight into the hash.
/// Two designs with equal fingerprints project to identical files.
fn design_fingerprint(
    doc: &Doc,
    fnx_name: &str,
    fn_name: &str,
    nodes: &[NodeId],
    refs_digest: &[u8; 32],
    styles: &str,
) -> Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update((styles.len() as u64).to_le_bytes());
    hasher.update(styles.as_bytes());
    hasher.update(fnx_name.as_bytes());
    hasher.update([0]);
    hasher.update(fn_name.as_bytes());
    hasher.update([0]);
    hasher.update(refs_digest);
    hasher.update((nodes.len() as u64).to_le_bytes());
    for id in nodes {
        let node = doc
            .scene
            .get(*id)
            .ok_or_else(|| FormatError::InvalidProjectTree(format!("node {id} vanished")))?;
        serde_json::to_writer(&mut hasher, node)?;
        hasher.update([0]);
    }
    Ok(hasher.finalize().into())
}

/// Project one design, reusing the cached bytes when its fingerprint is
/// unchanged since the last write and regenerating (and re-memoizing) it
/// otherwise.
#[allow(clippy::too_many_arguments)]
fn project_design_cached(
    files: &mut ProjectedFiles,
    doc: &Doc,
    cache: &mut ProjectWriteCache,
    design_dir: &Path,
    fnx_name: &str,
    ids_name: &str,
    nodes: &[NodeId],
    fn_name: &str,
    refs: &fanta_fnx::RefTable,
    refs_digest: &[u8; 32],
    linked: &BTreeMap<String, String>,
    sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>,
) -> Result<()> {
    if let Some((source, sidecar)) = sources.get(design_dir) {
        files.extend(source_files(
            design_dir,
            fnx_name,
            placed_source(design_dir, source),
        )?);
        files.insert(design_dir.join(ids_name), Arc::new(sidecar.clone()));
        cache.designs.remove(design_dir);
        return Ok(());
    }
    let styles = cache
        .root
        .as_ref()
        .zip(super::styles::styles_name(fnx_name))
        .and_then(|(root, name)| {
            fs::read_to_string(root.join(design_dir).join(name)).ok()
        })
        .unwrap_or_default();
    let fingerprint = design_fingerprint(doc, fnx_name, fn_name, nodes, refs_digest, &styles)?;
    if let Some(cached) = cache.designs.get(design_dir)
        && cached.fingerprint == fingerprint
    {
        for (relative, bytes) in &cached.files {
            files.insert(relative.clone(), bytes.clone());
        }
        return Ok(());
    }
    let mut values: Vec<Value> = Vec::with_capacity(nodes.len());
    for id in nodes {
        let node = doc
            .scene
            .get(*id)
            .ok_or_else(|| FormatError::InvalidProjectTree(format!("node {id} vanished")))?;
        let mut value = serde_json::to_value(node)?;
        // A non-finite number would be written as `null` and fail the read.
        crate::project::read::repair_non_finite_geometry(&mut value);
        write_linked_paths(&mut value, linked);
        values.push(value);
    }
    let produced =
        project_fnx_design(design_dir, fnx_name, ids_name, &values, fn_name, refs, &styles)?;
    for (relative, bytes) in &produced {
        files.insert(relative.clone(), bytes.clone());
    }
    cache.designs.insert(
        design_dir.to_path_buf(),
        CachedDesign {
            fingerprint,
            files: produced,
        },
    );
    Ok(())
}

/// A design's `.fnx` source as written into `design_dir`: its `fnx` import
/// points at the project root from that folder (a variant inside its set's
/// folder is one deeper than a page). Non-UTF-8 bytes are left as they are.
pub(crate) fn placed_source(design_dir: &Path, source: &[u8]) -> Vec<u8> {
    match String::from_utf8(source.to_vec()) {
        Ok(text) => {
            fanta_fnx::with_module_depth(text, design_dir.components().count()).into_bytes()
        }
        Err(error) => error.into_bytes(),
    }
}

/// A design's source, styles joined to it or not, as the files it is kept in.
fn source_files(
    design_dir: &Path,
    fnx_name: &str,
    source: Vec<u8>,
) -> Result<Vec<(PathBuf, Arc<Vec<u8>>)>> {
    let (source, styles) = super::styles::separated(fnx_name, source)?;
    let mut files = vec![(design_dir.join(fnx_name), Arc::new(source))];
    if let Some((name, styles)) = super::styles::styles_name(fnx_name).zip(styles) {
        files.push((design_dir.join(name), Arc::new(styles)));
    }
    Ok(files)
}

/// Project one design's `.fnx` source + `.ids` sidecar into `design_dir`. If
/// the bucket can't be encoded as a single-rooted `.fnx` tree (e.g. a
/// multi-root bucket from corrupt data, or a node whose `type` has no JSX tag
/// yet), fall back to per-node JSON under `nodes/` — which the reader still
/// loads — rather than aborting the whole save.
fn project_fnx_design(
    design_dir: &Path,
    fnx_name: &str,
    ids_name: &str,
    nodes: &[Value],
    fn_name: &str,
    refs: &fanta_fnx::RefTable,
    styles: &str,
) -> Result<Vec<(PathBuf, Arc<Vec<u8>>)>> {
    match fanta_fnx::encode_subtree_with(nodes, fn_name, refs) {
        Ok((text, sidecar)) => {
            let text = fanta_fnx::with_module_depth(text, design_dir.components().count());
            let styled = match super::styles::styles_name(fnx_name) {
                // A stylesheet that does not parse is not worth keeping.
                Some(name) => fanta_fnx::derive_styles(&text, styles, name)
                    .or_else(|_| fanta_fnx::derive_styles(&text, "", name))
                    .map_err(|error| {
                        FormatError::InvalidProjectTree(format!("{fnx_name}: {error}"))
                    })?,
                None => None,
            };
            let mut files =
                source_files(design_dir, fnx_name, styled.unwrap_or(text).into_bytes())?;
            files.push((
                design_dir.join(ids_name),
                Arc::new(json_bytes(&serde_json::to_value(&sidecar)?)?),
            ));
            Ok(files)
        }
        Err(e) => {
            tracing::warn!(
                target: "fanta::format",
                dir = %design_dir.display(),
                "fnx encode failed ({e}); writing per-node JSON fallback"
            );
            project_nodes_fallback(&design_dir.join(NODES_DIR), nodes)
        }
    }
}

/// The per-node JSON escape hatch: one `<id>.json` per node, the v1 shape the
/// reader falls back to when a design has no `.fnx`.
fn project_nodes_fallback(
    nodes_dir: &Path,
    nodes: &[Value],
) -> Result<Vec<(PathBuf, Arc<Vec<u8>>)>> {
    let mut produced = Vec::with_capacity(nodes.len());
    for node in nodes {
        let key = node
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| FormatError::InvalidProjectTree("node missing id".into()))?;
        let node_id: NodeId = id_from_key(key)?;
        produced.push((
            nodes_dir.join(format!("{node_id}.json")),
            Arc::new(json_bytes(node)?),
        ));
    }
    Ok(produced)
}

/// A cosmetic function name for a `.fnx` file — the design's display name, or a
/// fallback. The authoritative name is the root node's `name` attribute.
fn design_name(name: Option<&str>, fallback: &str) -> String {
    name.map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

/// Walk the parent chain from `id` upward. The **nearest ancestor-or-self**
/// that is a component root wins (so component subtrees nested under a hidden
/// Components page still file under `components/`); otherwise the chain's top
/// decides: a page root files under that page, anything else is loose. The hop
/// cap guards against parent cycles in hand-edited JSON. Memoizing every
/// traversed ancestor prevents a deep scene from repeating the same walk for
/// each descendant.
fn classify(
    scene: &fanta_doc::Scene,
    id: NodeId,
    component_roots: &BTreeMap<NodeId, String>,
    page_dirs: &BTreeMap<NodeId, String>,
    classified: &mut BTreeMap<NodeId, Bucket>,
) -> Bucket {
    let mut current = id;
    let mut hops = 0usize;
    let mut traversed = Vec::new();
    let bucket = loop {
        if let Some(cdir) = component_roots.get(&current) {
            break Bucket::Component(cdir.clone());
        }
        if let Some(bucket) = classified.get(&current) {
            break bucket.clone();
        }
        traversed.push(current);
        let parent = scene.get(current).and_then(|node| node.parent);
        match parent {
            Some(p) if hops <= scene.len() && scene.contains(p) => {
                current = p;
                hops += 1;
            }
            _ => {
                break match page_dirs.get(&current) {
                    Some(pdir) => Bucket::Page(pdir.clone()),
                    None => Bucket::Loose,
                };
            }
        }
    };
    for traversed_id in traversed {
        classified.insert(traversed_id, bucket.clone());
    }
    bucket
}

/// The assets a save keeps in the `assets/` store: all but the files the
/// document links by project path, which stay where they are (ADR 0033).
pub(crate) fn managed_assets<'a>(
    doc: &Doc,
    assets: &'a BTreeMap<AssetId, Vec<u8>>,
) -> BTreeMap<AssetId, &'a [u8]> {
    assets
        .iter()
        .filter(|(id, _)| {
            doc.asset_library
                .get(id)
                .is_none_or(|asset| asset.path.is_none())
        })
        .map(|(id, bytes)| (*id, bytes.as_slice()))
        .collect()
}

/// The path a source writes for each asset the document links, keyed by the
/// id as the records spell it.
pub(crate) fn linked_asset_paths(doc: &Doc) -> Result<BTreeMap<String, String>> {
    doc.asset_library
        .iter()
        .filter_map(|(id, asset)| Some((id, asset.path.as_ref()?)))
        .map(|(id, path)| Ok((json_key(id)?, path.clone())))
        .collect()
}

/// A node record as a source stores it: an asset linked by project path is
/// written as that path.
pub(crate) fn write_linked_paths(node: &mut Value, linked: &BTreeMap<String, String>) {
    if linked.is_empty() {
        return;
    }
    super::media::for_each_asset_reference(node, &mut |asset| {
        if let Some(path) = asset.as_str().and_then(|id| linked.get(id)) {
            *asset = Value::String(path.clone());
        }
    });
}

/// `doc` as a save into `dir` writes it. A linked image, video or sound
/// whose file is not inside `dir` at its path (Save As, a new project, an
/// import, the web export, or a file deleted since the load) becomes a
/// managed asset: its bytes go into `assets/` and the source names its id,
/// so the save loses nothing. Other linked files are never copied.
#[cfg(feature = "native")]
pub(crate) fn with_absent_links_stored<'a>(
    dir: &Path,
    doc: &'a Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
) -> Cow<'a, Doc> {
    let absent: Vec<AssetId> = doc
        .asset_library
        .iter()
        .filter(|(id, asset)| {
            asset.path.as_deref().is_some_and(|path| {
                super::media::linked_path(path).is_some_and(|relative| !holds_file(dir, &relative))
                    && assets
                        .get(id)
                        .is_some_and(|bytes| super::media::is_linkable_media(path, bytes))
            })
        })
        .map(|(id, _)| *id)
        .collect();
    if absent.is_empty() {
        return Cow::Borrowed(doc);
    }
    let mut stored = doc.clone_for_persist();
    for id in absent {
        if let Some(asset) = stored.asset_library.get_mut(&id) {
            asset.path = None;
        }
    }
    Cow::Owned(stored)
}

/// Whether `relative` names a regular file inside `dir`, through no symlink
/// that leads out of it: the reader's rule for a linked file.
#[cfg(feature = "native")]
fn holds_file(dir: &Path, relative: &Path) -> bool {
    let (Ok(root), Ok(path)) = (fs::canonicalize(dir), fs::canonicalize(dir.join(relative))) else {
        return false;
    };
    path.starts_with(&root) && fs::metadata(&path).is_ok_and(|metadata| metadata.is_file())
}

/// The files the load reported as `asset.damaged`. The document does not
/// hold them, yet they are not stale, even once their bytes are restored
/// (spec 0015 R6).
#[cfg(feature = "native")]
pub(crate) fn unverified_assets(
    warnings: &[super::diagnostic::SourceDiagnostic],
) -> BTreeSet<PathBuf> {
    warnings
        .iter()
        .filter(|finding| finding.code == super::diagnostic::ASSET_DAMAGED)
        .filter_map(|finding| finding.file.as_deref().map(PathBuf::from))
        .collect()
}

/// The files `doc` links by project path that `assets` holds, at their
/// project-relative paths. A save never writes, moves or removes them, even
/// under `assets/` (ADR 0033).
#[cfg(feature = "native")]
pub(crate) fn linked_asset_files<'a>(
    doc: &Doc,
    assets: &'a BTreeMap<AssetId, Vec<u8>>,
) -> BTreeMap<PathBuf, &'a [u8]> {
    doc.asset_library
        .iter()
        .filter_map(|(id, asset)| {
            let path = super::media::linked_path(asset.path.as_deref()?)?;
            Some((path, assets.get(id)?.as_slice()))
        })
        .collect()
}

/// `assets/<family>/<asset-id>.<ext>` — family and extension sniffed from the
/// bytes (see [`super::media`]); the id in the filename is the truth.
pub(crate) fn project_asset_files<'a, B: AsRef<[u8]>>(
    assets: &'a BTreeMap<AssetId, B>,
    media_registry: Option<&MediaRegistry>,
) -> Result<BTreeMap<PathBuf, &'a [u8]>> {
    let mut files = BTreeMap::new();
    for (id, bytes) in assets {
        let bytes = bytes.as_ref();
        let (family, ext) = media_registry
            .and_then(|registry| {
                registry
                    .sniff(bytes)
                    .map(|format| (format.family, format.extension))
            })
            .unwrap_or_else(|| sniff_media(bytes));
        if ![family, ext].into_iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        }) {
            return Err(FormatError::InvalidProjectTree(format!(
                "media registry returned an unsafe asset path for {id}"
            )));
        }
        files.insert(
            PathBuf::from(ASSETS_DIR)
                .join(family)
                .join(format!("{id}.{ext}")),
            bytes,
        );
    }
    Ok(files)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "sha256")]
enum FileState {
    Missing,
    Regular(String),
    Symlink,
}

struct PlannedWrite<'a> {
    relative: PathBuf,
    bytes: &'a [u8],
    old: FileState,
    new_hash: [u8; 32],
}

struct PlannedRemoval {
    relative: PathBuf,
    old: FileState,
}

#[derive(Deserialize, Serialize)]
struct ProjectTransaction {
    version: u32,
    writes: Vec<TransactionWrite>,
    removals: Vec<TransactionRemoval>,
}

#[derive(Deserialize, Serialize)]
struct TransactionWrite {
    relative: PathBuf,
    old: FileState,
    new_sha256: String,
}

#[derive(Deserialize, Serialize)]
struct TransactionRemoval {
    relative: PathBuf,
    old: FileState,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    hash_hex(&digest)
}

fn hash_hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for byte in digest {
        result.push(HEX[usize::from(byte >> 4)] as char);
        result.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    result
}

fn file_state(path: &Path) -> Result<FileState> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FileState::Missing);
        }
        Err(error) => return Err(error.into()),
    };
    if metadata.file_type().is_symlink() {
        return Ok(FileState::Symlink);
    }
    if !metadata.is_file() {
        return Err(FormatError::InvalidProjectTree(format!(
            "a directory occupies generated file {}",
            path.display()
        )));
    }
    Ok(FileState::Regular(sha256_hex(&fs::read(path)?)))
}

fn plan_write<'a>(
    dir: &Path,
    relative: &Path,
    bytes: &'a [u8],
    writes: &mut Vec<PlannedWrite<'a>>,
) -> Result<()> {
    let path = dir.join(relative);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let old = match metadata {
        None => FileState::Missing,
        Some(metadata) if metadata.is_file() => {
            let existing = fs::read(&path)?;
            if existing == bytes {
                return Ok(());
            }
            FileState::Regular(sha256_hex(&existing))
        }
        Some(metadata) if metadata.file_type().is_symlink() => FileState::Symlink,
        Some(_) => {
            return Err(FormatError::InvalidProjectTree(format!(
                "a directory occupies generated file {}",
                path.display()
            )));
        }
    };
    writes.push(PlannedWrite {
        relative: relative.to_path_buf(),
        bytes,
        old,
        new_hash: Sha256::digest(bytes).into(),
    });
    Ok(())
}

fn is_generated_artifact(relative: &Path) -> bool {
    let Some(parts) = relative
        .components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if is_web_artifact(&parts) {
        return true;
    }
    match parts.as_slice() {
        [DOC_DIR, name] => [
            METADATA_JSON,
            ASSET_LIBRARY_JSON,
            VARIABLES_JSON,
            STYLES_JSON,
            ACTIVE_MODES_JSON,
            MOTION_JSON,
            FLOW_START_JSON,
            FLOWS_JSON,
            PRESENTATION_JSON,
        ]
        .contains(name),
        [COMPONENTS_DIR, SETS_JSON] | [ASSETS_DIR, ASSET_INDEX_FILE] => true,
        [PAGES_DIR, _, name] => [PAGE_JSON, PAGE_FNX, PAGE_FSS, PAGE_IDS].contains(name),
        [COMPONENTS_DIR, _, name] => {
            [DEF_JSON, MASTER_FNX, MASTER_FSS, MASTER_IDS, SET_JSON].contains(name)
        }
        // A variant folder is named after the variant, so it can be `nodes`.
        [COMPONENTS_DIR, _, _, name]
            if [DEF_JSON, MASTER_FNX, MASTER_FSS, MASTER_IDS].contains(name) =>
        {
            true
        }
        [PAGES_DIR | COMPONENTS_DIR, _, NODES_DIR, name] => {
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension == "json")
                && Path::new(name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.parse::<NodeId>().is_ok())
        }
        [ASSETS_DIR, _, name] => Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.parse::<AssetId>().is_ok()),
        _ => false,
    }
}

/// The viewer files web storage (spec 0007) writes at the project root.
const WEB_ROOT_FILES: [&str; 8] = [
    "index.html",
    "viewer.js",
    "canvas.js",
    "editor.js",
    "tokens.css",
    "design.css",
    "pages.js",
    "report.json",
];

/// The files web storage (spec 0007) writes beyond the shared set. Managed,
/// so the transactional sync writes them and stale pruning converts a project
/// between storage formats by deleting the other format's files.
fn is_web_artifact(parts: &[&str]) -> bool {
    fn node_raster(name: &str) -> bool {
        let name = Path::new(name);
        name.extension().is_some_and(|extension| extension == "png")
            && name
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem.parse::<NodeId>().is_ok())
    }
    match parts {
        [name] => WEB_ROOT_FILES.contains(name),
        [PAGES_DIR, _, name] => {
            ["page.svg", "page.css", "nodes.json", "map.json"].contains(name) || node_raster(name)
        }
        [COMPONENTS_DIR, _, name] | [COMPONENTS_DIR, _, _, name] => {
            ["master.svg", "master.css", "nodes.json"].contains(name) || node_raster(name)
        }
        _ => false,
    }
}

pub fn is_project_managed_path(relative: &Path) -> bool {
    relative
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
        && (relative == Path::new(FANTA_JSON)
            || relative == Path::new(WORKSPACE_FNX)
            || is_generated_artifact(relative))
}

fn validate_source_override_keys(sources: &BTreeMap<PathBuf, (Vec<u8>, Vec<u8>)>) -> Result<()> {
    for design_dir in sources.keys() {
        let components: Vec<_> = design_dir.components().collect();
        // A variant's design is one folder deeper, inside its set's folder.
        let components = match components.as_slice() {
            [
                root @ std::path::Component::Normal(name),
                std::path::Component::Normal(set),
                variant @ std::path::Component::Normal(_),
            ] if *name == COMPONENTS_DIR
                && set
                    .to_str()
                    .is_some_and(|set| !set.is_empty() && set.bytes().all(slug_byte)) =>
            {
                vec![*root, *variant]
            }
            _ => components,
        };
        let [
            std::path::Component::Normal(root),
            std::path::Component::Normal(slug),
        ] = components.as_slice()
        else {
            return Err(FormatError::InvalidProjectTree(format!(
                "source override path {} must be a page or component directory",
                design_dir.display()
            )));
        };
        let Some(root) = root.to_str() else {
            return Err(FormatError::InvalidProjectTree(format!(
                "source override path {} is not UTF-8",
                design_dir.display()
            )));
        };
        let Some(slug) = slug.to_str() else {
            return Err(FormatError::InvalidProjectTree(format!(
                "source override path {} is not UTF-8",
                design_dir.display()
            )));
        };
        if ![PAGES_DIR, COMPONENTS_DIR].contains(&root)
            || slug.is_empty()
            || !slug.bytes().all(slug_byte)
        {
            return Err(FormatError::InvalidProjectTree(format!(
                "source override path {} is not a projected design directory",
                design_dir.display()
            )));
        }
    }
    Ok(())
}

fn slug_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

fn validate_expected_disk_paths(expected_disk: &BTreeMap<PathBuf, Option<[u8; 32]>>) -> Result<()> {
    for relative in expected_disk.keys() {
        if !is_project_managed_path(relative) {
            return Err(FormatError::InvalidProjectTree(format!(
                "save precondition names an unmanaged path {}",
                relative.display()
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_expected_disk_content(
    dir: &Path,
    expected_disk: &BTreeMap<PathBuf, Option<[u8; 32]>>,
) -> Result<()> {
    const PARALLEL_MINIMUM_FILES: usize = 256;
    const VALIDATION_WORKERS: usize = 4;

    let validate = |relative: &Path, digest: &Option<[u8; 32]>| {
        let expected = digest
            .as_ref()
            .map(|digest| FileState::Regular(hash_hex(digest)))
            .unwrap_or(FileState::Missing);
        validate_unchanged(dir, relative, &expected)
    };
    if expected_disk.len() < PARALLEL_MINIMUM_FILES {
        for (relative, digest) in expected_disk {
            validate(relative, digest)?;
        }
        return Ok(());
    }

    let entries: Vec<_> = expected_disk.iter().collect();
    std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(VALIDATION_WORKERS);
        for chunk in entries.chunks(entries.len().div_ceil(VALIDATION_WORKERS)) {
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
                for &(relative, digest) in chunk {
                    validate(relative, digest)?;
                }
                Ok(())
            });
            workers.push((chunk, worker));
        }
        let mut first_error = None;
        // Join every worker before returning; implicit scoped joins propagate
        // panics, and completion order must not change the first sorted error.
        for (chunk, worker) in workers {
            let result = match worker {
                Ok(worker) => worker.join().unwrap_or_else(|_| {
                    Err(FormatError::InvalidProjectTree(format!(
                        "disk validation worker panicked while checking {}",
                        chunk
                            .first()
                            .map_or(dir, |(relative, _)| relative.as_path())
                            .display()
                    )))
                }),
                Err(error) => Err(FormatError::Io(error)),
            };
            if first_error.is_none() {
                first_error = result.err();
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
}

fn stale_managed_files(dir: &Path, keep: &BTreeSet<&Path>) -> Result<Vec<PlannedRemoval>> {
    let mut removals = Vec::new();
    let mut stack: Vec<PathBuf> = [DOC_DIR, PAGES_DIR, COMPONENTS_DIR, ASSETS_DIR]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    while let Some(relative_dir) = stack.pop() {
        let absolute_dir = dir.join(&relative_dir);
        let metadata = match fs::symlink_metadata(&absolute_dir) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_dir() {
            continue;
        }
        let entries = match sorted_entries(&absolute_dir) {
            Ok(entries) => entries,
            Err(FormatError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(error) => return Err(error),
        };
        for path in entries {
            let Some(name) = path.file_name() else {
                continue;
            };
            let relative = relative_dir.join(name);
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if metadata.is_dir() {
                let root = relative_dir
                    .components()
                    .next()
                    .and_then(|part| part.as_os_str().to_str());
                let depth = relative_dir.components().count();
                let has_header = |header: &str| {
                    keep.contains(relative.join(header).as_path())
                        || fs::symlink_metadata(path.join(header))
                            .is_ok_and(|metadata| metadata.is_file())
                };
                let in_set = |set_dir: &Path| {
                    keep.contains(set_dir.join(SET_JSON).as_path())
                        || fs::symlink_metadata(dir.join(set_dir).join(SET_JSON))
                            .is_ok_and(|metadata| metadata.is_file())
                };
                let scan = match (root, depth) {
                    (Some(ASSETS_DIR), 1) => true,
                    (Some(PAGES_DIR), 1) if name == LOOSE_DIR => true,
                    (Some(PAGES_DIR), 1) => has_header(PAGE_JSON),
                    // A component, or a variant set's folder (v5).
                    (Some(COMPONENTS_DIR), 1) => has_header(DEF_JSON) || has_header(SET_JSON),
                    // A variant inside its set's folder (v5).
                    (Some(COMPONENTS_DIR), 2) if in_set(&relative_dir) => has_header(DEF_JSON),
                    (Some(PAGES_DIR | COMPONENTS_DIR), 2) => name == NODES_DIR,
                    _ => false,
                };
                if scan {
                    stack.push(relative);
                }
            } else if !keep.contains(relative.as_path()) && is_generated_artifact(&relative) {
                removals.push(PlannedRemoval {
                    relative,
                    old: file_state(&path)?,
                });
            }
        }
    }
    removals.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(removals)
}

/// Take out of `removals` the managed asset files the load could not verify:
/// those `reported` names, and those the index on disk lists with other
/// bytes, whoever the caller is. The document does not hold them, yet they
/// are not stale: a save leaves them as they are (spec 0015 R6), even when
/// their bytes were restored since the load. Returns the projected index
/// with their records kept, so the next load checks them against those
/// records instead of taking them for new files, when it has to change.
fn keep_unverified_assets(
    dir: &Path,
    removals: &mut Vec<PlannedRemoval>,
    projected_index: Option<&Arc<Vec<u8>>>,
    reported: &BTreeSet<PathBuf>,
) -> Result<Option<Arc<Vec<u8>>>> {
    let asset_id = |relative: &Path| -> Option<AssetId> {
        if relative.components().next()?.as_os_str() != ASSETS_DIR {
            return None;
        }
        relative.file_stem()?.to_str()?.parse().ok()
    };
    if !removals
        .iter()
        .any(|removal| asset_id(&removal.relative).is_some())
    {
        return Ok(None);
    }
    let index = match fs::read(dir.join(ASSETS_DIR).join(ASSET_INDEX_FILE)) {
        Ok(bytes) => match super::media::read_asset_index(&bytes) {
            Ok(index) => Some(index),
            Err(error) => {
                // Which files verify cannot be told, so none is removed.
                tracing::warn!(
                    target: "fanta::format",
                    "keeping every stale asset file: assets/index.json does not read ({error})"
                );
                removals.retain(|removal| asset_id(&removal.relative).is_none());
                return Ok(None);
            }
        },
        // Without an index every asset file was loaded as it is.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let mut kept = BTreeSet::new();
    removals.retain(|removal| {
        let Some(id) = asset_id(&removal.relative) else {
            return true;
        };
        let other_bytes = match (&index, &removal.old) {
            (Some(index), FileState::Regular(sha256)) => index.lists_other_digest(id, sha256),
            _ => false,
        };
        if !other_bytes && !reported.contains(&removal.relative) {
            return true;
        }
        kept.insert(id);
        false
    });
    match (projected_index, index) {
        (Some(projected), Some(index)) if !kept.is_empty() => Ok(Some(Arc::new(
            super::media::index_bytes_keeping(projected, &index, &kept)?,
        ))),
        _ => Ok(None),
    }
}

fn validate_unchanged(dir: &Path, relative: &Path, expected: &FileState) -> Result<()> {
    let actual = file_state(&dir.join(relative))?;
    if &actual != expected {
        return Err(FormatError::InvalidProjectTree(format!(
            "{} changed while saving the project; retry after reconciling the external edit",
            relative.display()
        )));
    }
    Ok(())
}

#[cfg(feature = "native")]
fn apply_single_change(
    dir: &Path,
    writes: &[PlannedWrite<'_>],
    removals: &[PlannedRemoval],
) -> Result<()> {
    if let Some(write) = writes.first() {
        ensure_no_symlink_ancestors(dir, &write.relative)?;
        validate_unchanged(dir, &write.relative, &write.old)?;
        write_with_parents(&dir.join(&write.relative), write.bytes)?;
        sync_project_parents(dir, &dir.join(&write.relative))?;
    } else if let Some(removal) = removals.first() {
        ensure_no_symlink_ancestors(dir, &removal.relative)?;
        validate_unchanged(dir, &removal.relative, &removal.old)?;
        fs::remove_file(dir.join(&removal.relative))?;
        sync_project_parents(dir, &dir.join(&removal.relative))?;
    }
    Ok(())
}

fn sync_parent_directory(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        sync_directory(parent)?;
    }
    Ok(())
}

fn project_parent_directories(dir: &Path, path: &Path, parents: &mut BTreeSet<PathBuf>) {
    let mut current = path.parent();
    while let Some(parent) = current.filter(|parent| parent.starts_with(dir)) {
        parents.insert(parent.to_path_buf());
        if parent == dir {
            break;
        }
        current = parent.parent();
    }
}

fn sync_project_parents(dir: &Path, path: &Path) -> Result<()> {
    let mut parents = BTreeSet::new();
    project_parent_directories(dir, path, &mut parents);
    sync_directories_deepest_first(parents)
}

fn sync_directories_deepest_first(parents: BTreeSet<PathBuf>) -> Result<()> {
    let mut parents: Vec<_> = parents.into_iter().collect();
    parents.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for parent in parents {
        sync_directory(&parent)?;
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<()> {
    sync_file(&fs::File::open(path)?)?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(feature = "native")]
fn apply_project_transaction(
    dir: &Path,
    writes: &[PlannedWrite<'_>],
    removals: &[PlannedRemoval],
) -> Result<()> {
    let staging = tempfile::Builder::new()
        .prefix(".fanta-transaction-build-")
        .tempdir_in(dir)?;
    let staged_dir = staging.path().join("staged");
    fs::create_dir(&staged_dir)?;
    let mut transaction = ProjectTransaction {
        version: 1,
        writes: Vec::with_capacity(writes.len()),
        removals: removals
            .iter()
            .map(|removal| TransactionRemoval {
                relative: removal.relative.clone(),
                old: removal.old.clone(),
            })
            .collect(),
    };
    for (index, write) in writes.iter().enumerate() {
        let staged = staged_dir.join(format!("{index:08}"));
        write_with_parents(&staged, write.bytes)?;
        if let Ok(metadata) = fs::metadata(dir.join(&write.relative)) {
            fs::set_permissions(&staged, metadata.permissions())?;
        }
        transaction.writes.push(TransactionWrite {
            relative: write.relative.clone(),
            old: write.old.clone(),
            new_sha256: hash_hex(&write.new_hash),
        });
    }
    // Recovery replays the journal on every open and refuses one it cannot
    // validate, so an invalid plan must fail here, before it is in place.
    validate_transaction(&transaction)?;
    write_with_parents(
        &staging.path().join("plan.json"),
        &serde_json::to_vec(&transaction)?,
    )?;
    sync_directory(&staged_dir)?;
    sync_parent_directory(&staging.path().join("plan.json"))?;
    fs::rename(staging.path(), dir.join(TRANSACTION_DIR))?;
    drop(staging.keep());
    sync_parent_directory(&dir.join(TRANSACTION_DIR))?;
    recover_project_transaction_locked(dir, false)
}

pub(super) fn recover_project_transaction(dir: &Path) -> Result<()> {
    if HELD_PROJECT_READ_LOCKS.with(|held| held.borrow().contains(&project_lock_key(dir))) {
        return Ok(());
    }
    let lock = project_lock(dir)?;
    let _guard = lock
        .lock()
        .map_err(|_| FormatError::InvalidProjectTree("project I/O lock is poisoned".to_owned()))?;
    recover_project_transaction_locked(dir, true)
}

fn recover_project_transaction_locked(dir: &Path, verify_staged: bool) -> Result<()> {
    let journal = dir.join(TRANSACTION_DIR);
    let metadata = match fs::symlink_metadata(&journal) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_dir() {
        return Err(FormatError::InvalidProjectTree(format!(
            "{} is not a transaction directory",
            journal.display()
        )));
    }
    let plan_path = journal.join("plan.json");
    let plan_bytes = match fs::read(&plan_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::remove_dir_all(&journal)?;
            sync_parent_directory(&journal)?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let transaction: ProjectTransaction = serde_json::from_slice(&plan_bytes).map_err(|error| {
        FormatError::InvalidProjectTree(format!("{} is invalid: {error}", plan_path.display()))
    })?;
    validate_transaction(&transaction)?;
    let mut parents = BTreeSet::new();
    for (index, write) in transaction.writes.iter().enumerate() {
        let destination = dir.join(&write.relative);
        ensure_no_symlink_ancestors(dir, &write.relative)?;
        let current = file_state(&destination)?;
        if current == FileState::Regular(write.new_sha256.clone()) {
            continue;
        }
        if current != write.old {
            return Err(FormatError::InvalidProjectTree(format!(
                "{} changed during transaction recovery; manual reconciliation is required",
                write.relative.display()
            )));
        }
        let staged = journal.join("staged").join(format!("{index:08}"));
        if !fs::symlink_metadata(&staged)?.file_type().is_file() {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction data for {} is not a regular file",
                write.relative.display()
            )));
        }
        if verify_staged && sha256_hex(&fs::read(&staged)?) != write.new_sha256 {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction data for {} is damaged",
                write.relative.display()
            )));
        }
        ensure_parent_directories(&destination)?;
        fs::rename(staged, &destination)?;
        project_parent_directories(dir, &destination, &mut parents);
    }
    for removal in &transaction.removals {
        let destination = dir.join(&removal.relative);
        ensure_no_symlink_ancestors(dir, &removal.relative)?;
        let current = file_state(&destination)?;
        if current == FileState::Missing {
            continue;
        }
        if current != removal.old {
            return Err(FormatError::InvalidProjectTree(format!(
                "{} changed during transaction recovery; manual reconciliation is required",
                removal.relative.display()
            )));
        }
        fs::remove_file(&destination)?;
        project_parent_directories(dir, &destination, &mut parents);
    }
    sync_directories_deepest_first(parents)?;
    fs::remove_dir_all(&journal)?;
    sync_parent_directory(&journal)?;
    Ok(())
}

fn validate_transaction(transaction: &ProjectTransaction) -> Result<()> {
    if transaction.version != 1 {
        return Err(FormatError::InvalidProjectTree(format!(
            "unsupported project transaction version {}",
            transaction.version
        )));
    }
    let mut seen = BTreeSet::new();
    if transaction
        .removals
        .iter()
        .any(|removal| removal.relative == Path::new(FANTA_JSON))
    {
        return Err(FormatError::InvalidProjectTree(
            "transaction cannot remove fanta.json".to_owned(),
        ));
    }
    for relative in transaction
        .writes
        .iter()
        .map(|write| &write.relative)
        .chain(transaction.removals.iter().map(|removal| &removal.relative))
    {
        if !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction contains a non-project path {}",
                relative.display()
            )));
        }
        if relative != Path::new(FANTA_JSON) && !is_generated_artifact(relative) {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction names an unmanaged path {}",
                relative.display()
            )));
        }
        if !seen.insert(relative) {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction repeats path {}",
                relative.display()
            )));
        }
    }
    for write in &transaction.writes {
        if write.new_sha256.len() != 64
            || !write
                .new_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction has an invalid digest for {}",
                write.relative.display()
            )));
        }
    }
    Ok(())
}

fn ensure_no_symlink_ancestors(dir: &Path, relative: &Path) -> Result<()> {
    let mut ancestor = dir.to_path_buf();
    for component in relative
        .components()
        .take(relative.components().count().saturating_sub(1))
    {
        ancestor.push(component);
        if fs::symlink_metadata(&ancestor).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            return Err(FormatError::InvalidProjectTree(format!(
                "transaction path {} passes through a symlink",
                relative.display()
            )));
        }
    }
    Ok(())
}

fn prune_removed_artifact_directories(dir: &Path, removals: &[PlannedRemoval]) -> Result<()> {
    let mut candidates = BTreeSet::new();
    for removal in removals {
        let mut parent = removal.relative.parent();
        while let Some(relative_dir) = parent.filter(|path| path.components().count() >= 2) {
            candidates.insert(relative_dir.to_path_buf());
            parent = relative_dir.parent();
        }
    }
    let mut candidates: Vec<_> = candidates.into_iter().collect();
    candidates.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for relative_dir in candidates {
        let path = dir.join(relative_dir);
        match fs::remove_dir(&path) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) => {}
            Err(error) => tracing::warn!(
                target: "fanta::format",
                path = %path.display(),
                "could not remove empty generated directory: {error}"
            ),
        }
    }
    Ok(())
}

fn sync_file(file: &fs::File) -> std::io::Result<()> {
    file.sync_all()?;
    SUCCESSFUL_PROJECT_SYNCS.set(SUCCESSFUL_PROJECT_SYNCS.get().wrapping_add(1));
    Ok(())
}

#[cfg(feature = "native")]
pub(super) fn write_with_parents(path: &Path, bytes: &[u8]) -> Result<()> {
    write_with_parents_with(path, |file| file.write_all(bytes))
}

#[cfg(feature = "native")]
fn write_with_parents_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<()> {
    ensure_parent_directories(path)?;
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let result = (|| {
        if let Some(permissions) = permissions {
            temporary.as_file().set_permissions(permissions)?;
        }
        write(temporary.as_file_mut())?;
        sync_file(temporary.as_file())
    })();
    if let Err(error) = result {
        return Err(discard_project_temporary(temporary, error).into());
    }
    if let Err(error) = temporary.persist(path) {
        return Err(discard_project_temporary(error.file, error.error).into());
    }
    Ok(())
}

#[cfg(feature = "native")]
fn discard_project_temporary(
    temporary: tempfile::NamedTempFile,
    primary: std::io::Error,
) -> std::io::Error {
    match temporary.close() {
        Ok(()) => primary,
        Err(cleanup) => std::io::Error::new(
            primary.kind(),
            format!("{primary}; also failed to remove the temporary project file: {cleanup}"),
        ),
    }
}

fn ensure_parent_directories(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(unix)]
    #[test]
    fn unpublished_project_matches_scaffolded_writer_without_file_syncs() -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;

        fn inventory(
            root: &Path,
            directory: &Path,
            entries: &mut BTreeMap<PathBuf, (u32, Option<Vec<u8>>)>,
        ) -> Result<()> {
            for entry in fs::read_dir(directory)? {
                let path = entry?.path();
                let metadata = fs::symlink_metadata(&path)?;
                let relative = path
                    .strip_prefix(root)
                    .map_err(|error| FormatError::InvalidProjectTree(error.to_string()))?
                    .to_path_buf();
                let mode = metadata.permissions().mode() & 0o7777;
                if metadata.is_dir() {
                    entries.insert(relative, (mode, None));
                    inventory(root, &path, entries)?;
                } else if metadata.is_file() {
                    entries.insert(relative, (mode, Some(fs::read(path)?)));
                } else {
                    return Err(FormatError::InvalidProjectTree(
                        "Unexpected staged entry".into(),
                    ));
                }
            }
            Ok(())
        }

        for asset_count in [1, 128] {
            let staged = tempfile::tempdir()?;
            let existing = tempfile::tempdir()?;
            let (document, _, _, _) = cache_fixture();
            let assets = (0..asset_count)
                .map(|index| {
                    let bytes = format!("distinct fresh asset {index}").into_bytes();
                    (crate::asset_id_for_bytes(&bytes), bytes)
                })
                .collect::<BTreeMap<_, _>>();
            assert_eq!(assets.len(), asset_count);
            let report = stage_new_project_tree(staged.path(), &document, &assets)?;
            super::super::scaffold_project_tree(existing.path())?;
            write_project_tree(existing.path(), &document, &assets)?;
            let mut actual = BTreeMap::new();
            let mut expected = BTreeMap::new();
            inventory(staged.path(), staged.path(), &mut actual)?;
            inventory(existing.path(), existing.path(), &mut expected)?;
            assert_eq!(actual, expected);
            assert_eq!(
                staged.path().metadata()?.permissions().mode() & 0o7777,
                existing.path().metadata()?.permissions().mode() & 0o7777
            );
            assert_eq!(
                report.sync_count, 0,
                "publication must supply the durability barrier"
            );
            assert!(report.removed.is_empty());
            assert_eq!(report.written.len(), report.written_hashes.len());
            for (relative, hash) in &report.written_hashes {
                let actual: [u8; 32] =
                    Sha256::digest(fs::read(staged.path().join(relative))?).into();
                assert_eq!(&actual, hash);
            }
            let (reopened, reopened_assets) = super::super::read_project_tree(staged.path())?;
            assert_eq!(project_files(&reopened)?, project_files(&document)?);
            assert_eq!(reopened_assets, assets);
            assert_eq!(
                write_project_tree(staged.path(), &document, &assets)?,
                WriteReport::default()
            );
        }
        Ok(())
    }

    #[test]
    fn unpublished_project_rejects_an_occupied_directory() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let sentinel = directory.path().join("sentinel");
        fs::write(&sentinel, b"existing bytes")?;
        let result =
            stage_new_project_tree(directory.path(), &Doc::new(), &BTreeMap::new());
        assert!(result.is_err());
        assert_eq!(fs::read(&sentinel)?, b"existing bytes");
        assert_eq!(
            fs::read_dir(directory.path())?
                .collect::<std::io::Result<Vec<_>>>()?
                .len(),
            1
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn unpublished_project_rejects_a_linked_directory() -> Result<()> {
        let parent = tempfile::tempdir()?;
        let target = parent.path().join("real");
        let linked = parent.path().join("linked");
        fs::create_dir(&target)?;
        std::os::unix::fs::symlink(&target, &linked)?;
        assert!(stage_new_project_tree(&linked, &Doc::new(), &BTreeMap::new()).is_err());
        assert_eq!(
            fs::read_dir(target)?
                .collect::<std::io::Result<Vec<_>>>()?
                .len(),
            0
        );
        Ok(())
    }

    #[test]
    fn unpublished_file_failure_and_collision_do_not_leave_or_replace_bytes() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("payload");
        let result = write_unpublished_file(&target, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("injected write failure"))
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read_dir(directory.path())?
                .collect::<std::io::Result<Vec<_>>>()?
                .len(),
            0
        );
        fs::write(&target, b"existing")?;
        assert!(write_unpublished_file(&target, |file| file.write_all(b"replacement")).is_err());
        assert_eq!(fs::read(&target)?, b"existing");
        assert_eq!(
            fs::read_dir(directory.path())?
                .collect::<std::io::Result<Vec<_>>>()?
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn sync_count_includes_fresh_transaction_and_editor_support() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let document = Doc::new();
        let assets = BTreeMap::new();
        let fresh = write_project_tree(directory.path(), &document, &assets)?;
        assert_eq!(fresh.written.len(), 10);
        assert!(fresh.removed.is_empty());
        // Ten projected files, one journal, six support files; Unix additionally
        // syncs staged/journal publication, three destination parents, and cleanup.
        assert_eq!(fresh.sync_count, if cfg!(unix) { 24 } else { 17 });
        assert!(!directory.path().join(TRANSACTION_DIR).exists());
        for relative in [
            ".gitignore",
            "fnx.d.ts",
            ".prettierrc.json",
            ".prettierignore",
            "AGENTS.md",
            "fanta.md",
        ] {
            assert!(directory.path().join(relative).is_file());
        }

        let unchanged = write_project_tree(directory.path(), &document, &assets)?;
        assert_eq!(unchanged, WriteReport::default());

        fs::remove_file(directory.path().join("fanta.md"))?;
        let repaired_support = write_project_tree(directory.path(), &document, &assets)?;
        assert!(repaired_support.written.is_empty());
        assert!(repaired_support.removed.is_empty());
        assert_eq!(repaired_support.sync_count, 1);
        assert_eq!(
            fs::read(directory.path().join("fanta.md"))?,
            super::super::layout::FANTA_SPEC.as_bytes()
        );
        Ok(())
    }

    #[test]
    fn sync_count_tracks_single_file_save_and_parent_directories() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut document = Doc::new();
        write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        document.metadata.title = "Changed title".into();

        let changed = write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        assert_eq!(changed.written, vec![PathBuf::from("doc/metadata.json")]);
        assert!(changed.removed.is_empty());
        assert_eq!(changed.sync_count, if cfg!(unix) { 3 } else { 1 });
        let (reopened, assets) = super::super::read_project_tree(directory.path())?;
        assert_eq!(reopened.metadata, document.metadata);
        assert!(assets.is_empty());
        Ok(())
    }

    #[test]
    fn sync_count_tracks_multi_file_transaction_without_double_counting_parents() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let document = Doc::new();
        write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        let mut originals = BTreeMap::new();
        for relative in ["doc/active_modes.json", "doc/variables.json"] {
            let path = directory.path().join(relative);
            let original = fs::read(&path)?;
            let mut changed = original.clone();
            changed.push(b'\n');
            fs::write(path, changed)?;
            originals.insert(PathBuf::from(relative), original);
        }

        let repaired = write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        assert_eq!(
            repaired.written,
            originals.keys().cloned().collect::<Vec<_>>()
        );
        assert!(repaired.removed.is_empty());
        // The two files share doc/ and the project root; each parent is synced once.
        assert_eq!(repaired.sync_count, if cfg!(unix) { 9 } else { 3 });
        for (relative, original) in originals {
            assert_eq!(fs::read(directory.path().join(relative))?, original);
        }
        assert!(!directory.path().join(TRANSACTION_DIR).exists());
        Ok(())
    }

    #[test]
    fn sync_count_tracks_removal_without_a_file_sync() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let document = Doc::new();
        write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        let relative = PathBuf::from(format!("pages/_loose/nodes/{}.json", NodeId::from_u128(19)));
        fs::create_dir_all(directory.path().join("pages/_loose/nodes"))?;
        fs::write(directory.path().join(&relative), b"{}\n")?;

        let removed = write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        assert!(removed.written.is_empty());
        assert_eq!(removed.removed, vec![relative.clone()]);
        assert_eq!(removed.sync_count, if cfg!(unix) { 4 } else { 0 });
        assert!(!directory.path().join(relative).exists());
        assert!(!directory.path().join("pages/_loose").exists());
        Ok(())
    }

    #[test]
    fn sync_count_includes_pending_recovery_before_an_unchanged_save() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut document = Doc::new();
        write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        let relative = PathBuf::from("doc/metadata.json");
        let old = fs::read(directory.path().join(&relative))?;
        document.metadata.title = "Recovered title".into();
        let new = json_bytes(&serde_json::to_value(&document.metadata)?)?;
        let journal = directory.path().join(TRANSACTION_DIR);
        fs::create_dir_all(journal.join("staged"))?;
        fs::write(journal.join("staged/00000000"), &new)?;
        fs::write(
            journal.join("plan.json"),
            serde_json::to_vec(&ProjectTransaction {
                version: 1,
                writes: vec![TransactionWrite {
                    relative: relative.clone(),
                    old: FileState::Regular(sha256_hex(&old)),
                    new_sha256: sha256_hex(&new),
                }],
                removals: Vec::new(),
            })?,
        )?;

        let recovered = write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        assert!(recovered.written.is_empty());
        assert!(recovered.removed.is_empty());
        assert_eq!(recovered.sync_count, if cfg!(unix) { 3 } else { 0 });
        assert_eq!(fs::read(directory.path().join(relative))?, new);
        assert!(!journal.exists());
        assert_eq!(
            write_project_tree(directory.path(), &document, &BTreeMap::new())?,
            WriteReport::default()
        );
        Ok(())
    }

    #[test]
    fn sync_count_excludes_failed_writes_and_other_threads() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let failed = directory.path().join("failed.json");
        let syncs_before = SUCCESSFUL_PROJECT_SYNCS.get();
        let result = write_with_parents_with(&failed, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("injected write failure"))
        });
        assert!(result.is_err());
        assert!(!failed.exists());
        assert_eq!(SUCCESSFUL_PROJECT_SYNCS.get(), syncs_before);

        let path = directory.path().join("other-thread.json");
        let count = std::thread::spawn(move || -> Result<usize> {
            let syncs_before = SUCCESSFUL_PROJECT_SYNCS.get();
            write_with_parents(&path, b"{}\n")?;
            Ok(SUCCESSFUL_PROJECT_SYNCS.get().wrapping_sub(syncs_before))
        })
        .join()
        .map_err(|_| std::io::Error::other("sync worker panicked"))??;
        assert_eq!(count, 1);
        assert_eq!(SUCCESSFUL_PROJECT_SYNCS.get(), syncs_before);
        Ok(())
    }

    #[test]
    fn page_registry_history_cached_save_reorders_prunes_and_restores_page_files() {
        use fanta_doc::{CanvasNode, GroupNode, NodeData, Operation, Transaction};

        let directory = tempfile::tempdir().expect("project directory");
        let mut document = Doc::new();
        let mut first = CanvasNode::new(NodeData::Group(GroupNode::default()));
        first.name = "First".into();
        let first = document.scene.insert(first).expect("first page");
        document.add_page(first);
        document.set_active_page(Some(first));
        let assets = BTreeMap::new();
        let mut cache = ProjectWriteCache::default();
        write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("initial save");

        let mut second = CanvasNode::new(NodeData::Group(GroupNode::default()));
        second.name = "Second".into();
        second.meta = json!({"measurements": {"preserved": "editorial data"}});
        let second_id = second.id;
        document
            .apply_transaction(Transaction {
                label: "Add page".into(),
                ops: vec![
                    Operation::create_node(second.clone()),
                    Operation::SetPageRegistry {
                        old_pages: vec![first],
                        new_pages: vec![first, second_id],
                        old_active_page: Some(first),
                        new_active_page: Some(second_id),
                    },
                ],
            })
            .expect("add page transaction");
        write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("save added page");
        let source =
            crate::locate_page_source(directory.path(), second_id).expect("second page source");
        let source_bytes = fs::read(&source).expect("saved second page");
        let (saved, _) = crate::read_project_tree(directory.path()).expect("reopen added page");
        assert_eq!(saved.pages(), &[first, second_id]);

        document
            .apply(Operation::SetPageRegistry {
                old_pages: vec![first, second_id],
                new_pages: vec![second_id, first],
                old_active_page: Some(second_id),
                new_active_page: Some(second_id),
            })
            .expect("registry-only reorder");
        let reordered = write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("save registry-only reorder");
        assert!(
            reordered
                .written
                .iter()
                .any(|path| path.file_name().is_some_and(|name| name == PAGE_JSON))
        );
        let (saved, _) =
            crate::read_project_tree(directory.path()).expect("reopen reordered pages");
        assert_eq!(saved.pages(), &[second_id, first]);

        document
            .apply_transaction(Transaction {
                label: "Delete page".into(),
                ops: vec![
                    Operation::SetPageRegistry {
                        old_pages: vec![second_id, first],
                        new_pages: vec![first],
                        old_active_page: Some(second_id),
                        new_active_page: Some(first),
                    },
                    Operation::DeleteSubtree {
                        snapshot: vec![second],
                    },
                ],
            })
            .expect("delete page transaction");
        let removed = write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("save deleted page");
        assert!(!source.exists());
        assert!(
            removed
                .removed
                .iter()
                .any(|path| path.file_name().is_some_and(|name| name == PAGE_FNX))
        );
        let (saved, _) = crate::read_project_tree(directory.path()).expect("reopen deleted page");
        assert_eq!(saved.pages(), &[first]);
        assert!(document.undo().expect("undo deletion"));
        write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("save restored page");
        assert_eq!(
            fs::read(&source).expect("restored page source"),
            source_bytes
        );
        let (saved, _) = crate::read_project_tree(directory.path()).expect("reopen restored page");
        assert_eq!(saved.pages(), &[second_id, first]);
        assert_eq!(
            saved.scene.get(second_id).expect("restored page").meta,
            document.scene.get(second_id).expect("live page").meta
        );
        assert!(document.redo().expect("redo deletion"));
        write_project_tree_impl(directory.path(), &document, &assets, &mut cache, &BTreeMap::new(), None, &[])
            .expect("save redone deletion");
        assert!(!source.exists());
    }

    #[test]
    fn prototype_presentation_survives_project_round_trip() {
        let directory = tempfile::tempdir().expect("project directory");
        let mut document = Doc::new();
        let page =
            fanta_doc::CanvasNode::new(fanta_doc::NodeData::Group(fanta_doc::GroupNode::default()));
        let page_id = page.id;
        document.scene.insert(page).expect("insert prototype page");
        document.add_page(page_id);
        document.flow_start = Some(page_id);
        document.flows.push(fanta_doc::Flow {
            name: "Onboarding".into(),
            start: page_id,
        });
        document.presentation = Some(fanta_doc::PresentationConfig {
            device_size: Some([390.0, 844.0]),
            preset: Some("phone".into()),
            landscape: false,
            frame_color: Some(fanta_doc::Color::rgb(0x12, 0x34, 0x56)),
        });
        write_project_tree(directory.path(), &document, &BTreeMap::new())
            .expect("save presentation");
        let (reopened, _) =
            super::super::read_project_tree(directory.path()).expect("reopen presentation");
        assert_eq!(reopened.presentation, document.presentation);
        assert_eq!(reopened.flows, document.flows);
    }

    fn assert_project_source_write_preserves_previous_bytes(name: &str, original: &[u8]) {
        let directory = tempfile::tempdir().expect("project directory");
        let destination = directory.path().join(name);
        write_with_parents(&destination, original).expect("existing project source");

        let error = write_with_parents_with(&destination, |file| {
            file.write_all(b"incomplete new source")?;
            Err(std::io::Error::other("injected source write failure"))
        })
        .expect_err("partial source write must fail");

        assert!(error.to_string().contains("injected source write failure"));
        assert_eq!(
            fs::read(&destination).expect("previous source remains readable"),
            original
        );
        assert_eq!(
            fs::read_dir(destination.parent().expect("source parent"))
                .expect("source directory")
                .count(),
            1,
            "failed writes must not leave temporary sources"
        );
    }

    #[test]
    fn project_source_partial_write_failure_preserves_existing_fnx() {
        assert_project_source_write_preserves_previous_bytes(
            "pages/home/page.fnx",
            b"export default <Frame name=\"Preserved design\" />;\n",
        );
    }

    #[test]
    fn project_source_partial_write_failure_preserves_existing_json() {
        assert_project_source_write_preserves_previous_bytes(
            "doc/metadata.json",
            b"{\"name\":\"Preserved design\",\"schema_version\":1}\n",
        );
    }

    #[test]
    fn asset_partial_write_failure_leaves_no_destination() {
        let directory = tempfile::tempdir().expect("project directory");
        let relative = Path::new("assets/video/clip.mp4");
        let error = write_with_parents_with(&directory.path().join(relative), |file| {
            file.write_all(b"partial video")?;
            Err(std::io::Error::other("injected asset write failure"))
        })
        .expect_err("partial asset write must fail");

        assert!(error.to_string().contains("injected asset write failure"));
        assert!(
            !directory.path().join(relative).exists(),
            "a failed write must not publish an incomplete asset"
        );
        assert_eq!(
            fs::read_dir(directory.path().join("assets/video"))
                .expect("asset directory")
                .count(),
            0,
            "failed writes must clean up their temporary files"
        );
    }

    #[test]
    fn asset_partial_write_retry_round_trips_exact_bytes() {
        let directory = tempfile::tempdir().expect("project directory");
        let bytes = b"\0\0\0\x18ftypisomcomplete generated video".to_vec();
        let asset = crate::asset_id_for_bytes(&bytes);
        let relative = PathBuf::from(format!("assets/video/{asset}.mp4"));
        let error = write_with_parents_with(&directory.path().join(&relative), |file| {
            file.write_all(&bytes[..12])?;
            Err(std::io::Error::other("injected asset write failure"))
        })
        .expect_err("partial asset write must fail");
        assert!(error.to_string().contains("injected asset write failure"));

        let assets = BTreeMap::from([(asset, bytes)]);
        write_project_tree(directory.path(), &Doc::new(), &assets).expect("retry project save");
        let (_, reopened_assets) =
            super::super::read_project_tree(directory.path()).expect("reopen saved project");
        assert_eq!(
            reopened_assets, assets,
            "retry must retain the complete media"
        );
    }

    #[test]
    fn asset_short_existing_file_is_repaired_before_reopen() {
        let directory = tempfile::tempdir().expect("project directory");
        let bytes = b"\x89PNG\r\n\x1a\ncomplete generated image".to_vec();
        let asset = crate::asset_id_for_bytes(&bytes);
        let relative = PathBuf::from(format!("assets/images/{asset}.png"));
        let assets = BTreeMap::from([(asset, bytes.clone())]);
        write_project_tree(directory.path(), &Doc::new(), &assets).expect("initial project save");
        fs::write(directory.path().join(&relative), &bytes[..8])
            .expect("simulate an interrupted write from an older app version");

        let report = write_project_tree(directory.path(), &Doc::new(), &assets)
            .expect("repair project save");
        let (_, reopened_assets) =
            super::super::read_project_tree(directory.path()).expect("reopen repaired project");
        assert_eq!(
            reopened_assets, assets,
            "repair must restore all media bytes"
        );
        assert!(report.written.contains(&relative));
    }

    #[test]
    fn asset_same_length_damage_is_repaired() {
        let directory = tempfile::tempdir().expect("project directory");
        let bytes = b"\x89PNG\r\n\x1a\ncomplete generated image".to_vec();
        let asset = crate::asset_id_for_bytes(&bytes);
        let relative = PathBuf::from(format!("assets/images/{asset}.png"));
        let assets = BTreeMap::from([(asset, bytes.clone())]);
        write_project_tree(directory.path(), &Doc::new(), &assets).expect("initial save");
        let mut damaged = bytes.clone();
        damaged[10] ^= 1;
        fs::write(directory.path().join(&relative), damaged).expect("damage existing asset");

        let report = write_project_tree(directory.path(), &Doc::new(), &assets).expect("repair");
        assert!(report.written.contains(&relative));
        assert_eq!(
            fs::read(directory.path().join(relative)).expect("asset"),
            bytes
        );
    }

    #[test]
    fn regeneration_preserves_unmanaged_files_and_has_an_empty_second_diff() {
        let directory = tempfile::tempdir().expect("project directory");
        let (doc, _, _, _) = cache_fixture();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");
        for relative in [
            "doc/README.md",
            "pages/home/notes.md",
            "components/button/guide.txt",
            "assets/images/license.txt",
            "pages/custom/page.fnx",
            "components/custom/master.fnx",
            "pages/home/notes/deep/plan.txt",
            "assets/images/archive/source.bin",
        ] {
            let path = directory.path().join(relative);
            fs::create_dir_all(path.parent().expect("authored file parent"))
                .expect("author directory");
            fs::write(path, b"hand-authored\n").expect("author file");
        }
        fs::write(directory.path().join(".gitignore"), b"# custom ignore\n")
            .expect("custom ignore");
        for relative in ["doc/empty", "pages/custom-empty", "assets/images/empty"] {
            fs::create_dir_all(directory.path().join(relative)).expect("authored directory");
        }

        let second = write_project_tree(directory.path(), &doc, &BTreeMap::new())
            .expect("second generation");
        assert_eq!(second, WriteReport::default());
        for relative in [
            "doc/README.md",
            "pages/home/notes.md",
            "components/button/guide.txt",
            "assets/images/license.txt",
            "pages/custom/page.fnx",
            "components/custom/master.fnx",
            "pages/home/notes/deep/plan.txt",
            "assets/images/archive/source.bin",
        ] {
            assert_eq!(
                fs::read(directory.path().join(relative)).expect("authored file"),
                b"hand-authored\n"
            );
        }
        assert_eq!(
            fs::read(directory.path().join(".gitignore")).expect("custom ignore"),
            b"# custom ignore\n"
        );
        for relative in ["doc/empty", "pages/custom-empty", "assets/images/empty"] {
            assert!(directory.path().join(relative).is_dir());
        }
        assert!(!directory.path().join(TRANSACTION_DIR).exists());
    }

    #[test]
    fn a_regular_file_at_a_projected_directory_slot_is_preserved() {
        let directory = tempfile::tempdir().expect("project directory");
        let blocker = directory.path().join("pages/home");
        fs::create_dir_all(blocker.parent().expect("pages root")).expect("pages root");
        fs::write(&blocker, b"external file").expect("external blocker");

        write_with_parents(&blocker.join("page.fnx"), b"new source")
            .expect_err("the directory collision must stop the write");
        assert_eq!(
            fs::read(&blocker).expect("external blocker"),
            b"external file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn stale_scan_does_not_follow_a_symlinked_managed_root() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("project directory");
        let doc = Doc::new();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");

        let outside = tempfile::tempdir().expect("outside directory");
        let external_page = outside.path().join("ghost/page.json");
        fs::create_dir_all(external_page.parent().expect("external design"))
            .expect("external design");
        fs::write(&external_page, b"external page").expect("external file");
        symlink(outside.path(), directory.path().join(PAGES_DIR)).expect("managed root link");

        let report = write_project_tree(directory.path(), &doc, &BTreeMap::new())
            .expect("save does not traverse symlink");
        assert_eq!(report, WriteReport::default());
        assert_eq!(
            fs::read(external_page).expect("external file"),
            b"external page"
        );
    }

    #[test]
    fn validated_source_override_preserves_authored_text_without_reprinting() {
        let directory = tempfile::tempdir().expect("project directory");
        let (doc, _, _, _) = cache_fixture();
        let mut cache = ProjectWriteCache::default();
        write_project_tree_impl(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut cache,
            &BTreeMap::new(),
            None,
            &[],
        )
        .expect("initial save");
        let source_path = directory.path().join("pages/home/page.fnx");
        let mut source = b"// Author note retained across canvas saves\n".to_vec();
        source.extend(fs::read(&source_path).expect("generated source"));
        let sidecar =
            fs::read(directory.path().join("pages/home/page.ids.json")).expect("generated IDs");
        let sources = BTreeMap::from([(PathBuf::from("pages/home"), (source.clone(), sidecar))]);

        let report = write_project_tree_impl(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut cache,
            &sources,
            None,
            &[],
        )
        .expect("save authored source");
        assert_eq!(report.written, vec![PathBuf::from("pages/home/page.fnx")]);
        let source_hash: [u8; 32] = Sha256::digest(&source).into();
        assert_eq!(
            report.written_hashes[Path::new("pages/home/page.fnx")],
            source_hash
        );
        assert_eq!(fs::read(&source_path).expect("authored source"), source);
        assert_eq!(
            cache.cached_designs(),
            2,
            "override does not cache a reprint"
        );
        let second = write_project_tree_impl(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut cache,
            &sources,
            None,
            &[],
        )
        .expect("repeat save");
        assert_eq!(second, WriteReport::default());
        super::super::read_project_tree(directory.path()).expect("reopen authored source");
    }

    #[test]
    fn source_override_rejects_unprojected_and_escaping_paths() {
        let directory = tempfile::tempdir().expect("project directory");
        let (doc, _, _, _) = cache_fixture();
        for relative in ["pages/ghost", "pages/../../outside"] {
            let sources = BTreeMap::from([(
                PathBuf::from(relative),
                (b"<Frame />".to_vec(), b"{}".to_vec()),
            )]);
            let error = write_project_tree_impl(
                directory.path(),
                &doc,
                &BTreeMap::new(),
                &mut ProjectWriteCache::default(),
                &sources,
                None,
                &[],
            )
            .expect_err("unprojected source must be rejected");
            assert!(matches!(error, FormatError::InvalidProjectTree(_)));
            assert!(!directory.path().join(FANTA_JSON).exists());
        }
    }

    #[test]
    fn parallel_disk_validation_checks_exact_bytes_missing_files_and_sorted_errors() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let original = b"original file content\n";
        let original_hash: [u8; 32] = Sha256::digest(original).into();
        let mut expected_disk = BTreeMap::new();
        for position in 0..300 {
            let relative = PathBuf::from(format!("pages/page-{position:04}/page.fnx"));
            fs::create_dir_all(directory.path().join(format!("pages/page-{position:04}")))?;
            fs::write(directory.path().join(&relative), original)?;
            expected_disk.insert(relative, Some(original_hash));
        }
        let absent = PathBuf::from("pages/absent/page.fnx");
        expected_disk.insert(absent.clone(), None);
        validate_expected_disk_content(directory.path(), &expected_disk)?;

        let first = PathBuf::from("pages/page-0023/page.fnx");
        let last = PathBuf::from("pages/page-0241/page.fnx");
        let mut external = original.to_vec();
        if let Some(byte) = external.first_mut() {
            *byte ^= 1;
        }
        for relative in [&first, &last] {
            fs::write(directory.path().join(relative), &external)?;
        }
        let error = validate_expected_disk_content(directory.path(), &expected_disk)
            .expect_err("same-size edits in separate chunks must fail");
        assert!(error.to_string().contains(&first.display().to_string()));
        assert!(!error.to_string().contains(&last.display().to_string()));
        assert_eq!(fs::read(directory.path().join(&first))?, external);
        assert_eq!(fs::read(directory.path().join(&last))?, external);

        fs::remove_file(directory.path().join(&first))?;
        let error = validate_expected_disk_content(directory.path(), &expected_disk)
            .expect_err("an earlier deletion takes precedence over later corruption");
        assert!(error.to_string().contains(&first.display().to_string()));
        fs::write(directory.path().join(&first), original)?;
        let error = validate_expected_disk_content(directory.path(), &expected_disk)
            .expect_err("the later same-size edit remains detectable");
        assert!(error.to_string().contains(&last.display().to_string()));
        fs::write(directory.path().join(&last), original)?;
        validate_expected_disk_content(directory.path(), &expected_disk)?;

        fs::create_dir_all(directory.path().join("pages/absent"))?;
        fs::write(directory.path().join(&absent), original)?;
        let error = validate_expected_disk_content(directory.path(), &expected_disk)
            .expect_err("a previously absent file cannot appear unnoticed");
        assert!(error.to_string().contains(&absent.display().to_string()));
        fs::remove_file(directory.path().join(&absent))?;

        #[cfg(unix)]
        {
            fs::remove_file(directory.path().join(&first))?;
            std::os::unix::fs::symlink(
                directory.path().join(&last),
                directory.path().join(&first),
            )?;
            let error = validate_expected_disk_content(directory.path(), &expected_disk)
                .expect_err("an identical symlink target cannot replace a regular file");
            assert!(error.to_string().contains(&first.display().to_string()));
            fs::remove_file(directory.path().join(&first))?;
            fs::write(directory.path().join(&first), original)?;
        }
        validate_expected_disk_content(directory.path(), &expected_disk)
    }

    #[test]
    fn checked_write_rejects_an_external_source_edit_without_overwriting_it() {
        let directory = tempfile::tempdir().expect("project directory");
        let (doc, _, _, _) = cache_fixture();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");
        let relative = PathBuf::from("pages/home/page.fnx");
        let source = fs::read(directory.path().join(&relative)).expect("source");
        let sidecar = fs::read(directory.path().join("pages/home/page.ids.json")).expect("sidecar");
        let sources = BTreeMap::from([(PathBuf::from("pages/home"), (source.clone(), sidecar))]);
        let preconditions =
            BTreeMap::from([(relative.clone(), Some(Sha256::digest(&source).into()))]);
        let mut external = source;
        external.extend_from_slice(b"\n// external edit\n");
        fs::write(directory.path().join(&relative), &external).expect("external edit");

        let error = write_project_tree_checked(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut ProjectWriteCache::default(),
            &sources,
            &preconditions,
        )
        .expect_err("stale baseline must be rejected");
        assert!(error.to_string().contains("changed while saving"));
        assert_eq!(
            fs::read(directory.path().join(relative)).expect("external source"),
            external
        );
        assert!(!directory.path().join(TRANSACTION_DIR).exists());
    }

    #[test]
    fn checked_write_guards_singleton_files_and_rejects_unsafe_paths() {
        let directory = tempfile::tempdir().expect("project directory");
        let doc = Doc::new();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");
        let metadata = PathBuf::from("doc/metadata.json");
        let original = fs::read(directory.path().join(&metadata)).expect("metadata");
        fs::write(directory.path().join(&metadata), b"{}\n").expect("external metadata edit");
        let preconditions =
            BTreeMap::from([(metadata.clone(), Some(Sha256::digest(&original).into()))]);
        let error = write_project_tree_checked(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut ProjectWriteCache::default(),
            &BTreeMap::new(),
            &preconditions,
        )
        .expect_err("external singleton edit must be rejected");
        assert!(error.to_string().contains("changed while saving"));
        assert_eq!(
            fs::read(directory.path().join(&metadata)).expect("metadata"),
            b"{}\n"
        );

        let unsafe_preconditions = BTreeMap::from([(PathBuf::from("doc/../../outside"), None)]);
        let error = write_project_tree_checked(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut ProjectWriteCache::default(),
            &BTreeMap::new(),
            &unsafe_preconditions,
        )
        .expect_err("unsafe precondition must be rejected");
        assert!(error.to_string().contains("unmanaged path"));
    }

    #[test]
    fn checked_write_requires_a_baseline_for_each_generated_file_it_removes() {
        let directory = tempfile::tempdir().expect("project directory");
        let doc = Doc::new();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");
        let relative = PathBuf::from(format!("pages/_loose/nodes/{}.json", NodeId::from_u128(19)));
        let path = directory.path().join(&relative);
        fs::create_dir_all(path.parent().expect("generated file parent"))
            .expect("generated directory");
        let bytes = b"{\"id\":\"stale\"}\n";
        fs::write(&path, bytes).expect("external generated file");

        let error = write_project_tree_checked(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut ProjectWriteCache::default(),
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .expect_err("untracked removal must be rejected");
        assert!(
            error
                .to_string()
                .contains("without a reconciled disk precondition")
        );
        assert_eq!(fs::read(&path).expect("external file"), bytes);

        let preconditions =
            BTreeMap::from([(relative.clone(), Some(Sha256::digest(bytes).into()))]);
        let report = write_project_tree_checked(
            directory.path(),
            &doc,
            &BTreeMap::new(),
            &mut ProjectWriteCache::default(),
            &BTreeMap::new(),
            &preconditions,
        )
        .expect("reconciled removal");
        assert_eq!(report.removed, vec![relative]);
        assert!(!path.exists());
    }

    #[test]
    fn deleted_design_prunes_generated_artifacts_but_keeps_unmanaged_files() {
        let directory = tempfile::tempdir().expect("project directory");
        let (doc, _, _, _) = cache_fixture();
        write_project_tree(directory.path(), &doc, &BTreeMap::new()).expect("initial save");
        fs::write(directory.path().join("pages/home/notes.md"), b"keep")
            .expect("author page notes");
        fs::create_dir_all(directory.path().join("pages/custom-empty"))
            .expect("author empty page directory");
        let mut empty = Doc::new();
        empty.id = doc.id;
        empty.metadata = doc.metadata;
        let report =
            write_project_tree(directory.path(), &empty, &BTreeMap::new()).expect("remove designs");

        for generated in ["page.json", "page.fnx", "page.ids.json"] {
            assert!(
                report
                    .removed
                    .contains(&PathBuf::from("pages/home").join(generated))
            );
            assert!(!directory.path().join("pages/home").join(generated).exists());
        }
        assert_eq!(
            fs::read(directory.path().join("pages/home/notes.md")).expect("page notes"),
            b"keep"
        );
        assert!(directory.path().join("pages/custom-empty").is_dir());
        let (reopened, _) =
            super::super::read_project_tree(directory.path()).expect("reopen retained notes");
        assert!(reopened.pages().is_empty());
        assert!(!directory.path().join(TRANSACTION_DIR).exists());
    }

    #[test]
    fn opening_replays_an_interrupted_multi_file_transaction() {
        let directory = tempfile::tempdir().expect("project directory");
        write_project_tree(directory.path(), &Doc::new(), &BTreeMap::new()).expect("initial save");
        let journal = directory.path().join(TRANSACTION_DIR);
        fs::create_dir_all(journal.join("staged")).expect("journal staging");
        let mut writes = Vec::new();
        for (index, relative) in ["doc/variables.json", "doc/active_modes.json"]
            .into_iter()
            .enumerate()
        {
            let old = fs::read(directory.path().join(relative)).expect("old file");
            let mut new = old.clone();
            new.push(b'\n');
            fs::write(journal.join("staged").join(format!("{index:08}")), &new)
                .expect("stage file");
            writes.push(TransactionWrite {
                relative: PathBuf::from(relative),
                old: FileState::Regular(sha256_hex(&old)),
                new_sha256: sha256_hex(&new),
            });
        }
        fs::write(
            journal.join("plan.json"),
            serde_json::to_vec(&ProjectTransaction {
                version: 1,
                writes,
                removals: Vec::new(),
            })
            .expect("serialize plan"),
        )
        .expect("write plan");
        fs::rename(
            journal.join("staged/00000000"),
            directory.path().join("doc/variables.json"),
        )
        .expect("simulate first applied write");

        super::super::read_project_tree(directory.path()).expect("recovery on open");
        assert!(!journal.exists());
        for relative in ["doc/variables.json", "doc/active_modes.json"] {
            assert!(
                fs::read(directory.path().join(relative))
                    .expect("recovered file")
                    .ends_with(b"\n\n")
            );
        }
    }

    #[test]
    fn design_slugs_suffix_collisions_in_id_order() {
        let slugs = design_slugs(
            vec![
                (NodeId::from_u128(30), "Home".to_owned()),
                (NodeId::from_u128(10), "Home".to_owned()),
                (NodeId::from_u128(20), "Home".to_owned()),
                (NodeId::from_u128(40), "About Us".to_owned()),
            ],
            "page",
        );
        assert_eq!(slugs[&NodeId::from_u128(10)], "home");
        assert_eq!(slugs[&NodeId::from_u128(20)], "home-2");
        assert_eq!(slugs[&NodeId::from_u128(30)], "home-3");
        assert_eq!(slugs[&NodeId::from_u128(40)], "about-us");
    }

    #[test]
    fn design_slugs_never_collide_with_a_literal_suffixed_name() {
        // A page literally named "Home 2" plus two named "Home": the taken
        // "home-2" is skipped deterministically.
        let slugs = design_slugs(
            vec![
                (NodeId::from_u128(1), "Home 2".to_owned()),
                (NodeId::from_u128(2), "Home".to_owned()),
                (NodeId::from_u128(3), "Home".to_owned()),
            ],
            "page",
        );
        assert_eq!(slugs[&NodeId::from_u128(1)], "home-2");
        assert_eq!(slugs[&NodeId::from_u128(2)], "home");
        assert_eq!(slugs[&NodeId::from_u128(3)], "home-3");
    }

    #[test]
    fn design_slugs_are_a_pure_function_of_ids_and_names() {
        let named = || {
            vec![
                (NodeId::from_u128(7), "🎨".to_owned()),
                (NodeId::from_u128(9), String::new()),
                (NodeId::from_u128(8), "Page".to_owned()),
            ]
        };
        let first = design_slugs(named(), "page");
        let second = design_slugs(named(), "page");
        assert_eq!(first, second);
        // Fallback names collide with each other and with a real "Page".
        assert_eq!(first[&NodeId::from_u128(7)], "page");
        assert_eq!(first[&NodeId::from_u128(8)], "page-2");
        assert_eq!(first[&NodeId::from_u128(9)], "page-3");
    }

    #[test]
    fn classification_memo_preserves_nearest_component_and_deep_page_ancestry() {
        use fanta_doc::{CanvasNode, GroupNode, NodeData};

        let mut doc = Doc::new();
        let mut insert = |parent| {
            let mut node = CanvasNode::new(NodeData::Group(GroupNode::default()));
            node.parent = parent;
            doc.scene.insert(node).expect("insert scene node")
        };
        let page = insert(None);
        let outer_component = insert(Some(page));
        let between_components = insert(Some(outer_component));
        let inner_component = insert(Some(between_components));
        let inner_child = insert(Some(inner_component));
        let outer_child = insert(Some(outer_component));
        let mut deep_page_child = insert(Some(page));
        for _ in 0..64 {
            deep_page_child = insert(Some(deep_page_child));
        }
        let orphan = insert(None);

        let components = BTreeMap::from([
            (outer_component, "outer".to_owned()),
            (inner_component, "inner".to_owned()),
        ]);
        let pages = BTreeMap::from([(page, "home".to_owned())]);
        let mut classified = BTreeMap::new();
        assert!(matches!(
            classify(&doc.scene, inner_child, &components, &pages, &mut classified),
            Bucket::Component(name) if name == "inner"
        ));
        assert!(matches!(
            classify(&doc.scene, outer_child, &components, &pages, &mut classified),
            Bucket::Component(name) if name == "outer"
        ));
        assert!(matches!(
            classify(
                &doc.scene,
                deep_page_child,
                &components,
                &pages,
                &mut classified
            ),
            Bucket::Page(name) if name == "home"
        ));
        assert!(classified.len() > 64, "deep ancestry is memoized");
        assert!(matches!(
            classify(&doc.scene, orphan, &components, &pages, &mut classified),
            Bucket::Loose
        ));
    }

    #[test]
    fn unencodable_bucket_falls_back_to_per_node_json() {
        // Two roots in one bucket can't form a single `.fnx` tree → encode
        // fails → the projection must fall back to per-node JSON, NOT abort
        // the save.
        let nodes = vec![
            json!({"type":"group","id":"AAAAAAAAAAAAAAAAAAAAAAAAAA","parent":null,"index":1.0,"name":"A"}),
            json!({"type":"group","id":"BBBBBBBBBBBBBBBBBBBBBBBBBB","parent":null,"index":2.0,"name":"B"}),
        ];
        let files: BTreeMap<PathBuf, Arc<Vec<u8>>> = project_fnx_design(
            Path::new("d"),
            "page.fnx",
            "page.ids.json",
            &nodes,
            "Multi",
            &fanta_fnx::RefTable::default(),
            "",
        )
        .unwrap()
        .into_iter()
        .collect();
        assert!(
            !files.contains_key(Path::new("d/page.fnx")),
            "multi-root bucket must not produce a .fnx"
        );
        assert_eq!(files.len(), 2, "both nodes projected as JSON");
        for key in files.keys() {
            assert!(
                key.starts_with(Path::new("d").join(NODES_DIR)),
                "fell back to nodes/: {key:?}"
            );
        }
    }

    // ---- incremental projection ---------------------------------------------

    /// Two pages with one child each, a component master, a variable, and a
    /// motion clip — enough that every `doc/` singleton takes its non-empty
    /// branch and both design kinds are exercised.
    fn cache_fixture() -> (Doc, NodeId, NodeId, NodeId) {
        use fanta_doc::{
            CanvasNode, ComponentDef, GroupNode, Mode, ModeId, NodeData, Operation, Transform2D,
            VarValue, Variable, VariableCollection, VariableCollectionId, VariableId, VariableType,
        };
        let mut doc = Doc::new();
        let mut page_a = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page_a.name = "Home".to_owned();
        let page_a = doc.scene.insert(page_a).unwrap();
        doc.add_page(page_a);
        let mut page_b = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page_b.name = "About".to_owned();
        let page_b = doc.scene.insert(page_b).unwrap();
        doc.add_page(page_b);
        let mut child_a = CanvasNode::new(NodeData::Group(GroupNode::default()));
        child_a.name = "Card".to_owned();
        child_a.parent = Some(page_a);
        doc.scene.insert(child_a).unwrap();
        let mut child_b = CanvasNode::new(NodeData::Group(GroupNode::default()));
        child_b.name = "Hero".to_owned();
        child_b.parent = Some(page_b);
        child_b.transform = Transform2D::translation(10.0, 10.0);
        let child_b = doc.scene.insert(child_b).unwrap();

        let mut master = CanvasNode::new(NodeData::Group(GroupNode::default()));
        master.name = "Button".to_owned();
        let master = doc.scene.insert(master).unwrap();
        doc.apply(Operation::DefineComponent {
            def: Box::new(ComponentDef {
                id: ComponentId::new(),
                root: master,
                name: "Button".into(),
                variant_of: None,
                props: Vec::new(),
                rev: 0,
                preview_rev: 0,
            }),
        })
        .unwrap();

        let collection_id = VariableCollectionId::new();
        let mode_id = ModeId::new();
        doc.variables.collections.insert(
            collection_id,
            VariableCollection {
                id: collection_id,
                name: "Theme".into(),
                modes: vec![Mode {
                    id: mode_id,
                    name: "Light".into(),
                }],
                default_mode: mode_id,
                variable_order: Vec::new(),
            },
        );
        let variable_id = VariableId::new();
        doc.variables.variables.insert(
            variable_id,
            Variable {
                id: variable_id,
                collection: collection_id,
                name: "Spacing".into(),
                ty: VariableType::Float,
                values_by_mode: BTreeMap::from([(mode_id, VarValue::Float { value: 8.0 })]),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );
        doc.history = fanta_doc::History::new();
        (doc, page_a, page_b, child_b)
    }

    fn legacy_singleton(value: &Value, key: &str, fallback: Value) -> Vec<u8> {
        json_bytes(value.get(key).unwrap_or(&fallback)).unwrap()
    }

    #[test]
    fn singletons_match_the_whole_document_serialization() {
        // The typed per-field emission must reproduce what slicing the
        // whole-document `Value` produced, including the `{}` substituted
        // for a skipped empty registry.
        for doc in [Doc::new(), cache_fixture().0] {
            let value = serde_json::to_value(&doc).unwrap();
            let files = project_files(&doc).unwrap();
            let expect = |name: &str, key: &str, fallback: Value| {
                let bytes = files.get(&PathBuf::from(DOC_DIR).join(name)).unwrap();
                assert_eq!(
                    bytes.as_slice(),
                    legacy_singleton(&value, key, fallback).as_slice(),
                    "{name}"
                );
            };
            expect(METADATA_JSON, "metadata", json!({}));
            expect(VARIABLES_JSON, "variables", json!({}));
            expect(ACTIVE_MODES_JSON, "active_modes", json!({}));
            expect(MOTION_JSON, "motion", json!({}));
            expect(FLOW_START_JSON, "flow_start", Value::Null);
        }
    }

    #[test]
    fn cached_projection_is_byte_identical_and_shares_untouched_designs() {
        let (mut doc, _page_a, _page_b, child_b) = cache_fixture();
        let mut cache = ProjectWriteCache::default();
        let first = project_files_cached(&doc, &mut cache).unwrap();
        let cold = project_files(&doc).unwrap();
        assert_eq!(first, cold);
        assert_eq!(cache.cached_designs(), 3, "two pages + one component");

        // Unchanged document: every design is served from the cache (same
        // allocation), and the output is unchanged.
        let second = project_files_cached(&doc, &mut cache).unwrap();
        assert_eq!(second, first);
        for design_file in [
            "pages/home/page.fnx",
            "pages/about/page.fnx",
            "components/button/master.fnx",
        ] {
            assert!(
                Arc::ptr_eq(
                    &first[Path::new(design_file)],
                    &second[Path::new(design_file)]
                ),
                "{design_file} should be a cache hit"
            );
        }

        // One transform on page B re-projects page B only.
        doc.scene
            .set_transform(child_b, fanta_doc::Transform2D::translation(99.0, 0.0))
            .unwrap();
        let third = project_files_cached(&doc, &mut cache).unwrap();
        assert_eq!(third, project_files(&doc).unwrap());
        assert!(Arc::ptr_eq(
            &second[Path::new("pages/home/page.fnx")],
            &third[Path::new("pages/home/page.fnx")]
        ));
        assert!(Arc::ptr_eq(
            &second[Path::new("components/button/master.fnx")],
            &third[Path::new("components/button/master.fnx")]
        ));
        assert!(!Arc::ptr_eq(
            &second[Path::new("pages/about/page.fnx")],
            &third[Path::new("pages/about/page.fnx")]
        ));
        assert_ne!(
            second[Path::new("pages/about/page.fnx")],
            third[Path::new("pages/about/page.fnx")]
        );
    }

    #[test]
    fn renaming_a_component_reprojects_every_design_that_names_it() {
        // The ref table turns `component=<id>` into `component="Name"` in
        // every design, so a rename must invalidate all of them even though
        // their nodes did not change.
        let (mut doc, _, _, _) = cache_fixture();
        let mut cache = ProjectWriteCache::default();
        let before = project_files_cached(&doc, &mut cache).unwrap();
        let cid = *doc.components.defs.keys().next().unwrap();
        doc.components.defs.get_mut(&cid).unwrap().name = "PrimaryButton".into();
        let after = project_files_cached(&doc, &mut cache).unwrap();
        assert_eq!(after, project_files(&doc).unwrap());
        assert!(!Arc::ptr_eq(
            &before[Path::new("pages/home/page.fnx")],
            &after[Path::new("pages/home/page.fnx")]
        ));
        assert!(after.contains_key(Path::new("components/primarybutton/master.fnx")));
        assert!(!after.contains_key(Path::new("components/button/master.fnx")));
        assert_eq!(cache.cached_designs(), 3, "the stale slug entry is dropped");
    }

    #[test]
    fn moving_a_linked_file_reprojects_the_design_that_shows_it() {
        // The source spells a linked image by the path the asset library
        // holds, not by anything in the node, so the cache must see it.
        use fanta_doc::{BitmapNode, CanvasNode, ImageFitMode, NodeData, ProjectAsset};
        let (mut doc, page, _, _) = cache_fixture();
        let asset = AssetId::from_u128(7);
        let mut image = CanvasNode::new(NodeData::Bitmap(BitmapNode {
            asset,
            natural_size: [2, 2],
            local_size: [2.0, 2.0],
            crop: None,
            fit: ImageFitMode::Fill,
            tint: None,
        }));
        image.parent = Some(page);
        doc.scene.insert(image).unwrap();
        doc.asset_library.insert(
            asset,
            ProjectAsset {
                name: "photo.png".into(),
                kind: fanta_doc::ProjectAssetKind::Image,
                path: Some("images/photo.png".into()),
            },
        );
        let source = |files: &ProjectedFiles| {
            String::from_utf8_lossy(&files[Path::new("pages/home/page.fnx")]).into_owned()
        };
        let mut cache = ProjectWriteCache::default();
        let before = project_files_cached(&doc, &mut cache).unwrap();
        assert!(
            source(&before).contains("\"images/photo.png\""),
            "{}",
            source(&before)
        );
        doc.asset_library.get_mut(&asset).unwrap().path = Some("images/moved.png".into());
        let after = project_files_cached(&doc, &mut cache).unwrap();
        assert_eq!(after, project_files(&doc).unwrap());
        assert!(
            source(&after).contains("\"images/moved.png\""),
            "{}",
            source(&after)
        );
    }

    #[test]
    fn cache_resets_when_a_different_document_is_written_through_it() {
        let (doc_a, _, _, _) = cache_fixture();
        let (doc_b, _, _, _) = cache_fixture();
        assert_ne!(doc_a.id, doc_b.id);
        let mut cache = ProjectWriteCache::default();
        project_files_cached(&doc_a, &mut cache).unwrap();
        let from_shared_cache = project_files_cached(&doc_b, &mut cache).unwrap();
        assert_eq!(from_shared_cache, project_files(&doc_b).unwrap());
        assert_eq!(cache.doc_id, Some(doc_b.id));
        assert_eq!(cache.cached_designs(), 3);
    }
}
