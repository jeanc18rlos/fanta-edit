//! Fanta's design engine without the app: open a project directory, review or
//! edit it with design ops, settle its layout, render its pages and save it
//! back. The cloud engine worker (`fanta-worker`) drives it and the editor
//! shares its code, so nothing here may depend on GPUI.
//!
//! The facade is frozen by `docs/cloud-engine-contracts.md`.

// The wasm engine build compiles out the project facade and the renderer;
// their imports and helpers go dead there while the default build keeps
// full analysis.
#![cfg_attr(not(feature = "native"), allow(dead_code, unused_imports))]

pub mod apply;
pub mod assets;
pub mod clipboard;
pub mod comments;
pub mod component_properties;
pub mod componentize;
pub mod document;
pub mod edit_operations;
#[cfg(feature = "render")]
pub mod export;
pub mod layout;
pub mod pages;
#[cfg(feature = "render")]
pub mod render;
#[cfg(feature = "native")]
pub mod save;
pub mod scene;
#[cfg(feature = "native")]
pub mod sources;
pub mod structure;
pub mod style;
pub mod variant_sets;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, anyhow};
use fanta_design_ops::{
    CommentDraft, DEFAULT_CHILD_LIMIT, DesignOp, DesignSystemQuery, ScreenshotTarget,
};
use fanta_doc::{Doc, NodeData, NodeId, Operation};
use fanta_format::ScopedDesign;
#[cfg(feature = "native")]
use fanta_format::{ArtifactId, WorkspaceSession};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use apply::parse_node_id;
pub use comments::agent_add_comments_op;
pub use document::HeadlessDocument;

/// The longest side a render may have: the most a vision model reads before
/// it downscales.
pub const MAX_RENDER_DIMENSION: u32 = 1568;

/// A page of the open project, as a request names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PageRef {
    /// Its position in the editor's page list: the numbering `inspect`
    /// reports and [`CommentDraft::page`] uses.
    Index { index: usize },
    /// Its root node id in the prefixed form (`n_…`).
    Id { id: String },
    /// The page made by this session's `created`-th [`HeadlessProject::create_page`]
    /// call, counting from 0.
    Created { created: usize },
}

/// One image a render produces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderTarget {
    /// Returned with the image, so a caller can match images to targets.
    pub id: String,
    pub page: PageRef,
    /// Render only this node's region of the page (prefixed id).
    #[serde(default)]
    pub node: Option<String>,
    /// Cap on the longer output side in pixels, at most [`MAX_RENDER_DIMENSION`].
    #[serde(default = "default_render_dimension")]
    pub max_dimension: u32,
    /// Sample this animation clip instead of the unanimated design.
    #[serde(default)]
    pub motion_clip: Option<String>,
    /// Animation sample time in milliseconds; needs `motion_clip`.
    #[serde(default)]
    pub playhead_ms: Option<u32>,
}

