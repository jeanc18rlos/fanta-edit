//! Saving an edited document back to its project directory the way the
//! editor does.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context as _, Result};
use fanta_doc::{AssetId, Doc};
use fanta_format::{WorkspaceSession, WriteReport};

/// Write `doc` over the project at `root` as FNX source and JSON (spec 0015
/// R10). A web-storage project converts on its first save: the writer
/// removes the web files it replaces (R11), so the session's disk snapshot
/// is reconciled afterwards. `warnings` are the open-time loader findings: a
/// design they report as unavailable keeps its files. `snapshots` is false
/// for a host that must never run git on the project (the cloud engine).
pub fn save_project(
    root: &Path,
    session: &mut WorkspaceSession,
    doc: &Doc,
    raw_assets: &BTreeMap<AssetId, Vec<u8>>,
    warnings: &[fanta_format::SourceDiagnostic],
    snapshots: bool,
) -> Result<WriteReport> {
    // Spec 0009 R6: a snapshot before the write when the files changed
    // outside Fanta, and one after it.
    let history = snapshots.then(|| fanta_format::history::History::new(root));
    let mut warnings = warnings.to_vec();
    warnings.extend(history.as_ref().and_then(|history| history.before_save()));
    let report = fanta_format::write_project_tree_with_warnings(root, doc, raw_assets, &warnings)
        .with_context(|| format!("writing Fanta project at {}", root.display()))?;
    session.accept_own_write(&report)?;
    if let Some(finding) = history.and_then(|history| history.after_save()) {
        log::warn!("{}", finding.message);
    }
    Ok(report)
}