fn default_render_dimension() -> u32 {
    MAX_RENDER_DIMENSION
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderedImage {
    pub target_id: String,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The world rectangle the image shows: `[x, y, width, height]`.
    pub bounds: [f64; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
}

/// A project file a save changed, relative to the state it was opened in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Relative to the project root, with `/` separators.
    pub path: String,
    pub status: FileStatus,
    /// Lowercase hex SHA-256 of the new content; `None` for a deleted file.
    pub sha256: Option<String>,
}

/// The most top-level layers `inspect` lists per page.
const INSPECT_FRAME_LIMIT: usize = 200;

/// An open project and the edits made to it since it was opened.
#[cfg(feature = "native")]
pub struct HeadlessProject {
    root: PathBuf,
    document: HeadlessDocument,
    /// The document as last read or saved: what a save compares against.
    baseline: Doc,
    /// The scene's instance and revision at `baseline`.
    saved_scene: (u64, u64),
    /// Nodes whose geometry was solved because the sources left it out. The
    /// next save writes it, as the editor's first save after opening does.
    pending_layout_output_nodes: BTreeSet<NodeId>,
    session: WorkspaceSession,
    pages: Vec<Option<NodeId>>,
    created_pages: Vec<NodeId>,
    loaded_hashes: BTreeMap<String, [u8; 32]>,
    warnings: Vec<fanta_format::SourceDiagnostic>,
    snapshots: bool,
    /// The project's `fonts/` folder, registered until the project drops,
    /// unless the host keeps them to a text context of its own.
    _fonts: fanta_render::ProjectFonts,
}

/// Read the project at `root` as the editor and [`HeadlessProject::open`]
/// both do: the collecting load, then the pixel size of each image linked by
/// path from its file (spec 0015 R4). A linked image that does not decode
/// joins the session's open warnings, which a save is given.
#[cfg(feature = "native")]
pub fn open_project_document(
    root: &Path,
) -> Result<(Doc, BTreeMap<fanta_doc::AssetId, Vec<u8>>, WorkspaceSession)> {
    let (mut doc, raw_assets, mut session) = WorkspaceSession::open_project_document(root)
        .with_context(|| format!("reading Fanta project at {}", root.display()))?;
    let findings = assets::refresh_linked_image_sizes(&mut doc, &raw_assets);
    session.open_warnings.extend(findings);
    Ok((doc, raw_assets, session))
}

#[cfg(feature = "native")]
impl HeadlessProject {
    /// Read the project at `root` the way the editor opens it, solve the
    /// geometry its sources leave out, and record the hash of every file so
    /// [`changeset`] can report what a later [`save`](Self::save) changed.
    /// The fonts in its `fonts/` folder are registered for text laid out
    /// anywhere in this process while it is open (spec 0015 R7).
    pub fn open(root: &Path) -> Result<Self> {
        Self::open_with_fonts(root, fanta_render::register_project_fonts)
    }

    /// [`open`](Self::open), with the fonts in the project's `fonts/` folder
    /// kept to the returned text context instead of registered for the
    /// process: text laid out inside [`TextRenderContext::with`] uses them,
    /// and no other text does. For a host with projects from different
    /// callers open at once, such as the cloud engine, so that one project's
    /// fonts never reach another's text (spec 0015 Q3). Edit, render and save
    /// the project inside the context, or its text is measured without them.
    ///
    /// [`TextRenderContext::with`]: fanta_render::TextRenderContext::with
    pub fn open_with_private_fonts(root: &Path) -> Result<(Self, fanta_render::TextRenderContext)> {
        let fonts = fanta_render::ProjectFonts::read(root);
        let text = fanta_render::TextRenderContext::new(
            fanta_render::LayoutEngine::with_project_fonts(&fonts),
        );
        let project = text.with(|| Self::open_with_fonts(root, |_| fonts))?;
        Ok((project, text))
    }

    fn open_with_fonts(
        root: &Path,
        project_fonts: impl FnOnce(&Path) -> fanta_render::ProjectFonts,
    ) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("resolving {}", root.display()))?;
        let loaded_hashes = hash_project_files(&root)?;
        let (mut doc, raw_assets, session) = open_project_document(&root)?;
        // Overrides that merely restate the master pin an instance and keep
        // master edits from reaching it; the editor drops them on load too.
        fanta_doc::strip_redundant_instance_overrides(&mut doc.scene, &doc.components);
        let visible_page_roots = pages::visible_page_roots(&doc);
        let default_page_root = pages::default_page_root(&doc, &visible_page_roots);
        let mut warnings = session.open_warnings.clone();
        // Before the layout solve below measures text, so it uses them.
        let (fonts, font_findings) = with_font_findings(project_fonts(&root));
        warnings.extend(font_findings);
        let pending_layout_output_nodes = layout::solve_pending(&mut doc).unwrap_or_else(|error| {
            warnings.push(fanta_format::SourceDiagnostic::warning(
                fanta_format::LOAD_OMITTED_GEOMETRY,
                format!("computing omitted source geometry: {error:#}"),
            ));
            BTreeSet::new()
        });
        let page_roots = pages::editor_page_roots(&doc);
        // The active page is runtime state that the project does not store,
        // so pick the page the editor would open on, as it does.
        let default_index = default_page_root
            .and_then(|root| page_roots.iter().position(|page| *page == Some(root)))
            .or_else(|| {
                page_roots
                    .iter()
                    .position(|page| !page.is_some_and(|root| pages::page_hidden(&doc, root)))
            })
            .unwrap_or(0);
        if doc
            .active_page()
            .is_none_or(|active| pages::page_hidden(&doc, active))
        {
            doc.set_active_page(page_roots.get(default_index).copied().flatten());
        }
        let baseline = doc.clone_for_persist();
        let saved_scene = (doc.scene.instance_id(), doc.scene.revision());
        let mut project = Self {
            root,
            document: HeadlessDocument::new(doc, raw_assets),
            baseline,
            saved_scene,
            pending_layout_output_nodes,
            session,
            pages: page_roots,
            created_pages: Vec::new(),
            loaded_hashes,
            warnings,
            snapshots: true,
            _fonts: fonts,
        };
        let substituted = project.missing_fonts().into_iter().map(|(family, used)| {
            fanta_format::SourceDiagnostic::warning(
                fanta_format::FONT_SUBSTITUTED,
                format!(
                    "No project, bundled or installed font provides {family}; text in it renders in {}.",
                    used.as_deref().unwrap_or("a fallback font")
                ),
            )
        });
        project.warnings.extend(substituted);
        Ok(project)
    }

    /// Whether [`save`](Self::save) records snapshots in the project's
    /// `.fanta/history.git`, as the editor's save does. On by default; a host
    /// that works on a throwaway copy of someone else's project turns it off,
    /// so that it never runs git on that copy.
    pub fn set_snapshots(&mut self, enabled: bool) {
        self.snapshots = enabled;
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn doc(&self) -> &Doc {
        self.document.doc()
    }

    /// The open document, for edits beyond design ops and comments.
    pub fn document(&self) -> &HeadlessDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut HeadlessDocument {
        &mut self.document
    }

    /// Problems that did not stop the project from opening, worded for a
    /// person reading a review.
    pub fn warnings(&self) -> &[fanta_format::SourceDiagnostic] {
        &self.warnings
    }

    /// The project summary an engine `inspect` step returns: pages with their
    /// top-level frames, components, the design system, the project's
    /// `fanta.md` rules, motion clips, prototype flows and the font families
    /// the text uses.
    pub fn inspect(&self) -> Result<Value> {
        let doc = &self.document.doc;
        let active = doc.active_page();
        let pages = self
            .pages
            .iter()
            .enumerate()
            .map(|(index, root)| {
                let (name, hidden) = pages::page_label(doc, *root, index);
                let layers = match root {
                    Some(root) => doc.scene.children_of(Some(*root)),
                    None => doc.scene.roots(),
                };
                json!({
                    "index": index,
                    "id": root.map(|root| root.to_string()),
                    "name": scene::truncate_summary_string(&name, scene::SUMMARY_LABEL_CHARS),
                    "hidden": hidden,
                    "active": root.is_some() && *root == active,
                    "source": root.and_then(|root| {
                        let design = if doc.pages().contains(&root) {
                            Some(ScopedDesign::Page(root))
                        } else {
                            doc.components
                                .defs
                                .values()
                                .find(|definition| definition.root == root)
                                .map(|definition| ScopedDesign::Component(definition.id))
                        };
                        design.and_then(|design| self.indexed_design_source(design))
                    }).map(|source| scene::relative_source(Some(&self.root), Some(source))),
                    "frames": layers
                        .iter()
                        .take(INSPECT_FRAME_LIMIT)
                        .filter_map(|id| {
                            let node = doc.scene.get(*id)?;
                            Some(json!({
                                "id": id.to_string(),
                                "kind": node.data.kind_tag(),
                                "name": scene::truncate_summary_string(&node.name, scene::SUMMARY_LABEL_CHARS),
                                "bounds": scene::world_bounds_json(doc, *id),
                            }))
                        })
                        .collect::<Vec<_>>(),
                    "frame_count": layers.len(),
                })
            })
            .collect::<Vec<_>>();
        let (rules, rules_error) = match fanta_design_ops::read_project_design_spec(&self.root) {
            Ok(spec) => (spec.map(|spec| spec.content), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let motion = doc
            .motion
            .clips
            .values()
            .map(|clip| {
                json!({
                    "id": clip.id.to_string(), "name": clip.name, "duration_ms": clip.duration_ms,
                    "track_count": clip.tracks.len(),
                    "fps": clip.settings.fps, "loop_mode": clip.settings.loop_mode,
                    "scope": clip.settings.scope.map(|scope| scope.to_string()),
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "project_id": doc.id.to_string(),
            "schema_version": doc.schema_version,
            "pages": pages,
            "active_page": self.active_page_index().ok(),
            "components": scene::components_json(
                doc,
                Some(&self.root),
                0,
                scene::COMPONENT_OVERVIEW_LIMIT,
                |design| self.indexed_design_source(design),
            ),
            "component_count": doc.components.defs.len(),
            "design_system": scene::design_system_json(
                doc,
                Some(&self.root),
                DesignSystemQuery::default(),
                |design| self.indexed_design_source(design),
            )?,
            "rules": rules,
            "rules_error": rules_error,
            "motion": motion,
            // Every id an agent sends back uses the prefixed form; serde would
            // write the bare ULID files store.
            "flows": doc
                .flows
                .iter()
                .map(|flow| json!({ "name": flow.name, "start": flow.start.to_string() }))
                .collect::<Vec<_>>(),
            "fonts": self.font_families(),
        }))
    }

    /// The font families the project's text names, in its styles and its
    /// rich-text runs.
    pub fn font_families(&self) -> BTreeSet<String> {
        let mut families = BTreeSet::new();
        for root in self.document.doc.scene.roots() {
            for id in self.document.doc.scene.descendants_of(*root) {
                let Some(node) = self.document.doc.scene.get(id) else {
                    continue;
                };
                let (style, runs) = match &node.data {
                    NodeData::Text(text) => (&text.style, &text.style_runs),
                    NodeData::TextPath(text) => (&text.style, &text.style_runs),
                    _ => continue,
                };
                families.extend(
                    std::iter::once(style)
                        .chain(runs.iter().map(|run| &run.style))
                        .map(|style| style.font_family.clone())
                        .filter(|family| !family.is_empty()),
                );
            }
        }
        families
    }

    /// The font families the project names that this machine cannot render,
    /// each with the family renders use instead.
    pub fn missing_fonts(&self) -> Vec<(String, Option<String>)> {
        fanta_render::missing_font_families(self.font_families().iter().map(String::as_str))
    }

    /// The root node of `page`.
    pub fn resolve_page(&self, page: &PageRef) -> Result<NodeId> {
        match page {
            PageRef::Index { index } => self.page_root(*index),
            PageRef::Id { id } => {
                let root = parse_node_id(id)?;
                anyhow::ensure!(self.pages.contains(&Some(root)), "{id} is not a page");
                Ok(root)
            }
            PageRef::Created { created } => self
                .created_pages
                .get(*created)
                .copied()
                .with_context(|| format!("no create_page step made page {created}")),
        }
    }

    /// Add an empty page named `name` after the last authored page, as the
    /// editor's Add Page does, and return its root. It becomes the active
    /// page.
    pub fn create_page(&mut self, name: &str) -> Result<NodeId> {
        let name = name.trim();
        anyhow::ensure!(
            !name.is_empty() && name.len() <= 512,
            "a page name must contain 1–512 bytes"
        );
        anyhow::ensure!(
            !self.document.doc.pages().is_empty(),
            "the project has no pages to add one beside"
        );
        let (root, operations) = pages::add_page_operations(&self.document.doc, name.to_owned());
        self.document.transaction("Add Page", operations)?;
        self.pages = pages::editor_page_roots(&self.document.doc);
        self.created_pages.push(root);
        Ok(root)
    }

    /// Apply `ops` as one transaction, with `page` as the active page that
    /// parentless ops place on. When `commit` is false the batch is checked and
    /// rolled back. The result reports per-op status and created ids, as the
    /// editor's `batch_design` does.
    pub fn apply(
        &mut self,
        page: Option<NodeId>,
        label: &str,
        ops: &[DesignOp],
        commit: bool,
    ) -> Result<Value> {
        anyhow::ensure!(!ops.is_empty(), "the ops list is empty");
        if let Some(page) = page {
            anyhow::ensure!(self.pages.contains(&Some(page)), "{page} is not a page");
        }
        let default_container = page.or_else(|| self.document.doc().active_page());
        let result = self
            .document
            .apply_design_ops(default_container, label, ops, commit)?;
        self.pages = pages::editor_page_roots(self.document.doc());
        Ok(result)
    }

    /// Place agent comments as one undo step labelled `label`. A draft without
    /// a `page` goes on the active page. Returns each draft's new comment id,
    /// or why that draft was refused.
    pub fn add_comments(
        &mut self,
        label: &str,
        drafts: &[CommentDraft],
    ) -> Result<Vec<Result<String>>> {
        let active = self.active_page_index();
        let mut by_page: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut results: Vec<Result<String>> = drafts
            .iter()
            .map(|_| Err(anyhow!("the comment was not placed")))
            .collect();
        for (position, draft) in drafts.iter().enumerate() {
            let page = match (draft.page, &active) {
                (Some(page), _) => page,
                (None, Ok(active)) => *active,
                (None, Err(error)) => {
                    results[position] = Err(anyhow!("{error:#}"));
                    continue;
                }
            };
            by_page.entry(page).or_default().push(position);
        }
        let mut operations = Vec::new();
        for (page, positions) in by_page {
            let root = match self.page_root(page) {
                Ok(root) => root,
                Err(error) => {
                    for position in positions {
                        results[position] = Err(anyhow!("{error:#}"));
                    }
                    continue;
                }
            };
            let page_drafts = positions
                .iter()
                .map(|position| drafts[*position].clone())
                .collect::<Vec<_>>();
            let (outcomes, operation) =
                comments::agent_add_comments_op(&self.document.doc, root, &page_drafts);
            operations.extend(operation);
            for (position, outcome) in positions.into_iter().zip(outcomes) {
                results[position] = outcome;
            }
        }
        self.document.transaction(label, operations)?;
        Ok(results)
    }

    /// Re-solve the auto layout and auto-sized text that edits invalidated.
    pub fn settle_layout(&mut self) -> Result<()> {
        self.document.settle_layout().map(|_moved| ())
    }

    /// `page`'s top-level layers, `depth` levels deep and at most `limit` of
    /// them, in the style projection the editor's `batch_get` returns for
    /// `detail: "style"`.
    pub fn project_page(&self, page: NodeId, depth: u32, limit: usize) -> Result<Vec<Value>> {
        anyhow::ensure!(self.pages.contains(&Some(page)), "{page} is not a page");
        scene::page_scene(
            &self.document.doc,
            page,
            depth,
            limit.clamp(1, DEFAULT_CHILD_LIMIT),
        )
    }

    /// The page `page` names, and the node `node` names (a prefixed id),
    /// which must be on that page.
    pub fn resolve_region(
        &self,
        page: &PageRef,
        node: Option<&str>,
    ) -> Result<(NodeId, Option<NodeId>)> {
        let page = self.resolve_page(page)?;
        let node = node.map(parse_node_id).transpose()?;
        if let Some(node) = node {
            anyhow::ensure!(
                self.document.doc.scene.get(node).is_some(),
                "node {node} does not exist"
            );
            anyhow::ensure!(
                node == page
                    || self
                        .document
                        .doc
                        .scene
                        .ancestors_of(node)
                        .any(|ancestor| ancestor.id == page),
                "node {node} is not on page {page}"
            );
        }
        Ok((page, node))
    }

    pub fn render(&mut self, target: &RenderTarget) -> Result<RenderedImage> {
        let (page, node) = self.resolve_region(&target.page, target.node.as_deref())?;
        self.settle_layout()?;
        let screenshot = render::render_screenshot(
            &self.document.doc,
            self.document.asset_resolver.clone(),
            Some(page),
            node,
            ScreenshotTarget {
                page: None,
                node: None,
                max_dimension: Some(target.max_dimension.min(MAX_RENDER_DIMENSION)),
                motion_clip: target.motion_clip.clone(),
                playhead_ms: target.playhead_ms,
            },
        )?;
        Ok(RenderedImage {
            target_id: target.id.clone(),
            png: screenshot.png,
            width: screenshot.width,
            height: screenshot.height,
            bounds: [
                screenshot.bounds.min_x,
                screenshot.bounds.min_y,
                screenshot.bounds.width(),
                screenshot.bounds.height(),
            ],
        })
    }

    /// Write the edited document back to the project directory as FNX source
    /// and JSON, as every save path does (spec 0015 R10).
    pub fn save(&mut self) -> Result<()> {
        self.settle_layout()?;
        save::save_project(
            &self.root,
            &mut self.session,
            &self.document.doc,
            &self.document.raw_assets,
            &self.warnings,
            self.snapshots,
        )?;
        self.baseline = self.document.doc.clone_for_persist();
        self.saved_scene = (
            self.document.doc.scene.instance_id(),
            self.document.doc.scene.revision(),
        );
        self.pending_layout_output_nodes.clear();
        self.document.assets_changed = false;
        Ok(())
    }

    /// Every operation committed since [`open`](Self::open), in order, with
    /// the geometry each edit's layout solve added: the journal the editor
    /// replays to bring an open document up to date.
    pub fn journal(&self) -> &[Operation] {
        self.document.journal()
    }

    /// The SHA-256 of every project file when it was opened, keyed by its
    /// `/`-separated path relative to the root.
    pub fn loaded_hashes(&self) -> &BTreeMap<String, [u8; 32]> {
        &self.loaded_hashes
    }

    fn page_root(&self, index: usize) -> Result<NodeId> {
        self.pages
            .get(index)
            .with_context(|| {
                format!(
                    "page index {index} is out of range (the project has {} pages)",
                    self.pages.len()
                )
            })?
            .context("the project has no pages")
    }

    /// The active page's index in the editor page order, as agents address
    /// pages.
    pub fn active_page_index(&self) -> Result<usize> {
        let active = self
            .document
            .doc
            .active_page()
            .context("the project has no active page")?;
        self.pages
            .iter()
            .position(|page| *page == Some(active))
            .context("the active page is not in the page list")
    }

    /// The on-disk source file of a page or component, from the session's
    /// artifact index (no directory scan).
    pub fn indexed_design_source(&self, design: ScopedDesign) -> Option<PathBuf> {
        let artifact = ArtifactId::from_scoped(design);
        let metadata = self.session.artifacts.get(&artifact)?;
        let directory = self.root.join(&metadata.design_dir);
        let (fnx, web) = match design {
            ScopedDesign::Page(_) => ("page.fnx", "page.svg"),
            ScopedDesign::Component(_) => ("master.fnx", "master.svg"),
        };
        if self.session.has_indexed_source(&artifact) {
            return Some(directory.join(fnx));
        }
        // A web-storage project that has not been saved since (spec 0015 R11).
        let web = directory.join(web);
        web.is_file().then_some(web)
    }
}

/// Register the fonts in the `fonts/` folder of the project at `root` for
/// text laid out anywhere in this process (spec 0015 R7), as the editor and
/// [`HeadlessProject::open`] do when a project opens. They stay registered
/// until the returned [`fanta_render::ProjectFonts`] drops, and come with a
/// `font.substituted` warning for each file that is not used.
#[cfg(feature = "render")]
pub fn register_project_fonts(
    root: &Path,
) -> (
    fanta_render::ProjectFonts,
    Vec<fanta_format::SourceDiagnostic>,
) {
    with_font_findings(fanta_render::register_project_fonts(root))
}

/// `fonts`, with a `font.substituted` warning for each file in it that is
/// not used.
#[cfg(feature = "render")]
fn with_font_findings(
    fonts: fanta_render::ProjectFonts,
) -> (
    fanta_render::ProjectFonts,
    Vec<fanta_format::SourceDiagnostic>,
) {
    let findings = fonts
        .report
        .unused
        .iter()
        .map(|(file, reason)| {
            fanta_format::SourceDiagnostic::warning(
                fanta_format::FONT_SUBSTITUTED,
                format!("{file} is not used: {reason}."),
            )
            .in_file(file.clone())
        })
        .collect();
    (fonts, findings)
}

/// Whether [`HeadlessProject::open`] failed because a newer Fanta saved the
/// project.
#[cfg(feature = "native")]
pub fn saved_by_newer_fanta(error: &anyhow::Error) -> bool {
    use fanta_format::{FormatError, SessionError};
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<SessionError>(),
            Some(SessionError::Format(FormatError::UnsupportedSchema { .. }))
        ) || matches!(
            cause.downcast_ref::<FormatError>(),
            Some(FormatError::UnsupportedSchema { .. })
        )
    })
}

/// Compare the files under `work_dir` with the hashes they had when the
/// project was opened.
#[cfg(feature = "native")]
pub fn changeset(
    loaded_hashes: &BTreeMap<String, [u8; 32]>,
    work_dir: &Path,
) -> Result<Vec<ChangedFile>> {
    let current = hash_project_files(work_dir)?;
    let mut changes = Vec::new();
    for (path, hash) in &current {
        let status = match loaded_hashes.get(path) {
            None => FileStatus::Added,
            Some(loaded) if loaded != hash => FileStatus::Modified,
            Some(_) => continue,
        };
        changes.push(ChangedFile {
            path: path.clone(),
            status,
            sha256: Some(hex_digest(hash)),
        });
    }
    for path in loaded_hashes.keys() {
        if !current.contains_key(path) {
            changes.push(ChangedFile {
                path: path.clone(),
                status: FileStatus::Deleted,
                sha256: None,
            });
        }
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(changes)
}

/// The SHA-256 of every file under `root`, keyed by its `/`-separated path.
/// Hidden entries (`.git`, editor caches) are not project content.
#[cfg(feature = "native")]
fn hash_project_files(root: &Path) -> Result<BTreeMap<String, [u8; 32]>> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut prefixes = vec![String::new()];
    while !pending.is_empty() {
        let listed = fanta_format::list_folders(&pending);
        let directories = std::mem::take(&mut pending);
        for ((directory, prefix), entries) in directories
            .into_iter()
            .zip(std::mem::take(&mut prefixes))
            .zip(listed)
        {
            for entry in entries.with_context(|| format!("reading {}", directory.display()))? {
                let name = entry.file_name();
                let name = name
                    .to_str()
                    .with_context(|| format!("{} is not UTF-8", entry.path().display()))?;
                if name.starts_with('.') {
                    continue;
                }
                let path = format!("{prefix}{name}");
                let file_type = entry.file_type()?;
                if file_type.is_dir() {
                    pending.push(entry.path());
                    prefixes.push(format!("{path}/"));
                } else if file_type.is_file() {
                    files.push((path, entry.path()));
                }
            }
        }
    }
    let hashes = fanta_format::in_parallel(&files, |(_, path)| {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Sha256::digest(&bytes).into())
    });
    files
        .into_iter()
        .zip(hashes)
        .map(|((name, _), hash): (_, Result<[u8; 32]>)| Ok((name, hash?)))
        .collect()
}

#[cfg(feature = "native")]
fn hex_digest(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanta_doc::{CanvasNode, GroupNode, Transform2D, VectorNode, color::Color};

    struct Fixture {
        directory: tempfile::TempDir,
        home: NodeId,
        about: NodeId,
        card: NodeId,
    }

    /// A two-page project on disk: "Home" holds a white card, "About" a dark
    /// panel.
    fn write_project() -> Fixture {
        let mut doc = Doc::new();
        let mut roots = Vec::new();
        for name in ["Home", "About"] {
            let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
            page.name = name.into();
            let id = page.id;
            doc.apply(Operation::create_node(page)).expect("page");
            doc.add_page(id);
            roots.push(id);
        }
        let mut layers = Vec::new();
        for (page, name, color, x) in [
            (roots[0], "Card", Color::WHITE, 40.0),
            (roots[1], "Panel", Color::BLACK, 0.0),
        ] {
            let mut layer = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
                0.0, 0.0, 120.0, 80.0, color,
            )));
            layer.name = name.into();
            layer.parent = Some(page);
            layer.transform = Transform2D::translation(x, 30.0);
            layers.push(layer.id);
            doc.apply(Operation::create_node(layer)).expect("layer");
        }
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &BTreeMap::new())
            .expect("write the project");
        Fixture {
            directory,
            home: roots[0],
            about: roots[1],
            card: layers[0],
        }
    }

    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(directory) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }

    /// The files under `root` that only web storage writes.
    fn web_storage_files(root: &Path) -> Vec<PathBuf> {
        files_under(root)
            .into_iter()
            .filter_map(|path| path.strip_prefix(root).ok().map(Path::to_path_buf))
            .filter(|path| fanta_format::is_web_storage_file(path))
            .collect()
    }

    /// Spec 0015 A7 (R11): the pristine corpus and a web-storage copy of the
    /// FNX sample convert on their first save. The documents are
    /// property-equal, no web file is left, the manifest no longer says web
    /// storage, and the converted project exports the same web files as the
    /// original did.
    #[test]
    fn web_storage_projects_convert_on_save_and_export_the_same_bytes() {
        fn export(project: &HeadlessProject) -> BTreeMap<PathBuf, std::sync::Arc<Vec<u8>>> {
            let render = crate::export::ProjectRenderSource::new(
                project.doc(),
                project.document().asset_resolver(),
            );
            fanta_format::emit_web_project_tree(
                project.doc(),
                project.document().raw_assets(),
                Some(&render),
                &[],
            )
            .expect("export")
            .0
        }
        fn persisted(doc: &Doc) -> serde_json::Value {
            let mut value = serde_json::to_value(doc).expect("document");
            if let Some(document) = value.as_object_mut() {
                for transient in ["selection", "history", "viewport", "active_page"] {
                    document.remove(transient);
                }
            }
            value
        }
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let sample = tempfile::tempdir().expect("sample copy");
        let (doc, assets) =
            fanta_format::read_project_tree(&manifest_dir.join("../../docs/samples/auth-wizard"))
                .expect("read the sample");
        fanta_format::write_web_project_tree(sample.path(), &doc, &assets, None, &[])
            .expect("write the sample as web storage");
        let corpus = manifest_dir.join("../fanta-format/tests/corpus/pristine");
        for source in [corpus.as_path(), sample.path()] {
            let project = tempfile::tempdir().expect("project");
            for file in files_under(source) {
                let relative = file.strip_prefix(source).expect("inside the source");
                let target = project.path().join(relative);
                std::fs::create_dir_all(target.parent().expect("parent")).expect("folder");
                std::fs::copy(&file, &target).expect("copy");
            }
            assert!(!web_storage_files(project.path()).is_empty());

            let mut original = HeadlessProject::open(project.path()).expect("open web storage");
            original.set_snapshots(false);
            let exported = export(&original);
            let before = persisted(original.doc());
            original.save().expect("the converting save");

            let left = web_storage_files(project.path());
            assert!(left.is_empty(), "{}: the save left {left:?}", source.display());
            let manifest: serde_json::Value = serde_json::from_slice(
                &std::fs::read(project.path().join("fanta.json")).expect("manifest"),
            )
            .expect("manifest json");
            assert_eq!(manifest.get("storage"), None, "{manifest}");
            let converted = HeadlessProject::open(project.path()).expect("open FNX");
            assert_eq!(persisted(converted.doc()), before, "{}", source.display());
            let reexported = export(&converted);
            assert_eq!(
                reexported.keys().collect::<Vec<_>>(),
                exported.keys().collect::<Vec<_>>()
            );
            for (path, bytes) in &exported {
                assert!(
                    reexported.get(path) == Some(bytes),
                    "{}: {} differs after the conversion",
                    source.display(),
                    path.display()
                );
            }
        }
    }

    /// Spec 0015 R11: a web-storage project opens as before, converts to FNX
    /// source on its first save, renders byte-identically before and after,
    /// and keeps no web-storage file behind.
    #[test]
    fn a_web_storage_project_converts_to_fnx_on_save_and_renders_identically() {
        fn render_home(project: &mut HeadlessProject) -> Vec<u8> {
            project
                .render(&RenderTarget {
                    id: "home".into(),
                    page: PageRef::Index { index: 0 },
                    node: None,
                    max_dimension: 300,
                    motion_clip: None,
                    playhead_ms: None,
                })
                .expect("render")
                .png
        }

        let fixture = write_project();
        // Rewrite the fixture as web storage.
        let (doc, assets) = fanta_format::read_project_tree(fixture.directory.path())
            .expect("read the FNX fixture");
        let web = tempfile::tempdir().expect("web directory");
        fanta_format::write_web_project_tree(web.path(), &doc, &assets, None, &[])
            .expect("write the web-storage project");
        assert!(
            files_under(web.path())
                .iter()
                .any(|path| path.ends_with("index.html")),
            "the web fixture must hold the viewer"
        );

        let mut project = HeadlessProject::open(web.path()).expect("open the web project");
        let before = render_home(&mut project);
        project.save().expect("the converting save");
        assert!(
            web.path().join(".fanta/history.git").is_dir(),
            "a save records snapshots unless its host turned them off"
        );
        let left = web_storage_files(web.path());
        assert!(left.is_empty(), "conversion must prune every web file: {left:?}");
        assert!(
            files_under(web.path())
                .iter()
                .any(|path| path.extension().is_some_and(|extension| extension == "fnx"))
        );
        // A second save over the converted tree is a no-op (R5).
        let report = {
            let mut reopened = HeadlessProject::open(web.path()).expect("reopen converted");
            let after = render_home(&mut reopened);
            assert_eq!(before, after, "conversion must not change the render");
            reopened.save().expect("resave");
            changeset(reopened.loaded_hashes(), reopened.root()).expect("changeset")
        };
        let stable: Vec<_> = report
            .iter()
            .filter(|file| file.path != "doc/metadata.json")
            .collect();
        assert!(stable.is_empty(), "a resave rewrites nothing: {report:?}");
    }

    fn finding(page: usize, node: Option<NodeId>, text: &str) -> CommentDraft {
        CommentDraft {
            page: Some(page),
            node: node.map(|node| node.to_string()),
            world: node.is_none().then_some([5.0, 5.0]),
            text: text.into(),
            author: Some("Fanta Review".into()),
            severity: Some("major".into()),
            category: Some("accessibility".into()),
            review_run_id: Some("rev_1".into()),
            ..Default::default()
        }
    }

    /// Rows and columns an agent writes without saying how big they are.
    #[test]
    fn an_auto_layout_frame_without_a_size_fits_its_content() {
        let project = tempfile::tempdir().expect("project");
        let document = HeadlessDocument::empty().expect("empty document");
        fanta_format::write_project_tree(project.path(), document.doc(), &BTreeMap::new())
            .expect("write project");
        let source = files_under(project.path())
            .into_iter()
            .find(|file| file.file_name().is_some_and(|name| name == "page.fnx"))
            .expect("the page");
        let text = std::fs::read_to_string(&source).expect("page source");
        let (head, tail) = match text.rsplit_once("    </Frame>") {
            Some((before, after)) => (before.to_owned(), format!("    </Frame>{after}")),
            None => {
                let (before, after) = text.rsplit_once("/>").expect("an empty page root");
                (format!("{}>\n", before.trim_end()), format!("    </Frame>{after}"))
            }
        };
        let screen = r##"      <Frame name="Screen" width={390} height={844} auto_layout={{"mode": "vertical", "spacing": 16, "padding": [20, 20, 20, 20]}}>
        <Frame name="Row" auto_layout={{"mode": "horizontal", "spacing": 8, "padding": [4, 6, 4, 6]}}>
          <Rect name="One" width={40} height={40} />
          <Rect name="Two" width={30} height={20} />
        </Frame>
        <Frame name="Column" width={200} auto_layout={{"mode": "vertical", "spacing": 10}}>
          <Rect name="Three" width={40} height={40} />
          <Rect name="Four" width={30} height={20} />
        </Frame>
        <Frame name="Pinned" auto_layout={{"mode": "horizontal", "primary_sizing": "fixed"}}>
          <Rect name="Five" width={40} height={40} />
        </Frame>
      </Frame>
"##;
        std::fs::write(&source, format!("{head}{screen}{tail}")).expect("write");

        let opened = HeadlessProject::open(project.path()).expect("open the edit");
        let size = |name: &str| {
            let scene = &opened.doc().scene;
            scene
                .roots()
                .iter()
                .flat_map(|root| scene.descendants_of(*root))
                .filter_map(|id| scene.get(id))
                .find(|node| node.name == name)
                .and_then(|node| node.data.as_group())
                .and_then(|group| group.clip_size.or(group.local_size))
        };
        assert_eq!(size("Screen"), Some([390.0, 844.0]));
        assert_eq!(size("Row"), Some([6.0 + 40.0 + 8.0 + 30.0 + 6.0, 48.0]));
        assert_eq!(size("Column"), Some([200.0, 70.0]));
        assert_eq!(
            size("Pinned").map(|[width, _]| width),
            Some(0.0),
            "a sizing the source states is kept"
        );
    }

    /// An agent writes a page and its stylesheet; the canvas, the tools and the
    /// next agent all work on the same two files.
    #[test]
    fn a_page_and_its_stylesheet_stay_one_design_through_edits() {
        let project = tempfile::tempdir().expect("project");
        let document = HeadlessDocument::empty().expect("empty document");
        fanta_format::write_project_tree(project.path(), document.doc(), &BTreeMap::new())
            .expect("write project");
        let source = files_under(project.path())
            .into_iter()
            .find(|file| file.file_name().is_some_and(|name| name == "page.fnx"))
            .expect("the page");
        let styles = source.with_file_name("page.fss");
        let page = std::fs::read_to_string(&source).expect("page source");
        let opening = page.lines().find(|line| line.trim_start().starts_with("<Frame")).expect("root");
        let root = opening.trim_end().trim_end_matches("/>").trim_end_matches('>').trim_end();
        let rows: String = ["Ana", "Bo", "Cy"]
            .iter()
            .map(|name| {
                format!("        <Frame name=\"Member row\">\n          <Text name=\"Person\" content=\"{name}\" />\n        </Frame>\n")
            })
            .collect();
        let text = format!(
            "import {{ Frame, Text }} from \"../../fnx\";\nimport \"./page.fss\";\nexport default function App() {{\n  return (\n{root}>\n      <Frame name=\"Team\" width={{390}} height={{844}}>\n{rows}      </Frame>\n    </Frame>\n  );\n}}\n"
        );
        std::fs::write(&source, text).expect("write the page");
        std::fs::write(
            &styles,
            ".team { layout: column; gap: 10; }\n/* people */\n.member-row { layout: row; padding: 4 8; width: fill; background: #E5E7EB; }\n.person { font-size: 20; }\n",
        )
        .expect("write the styles");
        assert_eq!(fanta_format::check_project(project.path()).expect("check"), Vec::new());

        let rows_of = |project: &HeadlessProject| -> Vec<CanvasNode> {
            let scene = &project.doc().scene;
            scene
                .roots()
                .iter()
                .flat_map(|root| scene.descendants_of(*root))
                .filter_map(|id| scene.get(id).cloned())
                .filter(|node| node.name == "Member row")
                .collect()
        };
        let paint = |node: &CanvasNode| {
            let group = node.data.as_group().expect("a frame");
            serde_json::to_value(&group.background).expect("paint")["color"].clone()
        };
        let mut opened = HeadlessProject::open(project.path()).expect("open");
        let rows = rows_of(&opened);
        assert_eq!(rows.len(), 3);
        for row in &rows {
            let group = row.data.as_group().expect("a frame");
            let size = group.clip_size.or(group.local_size);
            assert_eq!(size.map(|[width, _]| width), Some(390.0), "fills the column");
            assert_eq!(paint(row), json!({"r": 229, "g": 231, "b": 235, "a": 255}));
        }

        // One row changes on the canvas: the rule stays, the row says it.
        let second = rows[1].id;
        let operations = serde_json::from_value::<Vec<_>>(json!([
            {"op": "set_props", "id": second.to_string(), "fill": "#FDE68A"}
        ]))
        .expect("operations");
        let outcome = opened.apply(None, "Highlight a row", &operations, true).expect("apply");
        assert_eq!(outcome["applied"], true, "{outcome}");
        opened.save().expect("save");
        let saved = std::fs::read_to_string(&source).expect("saved page");
        let rules = std::fs::read_to_string(&styles).expect("saved styles");
        assert!(rules.contains("/* people */") && rules.contains("background: #E5E7EB"), "{rules}");
        assert_eq!(saved.matches("background=").count(), 1, "{saved}");
        assert!(saved.contains("background=\"#FDE68A\""), "{saved}");
        assert!(!saved.contains("//fss"), "{saved}");
        assert_eq!(fanta_format::check_project(project.path()).expect("check"), Vec::new());

        // The rule changes in its file: every row but that one follows.
        std::fs::write(&styles, rules.replace("#E5E7EB", "#111827")).expect("edit the rule");
        let mut reopened = HeadlessProject::open(project.path()).expect("reopen");
        let dark = json!({"r": 17, "g": 24, "b": 39, "a": 255});
        let paints: Vec<_> = rows_of(&reopened).iter().map(paint).collect();
        assert_eq!(paints, [dark.clone(), json!({"r": 253, "g": 230, "b": 138, "a": 255}), dark]);
        reopened.save().expect("save unchanged");
        assert!(
            changeset(reopened.loaded_hashes(), reopened.root()).expect("changeset").is_empty(),
            "opening and saving changes neither file"
        );

        // Every row changes: so does the rule.
        let operations = serde_json::from_value::<Vec<_>>(Value::Array(
            rows_of(&reopened)
                .iter()
                .map(|row| json!({"op": "set_props", "id": row.id.to_string(), "fill": "#FFFFFF"}))
                .collect(),
        ))
        .expect("operations");
        let outcome = reopened.apply(None, "Whiten the rows", &operations, true).expect("apply");
        assert_eq!(outcome["applied"], true, "{outcome}");
        reopened.save().expect("save");
        let saved = std::fs::read_to_string(&source).expect("saved page");
        let rules = std::fs::read_to_string(&styles).expect("saved styles");
        assert!(rules.contains("background: #FFFFFF"), "{rules}");
        assert!(!saved.contains("background="), "{saved}");

        // A rule that does not parse is reported where it is.
        std::fs::write(&styles, ".member-row { gapp: 4; }\n").expect("break the rule");
        let findings = fanta_format::check_project(project.path()).expect("check");
        assert!(
            findings.iter().any(|finding| finding.code == "parse.fss"
                && finding.line == Some(1)
                && finding.file.as_deref().is_some_and(|file| file.ends_with("page.fss"))),
            "{findings:#?}"
        );
    }

    /// A screen an agent writes into a closed project: no ids, and positions
    /// and sizes it guessed. Opening lays it out as the canvas would, and moves
    /// nothing the app saved.
    #[test]
    fn layers_written_without_ids_are_laid_out_on_open() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples/design-system");
        let project = tempfile::tempdir().expect("project");
        for file in files_under(&sample) {
            let target = project
                .path()
                .join(file.strip_prefix(&sample).expect("inside the sample"));
            std::fs::create_dir_all(target.parent().expect("parent")).expect("folder");
            std::fs::copy(&file, &target).expect("copy");
        }
        let saved = HeadlessProject::open(project.path()).expect("open the sample");
        let saved_nodes: Vec<CanvasNode> = saved
            .doc()
            .scene
            .roots()
            .iter()
            .flat_map(|root| saved.doc().scene.descendants_of(*root))
            .filter_map(|id| saved.doc().scene.get(id).cloned())
            .collect();

        let source = project.path().join("pages/app/page.fnx");
        let text = std::fs::read_to_string(&source).expect("page source");
        let (before, after) = text
            .rsplit_once("    </Frame>")
            .expect("the page root closes");
        let screen = r##"      <Frame name="Agent screen" x={960} y={0} clip_size={[390, 844]} auto_layout={{"mode": "vertical", "child_layout": true, "padding": [96, 24, 24, 24], "spacing": 16, "primary_align": "start", "counter_align": "start", "primary_sizing": "fixed", "counter_sizing": "fixed"}}>
        <Instance component="Atoms/Badge" name="Badge" x={0} y={0} local_size={[300, 80]} />
        <Instance component="Variant=Primary, State=Default" name="Send" x={0} y={0} local_size={[10, 10]} layout_child={{"align_self": "stretch"}} />
        <Instance component="Organisms/LoginCard" name="Card" />
        <Instance component="Organisms/LoginCard" name="Narrow card" width={300} />
        <Text name="Note" content="A sentence that needs more than one line at this width" width={120} />
        <Text name="Aside" content="Short" height={40} />
      </Frame>
"##;
        std::fs::write(&source, format!("{before}{screen}    </Frame>{after}")).expect("write");

        let mut opened = HeadlessProject::open(project.path()).expect("open the edit");
        let scene = &opened.doc().scene;
        for node in &saved_nodes {
            let now = scene.get(node.id).expect("a saved layer stays");
            assert_eq!(now.transform, node.transform, "{} moved", node.name);
            assert_eq!(now.data, node.data, "{} changed", node.name);
        }
        let placed = |name: &str| {
            let node = scene
                .roots()
                .iter()
                .flat_map(|root| scene.descendants_of(*root))
                .filter_map(|id| scene.get(id))
                .find(|node| node.name == name && !saved_nodes.iter().any(|old| old.id == node.id))
                .expect("the new layer");
            let origin = node.transform.0.translation;
            (origin.x, origin.y, node.data.local_size().expect("a size"))
        };
        let (badge_x, badge_y, [badge_width, badge_height]) = placed("Badge");
        assert_eq!((badge_x, badge_y), (24.0, 96.0));
        assert!(
            badge_width < 100.0 && badge_height < 40.0,
            "a badge hugs its text: {badge_width} by {badge_height}"
        );
        let (send_x, send_y, [send_width, send_height]) = placed("Send");
        assert_eq!((send_x, send_y), (24.0, 96.0 + badge_height + 16.0));
        assert_eq!(send_width, 342.0, "stretched between the margins");
        assert!(send_height > 40.0, "the component keeps its own height");
        let card = opened
            .doc()
            .components
            .defs
            .values()
            .find(|def| def.name == "Organisms/LoginCard")
            .and_then(|def| scene.get(def.root)?.data.as_group())
            .and_then(|root| root.clip_size)
            .expect("the card's own size");
        assert_eq!(placed("Card").2, card, "no size means the component's");
        assert_eq!(
            placed("Narrow card").2,
            [300.0, card[1]],
            "one side given, the other from the component"
        );
        let (_, _, [note_width, note_height]) = placed("Note");
        assert_eq!(note_width, 120.0);
        assert!(note_height > 40.0, "its lines wrap: {note_height}");
        assert_eq!(placed("Aside").2[1], 40.0);

        opened.save().expect("save");
        let reopened = HeadlessProject::open(project.path()).expect("reopen");
        assert!(reopened.doc().pending_layout.is_empty());
        assert!(
            changeset(reopened.loaded_hashes(), reopened.root())
                .expect("changeset after reopen")
                .is_empty()
        );
    }

    #[test]
    fn inspect_lists_the_pages_their_frames_and_sources() {
        let fixture = write_project();
        let project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let summary = project.inspect().expect("inspect");
        let pages = summary["pages"].as_array().expect("pages");
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0]["name"], "Home");
        assert_eq!(pages[0]["id"], fixture.home.to_string());
        assert_eq!(pages[1]["name"], "About");
        assert_eq!(pages[0]["frames"][0]["id"], fixture.card.to_string());
        assert_eq!(pages[0]["frames"][0]["name"], "Card");
        assert_eq!(pages[0]["frame_count"], 1);
        assert!(
            pages[0]["source"]
                .as_str()
                .is_some_and(|source| source.starts_with("pages/") && source.ends_with("/page.fnx")),
            "{}",
            pages[0]["source"]
        );
        assert_eq!(summary["project_id"], project.doc().id.to_string());
        assert!(
            summary["rules"]
                .as_str()
                .is_some_and(|rules| rules.starts_with("# Project design specification")),
            "new projects are seeded with a fanta.md the review reads"
        );
        assert!(project.warnings().is_empty());
    }

    #[test]
    fn a_review_lands_on_each_page_saves_only_their_sources_and_reopens() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let results = project
            .add_comments(
                "AI Review",
                &[
                    finding(0, Some(fixture.card), "**Contrast**\n\nWhite on white."),
                    finding(1, None, "**Spacing**\n\nThe panel touches the edge."),
                    finding(7, None, "On a page that does not exist."),
                ],
            )
            .expect("add comments");
        assert!(results[0].is_ok() && results[1].is_ok());
        assert!(
            results[2]
                .as_ref()
                .is_err_and(|error| error.to_string().contains("out of range"))
        );
        assert!(
            project
                .journal()
                .iter()
                .all(|operation| matches!(operation, Operation::SetMeta { .. })),
            "a review only adds comments"
        );
        assert_eq!(project.journal().len(), 2, "one comment write per page");

        project.set_snapshots(false);
        project.save().expect("save");
        assert!(
            !project.root().join(".fanta").exists(),
            "a save with snapshots off must not create the snapshot store"
        );
        let changed = changeset(project.loaded_hashes(), project.root()).expect("changeset");
        // Every edit stamps `modified_at`, as in the editor, so the metadata
        // file changes too whenever the clock ticked over a second.
        let (metadata, sources): (Vec<_>, Vec<_>) = changed
            .iter()
            .partition(|file| file.path == "doc/metadata.json");
        assert!(
            metadata
                .iter()
                .all(|file| file.status == FileStatus::Modified)
        );
        assert_eq!(sources.len(), 2, "{changed:?}");
        assert!(
            sources.iter().all(|file| {
                file.status == FileStatus::Modified
                    && file.path.starts_with("pages/")
                    && file.path.ends_with("/page.fnx")
                    && file.sha256.as_ref().is_some_and(|hash| hash.len() == 64)
            }),
            "comments live in the page sources: {changed:?}"
        );

        let reopened = HeadlessProject::open(fixture.directory.path()).expect("reopen");
        let home = comments::read_comments(reopened.doc(), fixture.home);
        assert_eq!(home.len(), 1);
        assert_eq!(home[0].author, "Fanta Review");
        assert_eq!(home[0].anchor.map(|anchor| anchor.node), Some(fixture.card));
        assert_eq!(
            comments::read_comments(reopened.doc(), fixture.about).len(),
            1
        );
        assert!(
            changeset(reopened.loaded_hashes(), reopened.root())
                .expect("changeset after reopen")
                .is_empty(),
            "opening a saved project changes nothing"
        );
    }

    #[test]
    fn renders_show_the_page_or_one_node_within_the_size_cap() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let page = project
            .render(&RenderTarget {
                id: "home".into(),
                page: PageRef::Index { index: 0 },
                node: None,
                max_dimension: 300,
                motion_clip: None,
                playhead_ms: None,
            })
            .expect("render the page");
        assert_eq!(page.target_id, "home");
        assert!(page.png.starts_with(b"\x89PNG"));
        assert_eq!(
            page.width.max(page.height),
            240,
            "small pages upscale at most 2x"
        );
        assert_eq!(page.bounds, [40.0, 30.0, 120.0, 80.0]);

        let node = project
            .render(&RenderTarget {
                id: "card".into(),
                page: PageRef::Id {
                    id: fixture.home.to_string(),
                },
                node: Some(fixture.card.to_string()),
                max_dimension: 60,
                motion_clip: None,
                playhead_ms: None,
            })
            .expect("render one node");
        assert_eq!(node.width, 60);
        assert_eq!(node.height, 40);

        let wrong_page = project.render(&RenderTarget {
            id: "card".into(),
            page: PageRef::Index { index: 1 },
            node: Some(fixture.card.to_string()),
            max_dimension: 60,
            motion_clip: None,
            playhead_ms: None,
        });
        assert!(wrong_page.is_err());
    }

    /// Spec 0015 A1 (R1, R2, R4) in the engine: an image `page.fnx` links by
    /// its project path renders, takes the pixel size of its file, and keeps
    /// its path through a save, which copies nothing into `assets/`.
    #[test]
    fn an_image_linked_by_path_renders_at_its_file_size_and_keeps_its_path() {
        fn photo(project: &HeadlessProject) -> (NodeId, fanta_doc::BitmapNode) {
            let doc = project.doc();
            doc.scene
                .roots()
                .iter()
                .flat_map(|root| doc.scene.descendants_of(*root))
                .find_map(|id| match &doc.scene.get(id)?.data {
                    NodeData::Bitmap(bitmap) => Some((id, bitmap.clone())),
                    _ => None,
                })
                .expect("the linked image")
        }
        let fixture = write_project();
        let (doc, assets) =
            fanta_format::read_project_tree(fixture.directory.path()).expect("read the fixture");
        let directory = tempfile::tempdir().expect("project directory");
        let root = directory.path();
        fanta_format::write_project_tree(root, &doc, &assets).expect("write FNX source");
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 3, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode the photo");
        std::fs::create_dir_all(root.join("images")).expect("images folder");
        std::fs::write(root.join("images/photo.png"), &png).expect("write the photo");
        let page = root.join("pages/home/page.fnx");
        let source = std::fs::read_to_string(&page).expect("page source");
        let linked = source.replacen(
            "\n    </Frame>\n",
            "\n      <Image asset=\"images/photo.png\" x={0} y={0} width={64} height={48} />\n    </Frame>\n",
            1,
        );
        assert_ne!(linked, source);
        std::fs::write(&page, linked).expect("link the photo");

        let mut project = HeadlessProject::open(root).expect("open");
        assert!(project.warnings().is_empty(), "{:#?}", project.warnings());
        let (image, bitmap) = photo(&project);
        assert_eq!(
            bitmap.natural_size,
            [4, 3],
            "the file's size, not the node's"
        );
        let rendered = project
            .render(&RenderTarget {
                id: "photo".into(),
                page: PageRef::Id {
                    id: fixture.home.to_string(),
                },
                node: Some(image.to_string()),
                max_dimension: 64,
                motion_clip: None,
                playhead_ms: None,
            })
            .expect("render the photo");
        let pixels = image::load_from_memory(&rendered.png)
            .expect("decode the render")
            .to_rgba8();
        let center = pixels.get_pixel(pixels.width() / 2, pixels.height() / 2);
        assert!(
            center[0] > 200 && center[1] < 60 && center[2] < 60,
            "{center:?}"
        );

        project.save().expect("save");
        assert_eq!(
            std::fs::read(root.join("images/photo.png")).expect("photo"),
            png
        );
        let stored: Vec<_> = std::fs::read_dir(root.join("assets"))
            .expect("assets folder")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(
            stored,
            ["index.json"],
            "a linked file is never copied into assets/"
        );
        let reopened = HeadlessProject::open(root).expect("reopen");
        assert!(reopened.warnings().is_empty(), "{:#?}", reopened.warnings());
        let (_, again) = photo(&reopened);
        assert_eq!((again.asset, again.natural_size), (bitmap.asset, [4, 3]));
    }

    #[test]
    fn created_pages_resolve_by_creation_order_and_save_as_new_sources() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let review = project.create_page("Review").expect("create a page");
        assert_eq!(
            project
                .resolve_page(&PageRef::Created { created: 0 })
                .expect("the created page resolves"),
            review
        );
        assert!(
            project
                .resolve_page(&PageRef::Created { created: 1 })
                .is_err()
        );
        assert_eq!(project.doc().active_page(), Some(review));
        let results = project
            .add_comments("Notes", &[finding(2, None, "On the new page")])
            .expect("comment on the new page");
        assert!(results[0].is_ok());

        project.save().expect("save");
        let changed = changeset(project.loaded_hashes(), project.root()).expect("changeset");
        assert!(
            changed.iter().any(|file| file.status == FileStatus::Added
                && file.path.ends_with("pages/review/page.json")),
            "{changed:?}"
        );
        assert!(
            changed.iter().any(|file| file.status == FileStatus::Added
                && file.path.ends_with("pages/review/page.fnx")),
            "{changed:?}"
        );
        let reopened = HeadlessProject::open(fixture.directory.path()).expect("reopen");
        let summary = reopened.inspect().expect("inspect");
        assert_eq!(summary["pages"][2]["name"], "Review");
        assert_eq!(comments::read_comments(reopened.doc(), review).len(), 1);
    }

    fn design_ops(value: Value) -> Vec<DesignOp> {
        serde_json::from_value(value).expect("ops JSON matches the DesignOp schema")
    }

    fn created(result: &Value, index: usize) -> NodeId {
        result["created"][index]
            .as_str()
            .and_then(|id| id.parse().ok())
            .expect("a created id")
    }

    fn tiny_png_base64() -> String {
        use base64::Engine as _;
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode the fixture PNG");
        base64::engine::general_purpose::STANDARD.encode(png)
    }

    #[test]
    fn apply_places_parentless_ops_on_the_requested_page_and_saves_only_its_source() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let (target, target_index) = if project.doc().active_page() == Some(fixture.home) {
            (fixture.about, 1)
        } else {
            (fixture.home, 0)
        };
        let result = project
            .apply(
                Some(target),
                "Add a frame",
                &design_ops(json!([
                    {"op": "create_node", "node_type": "frame", "name": "Hero",
                     "x": 10, "y": 20, "width": 100, "height": 50},
                ])),
                true,
            )
            .expect("apply");
        assert_eq!(result["applied"], json!(true), "{result}");
        let frame = created(&result, 0);
        assert_eq!(
            project.doc().scene.get(frame).and_then(|node| node.parent),
            Some(target),
            "parentless ops land on the requested page, not the active one"
        );
        assert!(!project.journal().is_empty());

        project.save().expect("save");
        let changed = changeset(project.loaded_hashes(), project.root()).expect("changeset");
        let sources: Vec<_> = changed
            .iter()
            .filter(|file| file.path != "doc/metadata.json")
            .collect();
        let reopened = HeadlessProject::open(project.root()).expect("reopen");
        assert_eq!(
            reopened
                .doc()
                .scene
                .get(frame)
                .map(|node| node.name.as_str()),
            Some("Hero")
        );
        let target_source = reopened.inspect().expect("inspect")["pages"][target_index]["source"]
            .as_str()
            .expect("the page has a source")
            .to_owned();
        let target_directory = target_source
            .strip_suffix("page.fnx")
            .expect("a page source");
        let other_directory = if target_directory.contains("home") {
            "pages/about/"
        } else {
            "pages/home/"
        };
        // The write touches the edited page's files, never the untouched
        // page's directory.
        assert!(
            sources
                .iter()
                .any(|file| file.path == format!("{target_directory}page.fnx")
                    && file.status == FileStatus::Modified),
            "{changed:?}"
        );
        assert!(
            sources
                .iter()
                .all(|file| file.path.starts_with(target_directory)
                    || !file.path.starts_with("pages/")),
            "the untouched page keeps its bytes: {changed:?}"
        );
        assert!(
            sources
                .iter()
                .all(|file| !file.path.starts_with(other_directory)),
            "{changed:?}"
        );
    }

    #[test]
    fn apply_without_commit_checks_the_batch_and_changes_nothing() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let before = serde_json::to_value(project.doc().clone_for_persist()).expect("snapshot");
        let result = project
            .apply(
                None,
                "Check",
                &design_ops(json!([
                    {"op": "create_node", "node_type": "rectangle", "x": 0, "y": 0,
                     "width": 10, "height": 10},
                    {"op": "create_image", "source": tiny_png_base64(), "x": 0, "y": 0},
                    {"op": "select", "ids": [fixture.card.to_string()]},
                ])),
                false,
            )
            .expect("check");
        assert_eq!(result["applied"], json!(true), "{result}");
        assert!(project.doc().scene.get(created(&result, 0)).is_none());
        assert!(
            project.doc().selection.is_empty(),
            "the selection is restored"
        );
        assert!(project.journal().is_empty());
        let after = serde_json::to_value(project.doc().clone_for_persist()).expect("snapshot");
        assert_eq!(after, before);
        project.save().expect("save");
        let changed = changeset(project.loaded_hashes(), project.root()).expect("changeset");
        assert!(
            changed.iter().all(|file| file.path == "doc/metadata.json"),
            "a checked batch writes nothing: {changed:?}"
        );
    }

    #[test]
    fn a_failed_apply_reports_the_failing_op_and_leaves_the_document_unchanged() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let before = serde_json::to_value(project.doc().clone_for_persist()).expect("snapshot");
        let result = project
            .apply(
                None,
                "Broken",
                &design_ops(json!([
                    {"op": "create_node", "node_type": "rectangle", "x": 0, "y": 0,
                     "width": 10, "height": 10},
                    {"op": "delete", "id": "n_not_a_node"},
                    {"op": "rotate", "id": fixture.card.to_string(), "degrees": 45},
                ])),
                true,
            )
            .expect("a failed batch is still a result");
        assert_eq!(result["applied"], json!(false));
        assert_eq!(result["ops"][0]["status"], json!("ok"));
        assert_eq!(result["ops"][1]["status"], json!("failed"));
        assert_eq!(result["ops"][2]["status"], json!("skipped"));
        assert!(project.journal().is_empty());
        let after = serde_json::to_value(project.doc().clone_for_persist()).expect("snapshot");
        assert_eq!(after, before);
        assert!(
            project
                .apply(
                    Some(fixture.card),
                    "Not a page",
                    &design_ops(json!([])),
                    true
                )
                .is_err(),
            "an empty batch is refused"
        );
        assert!(
            project
                .apply(
                    Some(fixture.card),
                    "Not a page",
                    &design_ops(json!([{"op": "select", "ids": []}])),
                    true
                )
                .is_err(),
            "a layer is not a page"
        );
    }

    #[test]
    fn applied_images_are_saved_as_project_assets() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let result = project
            .apply(
                None,
                "Place image",
                &design_ops(json!([
                    {"op": "create_image", "source": tiny_png_base64(), "name": "Pixel",
                     "x": 0, "y": 0, "width": 20},
                ])),
                true,
            )
            .expect("apply");
        assert_eq!(result["applied"], json!(true), "{result}");
        let image = created(&result, 0);
        let NodeData::Bitmap(bitmap) = &project.doc().scene.get(image).expect("image").data else {
            panic!("create_image places a bitmap");
        };
        assert_eq!(bitmap.natural_size, [2, 1]);
        let rendered = project
            .render(&RenderTarget {
                id: "image".into(),
                page: PageRef::Id {
                    id: project
                        .doc()
                        .active_page()
                        .expect("active page")
                        .to_string(),
                },
                node: Some(image.to_string()),
                max_dimension: 64,
                motion_clip: None,
                playhead_ms: None,
            })
            .expect("render the placed image");
        assert!(rendered.width > 0);

        project.save().expect("save");
        let changed = changeset(project.loaded_hashes(), project.root()).expect("changeset");
        assert!(
            changed.iter().any(|file| {
                file.status == FileStatus::Added
                    && file.path.starts_with("assets/")
                    && file.path.ends_with(".png")
            }),
            "{changed:?}"
        );
        let mut reopened = HeadlessProject::open(project.root()).expect("reopen");
        assert!(reopened.doc().scene.get(image).is_some());

        // A later edit that adds no image still saves a project that already
        // holds one.
        let result = reopened
            .apply(
                None,
                "Rotate",
                &design_ops(json!([
                    {"op": "rotate", "id": fixture.card.to_string(), "degrees": 45},
                ])),
                true,
            )
            .expect("apply");
        assert_eq!(result["applied"], json!(true), "{result}");
        reopened
            .save()
            .expect("a project with an image saves a later edit");
        let reopened = HeadlessProject::open(project.root()).expect("reopen again");
        assert!(reopened.doc().scene.get(image).is_some());
    }

    #[test]
    fn apply_settles_auto_layout_into_the_same_journal_entry() {
        let fixture = write_project();
        let mut project = HeadlessProject::open(fixture.directory.path()).expect("open");
        let result = project
            .apply(
                None,
                "Add a row",
                &design_ops(json!([
                    {"op": "create_node", "node_type": "frame", "x": 0, "y": 200,
                     "width": 10, "height": 10},
                ])),
                true,
            )
            .expect("create the row");
        let row = created(&result, 0);
        let result = project
            .apply(
                None,
                "Fill the row",
                &design_ops(json!([
                    {"op": "set_auto_layout", "id": row.to_string(), "direction": "horizontal",
                     "gap": 8, "padding": [4], "primary_sizing": "hug", "counter_sizing": "hug"},
                    {"op": "create_node", "node_type": "rectangle", "parent": row.to_string(),
                     "x": 0, "y": 0, "width": 30, "height": 20},
                    {"op": "create_node", "node_type": "rectangle", "parent": row.to_string(),
                     "x": 0, "y": 0, "width": 30, "height": 20},
                ])),
                true,
            )
            .expect("fill the row");
        assert_eq!(result["applied"], json!(true), "{result}");
        let bounds = project.doc().scene.world_bounds(row).expect("row bounds");
        assert_eq!((bounds.width(), bounds.height()), (76.0, 28.0));

        // Replaying the journal onto the project as it was opened reproduces
        // the solved layout, so the derived geometry is part of the record.
        let opened = HeadlessProject::open(fixture.directory.path()).expect("reopen");
        let mut replayed = opened.doc().clone();
        for operation in project.journal() {
            replayed.apply(operation.clone()).expect("replay");
        }
        for id in std::iter::once(row).chain([created(&result, 0), created(&result, 1)]) {
            assert_eq!(
                replayed.scene.world_bounds(id),
                project.doc().scene.world_bounds(id),
                "{id}"
            );
        }
    }

    #[test]
    fn changesets_report_added_modified_and_deleted_files_and_skip_hidden_ones() {
        let directory = tempfile::tempdir().expect("directory");
        let root = directory.path();
        std::fs::create_dir_all(root.join("pages").join("home")).expect("pages");
        std::fs::write(root.join("fanta.json"), "{}").expect("manifest");
        std::fs::write(root.join("pages").join("home").join("page.fnx"), "<Page/>").expect("page");
        std::fs::write(root.join("old.txt"), "gone soon").expect("old");
        let loaded = hash_project_files(root).expect("hash");
        assert_eq!(loaded.len(), 3);

        std::fs::write(root.join("pages").join("home").join("page.fnx"), "<Page />").expect("edit");
        std::fs::remove_file(root.join("old.txt")).expect("delete");
        std::fs::write(root.join("new.txt"), "fresh").expect("add");
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::write(root.join(".git").join("HEAD"), "ref").expect("hidden");
        // Spec 0009 R6: the snapshot store is not project content.
        std::fs::create_dir_all(root.join(".fanta/history.git")).expect("history");
        std::fs::write(root.join(".fanta/history.git/HEAD"), "ref").expect("history");

        let changed = changeset(&loaded, root).expect("changeset");
        assert_eq!(
            changed
                .iter()
                .map(|file| (file.path.as_str(), file.status))
                .collect::<Vec<_>>(),
            [
                ("new.txt", FileStatus::Added),
                ("old.txt", FileStatus::Deleted),
                ("pages/home/page.fnx", FileStatus::Modified),
            ]
        );
        assert_eq!(changed[1].sha256, None);
        assert_eq!(
            changed[0].sha256.as_deref(),
            Some(hex_digest(&Sha256::digest(b"fresh").into()).as_str())
        );
    }

    #[test]
    fn page_refs_parse_from_each_contract_form() {
        let parse = |value| serde_json::from_value::<PageRef>(value);
        assert_eq!(
            parse(serde_json::json!({"index": 2})).expect("index form"),
            PageRef::Index { index: 2 }
        );
        assert_eq!(
            parse(serde_json::json!({"id": "n_01J0000000000000000000000A"})).expect("id form"),
            PageRef::Id {
                id: "n_01J0000000000000000000000A".into()
            }
        );
        assert_eq!(
            parse(serde_json::json!({"created": 0})).expect("created form"),
            PageRef::Created { created: 0 }
        );
        assert!(parse(serde_json::json!({"index": 1, "id": "n_x"})).is_err());
        assert!(parse(serde_json::json!({"name": "Home"})).is_err());
    }

    #[test]
    fn render_targets_default_to_the_largest_useful_image() {
        let target: RenderTarget = serde_json::from_value(serde_json::json!({
            "id": "home",
            "page": {"index": 0},
        }))
        .expect("a minimal render target parses");
        assert_eq!(target.max_dimension, MAX_RENDER_DIMENSION);
        assert_eq!(target.node, None);
    }

    /// A page holding one text layer set in `family`, written as a project.
    fn text_project(family: &str) -> tempfile::TempDir {
        let mut doc = Doc::new();
        let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page.name = "Home".into();
        let page_id = page.id;
        doc.apply(Operation::create_node(page)).expect("page");
        doc.add_page(page_id);
        let mut text = fanta_doc::TextNode::new("Hello", 120.0, 24.0);
        text.style.font_family = family.into();
        let mut label = CanvasNode::new(NodeData::Text(text));
        label.parent = Some(page_id);
        doc.apply(Operation::create_node(label)).expect("text");
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &BTreeMap::new())
            .expect("write the project");
        directory
    }

    /// Spec 0015 A4, resolution half: a family that only the project's
    /// `fonts/` folder provides resolves to that folder's file, and a file
    /// there that is not a font is a finding instead of a failed open.
    #[test]
    fn a_family_from_the_project_fonts_folder_resolves_to_its_file() {
        const FAMILY: &str = "Fanta Project Fixture";
        let project = text_project(FAMILY);
        assert_eq!(
            fanta_render::missing_font_families([FAMILY]).len(),
            1,
            "the machine has no {FAMILY}"
        );
        let fonts = project.path().join("fonts");
        std::fs::create_dir(&fonts).expect("fonts folder");
        std::fs::write(
            fonts.join("Fixture.ttf"),
            include_bytes!("../../fanta-text/tests/fixtures/FantaProjectFixture.ttf"),
        )
        .expect("the font file");
        std::fs::write(fonts.join("Broken.ttf"), b"not a font").expect("a broken file");

        let opened = HeadlessProject::open(project.path()).expect("open");
        assert!(
            opened.missing_fonts().is_empty(),
            "{:?}",
            opened.missing_fonts()
        );
        assert_eq!(
            fanta_render::register_project_fonts(opened.root())
                .report
                .families
                .get(FAMILY)
                .map(String::as_str),
            Some("fonts/Fixture.ttf")
        );
        let [finding] = opened.warnings() else {
            panic!("one finding: {:?}", opened.warnings());
        };
        assert_eq!(finding.code, fanta_format::FONT_SUBSTITUTED);
        assert_eq!(finding.file.as_deref(), Some("fonts/Broken.ttf"));
        assert_eq!(
            finding.message,
            "fonts/Broken.ttf is not used: it is not a font file Fanta can read."
        );

        drop(opened);
        assert_eq!(
            fanta_render::missing_font_families([FAMILY]).len(),
            1,
            "closing the project unregisters its fonts"
        );
    }

    /// Spec 0015 A5: a family nothing provides is a warning that names it and
    /// the font renders use, and the save writes it into no file.
    #[test]
    fn a_family_nothing_provides_is_a_warning_naming_its_substitute() {
        const FAMILY: &str = "Fanta Missing Family";
        let project = text_project(FAMILY);
        let mut opened = HeadlessProject::open(project.path()).expect("open");
        let [finding] = opened.warnings() else {
            panic!("one finding: {:?}", opened.warnings());
        };
        assert_eq!(finding.code, fanta_format::FONT_SUBSTITUTED);
        assert_eq!(
            finding.message,
            format!(
                "No project, bundled or installed font provides {FAMILY}; text in it renders in Inter."
            )
        );
        let message = finding.message.clone();
        opened.set_snapshots(false);
        opened.save().expect("save");
        for file in files_under(project.path()) {
            let text = String::from_utf8_lossy(&std::fs::read(&file).expect("saved file"))
                .into_owned();
            assert!(!text.contains(&message), "{} holds the finding", file.display());
        }
    }
}
