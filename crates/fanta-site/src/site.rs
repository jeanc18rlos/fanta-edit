//! Static website export of a Fanta document. Every design page gets its own
//! read-only URL and `play/` plays the prototype, rendered in the browser by
//! the `fanta-runtime` WASM engine from one deterministic runtime bundle, so
//! any static host can serve it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fanta_doc::{AnimationClipId, AssetId, Doc, Flow, NodeId};
use fanta_format::SourceDiagnostic;
use fanta_format::runtime::{RuntimeFont, RuntimeProgram};
use fanta_headless::HeadlessProject;
use fanta_runtime::Runtime;
use fanta_text::{FontRegistration, FontResolver, GenericFamily};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

pub mod code;
pub mod hosting;
pub mod web;

pub const SITE_FORMAT: &str = "fanta-site";
pub const SITE_VERSION: u32 = 1;

const ASSET_DIRECTORY: &str = "fanta";
const PLAY_DIRECTORY: &str = "play";
const VIEWER_SCRIPT: &str = include_str!("../assets/site/viewer.js");
const VIEWER_STYLE: &str = include_str!("../assets/site/viewer.css");
const RUNTIME_MODULE: &str = "fanta-runtime.mjs";
const RUNTIME_WASM: &str = "fanta_runtime_wasm.wasm";
const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
/// Creating a player validates a page's fonts and resources; layout does not
/// depend on the surface size, so any positive size proves the page renders.
const VALIDATION_SIZE: f64 = 1024.0;

#[derive(Debug, thiserror::Error)]
pub enum SiteError {
    #[error("{0:#}")]
    Open(anyhow::Error),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not build the runtime bundle: {0}")]
    Bundle(#[from] fanta_format::runtime::RuntimeError),
    #[error("the runtime rejected the bundle: {0}")]
    Runtime(#[from] fanta_runtime::RuntimeError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("the document has no pages to export")]
    NoPages,
    #[error("page {page:?} cannot be displayed: {message}")]
    Page { page: String, message: String },
    #[error("flow {flow:?} cannot be played: {message}")]
    Flow { flow: String, message: String },
    #[error(
        "no embeddable face renders {family:?} at weight {weight} (italic: {italic}); add a font directory that contains it"
    )]
    MissingFace {
        family: String,
        weight: u16,
        italic: bool,
    },
    #[error(
        "{} is not empty and is not a previous Fanta site export",
        .0.display()
    )]
    OccupiedOutput(PathBuf),
    #[error(
        "{} is not empty and is not a previous password-protected Fanta site export, which holds public/ beside site-auth.mjs",
        .0.display()
    )]
    OccupiedProtectedOutput(PathBuf),
    #[error(
        "{} is a symbolic link or a special file; refusing to write or remove files through it",
        .0.display()
    )]
    Link(PathBuf),
    /// The export of a project that opened failed. `warnings` are the open's
    /// findings, which often name the file behind the failure: a design that
    /// does not parse is left out, and the export then fails on what it held.
    #[error("{error}")]
    AfterOpen {
        error: Box<SiteError>,
        warnings: Vec<SourceDiagnostic>,
    },
}

/// How fonts are chosen for an export and what the site is called.
#[derive(Debug, Clone, Default)]
pub struct SiteOptions {
    /// Site title; the document title when absent.
    pub title: Option<String>,
    /// Directories of font files whose licenses allow publishing them,
    /// searched after the project's own `fonts/` folder.
    pub font_directories: Vec<PathBuf>,
    /// Families rendered with another family's faces, keyed by requested name.
    pub substitutions: BTreeMap<String, String>,
    /// Whether open-licensed families may be downloaded when no local file
    /// has them.
    pub download_fonts: bool,
}

/// The compiled `fanta-runtime` module, its WebAssembly binary and the API
/// the site's viewer imports.
pub struct RuntimeAssets {
    pub module: Vec<u8>,
    pub wasm: Vec<u8>,
    pub api: Vec<u8>,
}

impl RuntimeAssets {
    /// Read a built `fanta-runtime` package from Fanta-JS.
    pub fn read(directory: &Path) -> Result<Self, SiteError> {
        Ok(Self {
            module: read(&directory.join("dist").join(RUNTIME_MODULE))?,
            wasm: read(&directory.join("dist").join(RUNTIME_WASM))?,
            api: read(&directory.join("src/index.js"))?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FontSource {
    File {
        path: PathBuf,
    },
    Bundled,
    Downloaded,
    /// Another family's face, registered under the requested name: chosen
    /// explicitly, or because no publishable face of the family exists.
    Substituted {
        family: String,
    },
}

impl std::fmt::Display for FontSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File { path } => write!(formatter, "file {}", path.display()),
            Self::Bundled => formatter.write_str("bundled"),
            Self::Downloaded => formatter.write_str("downloaded"),
            Self::Substituted { family } => write!(formatter, "substituted with {family}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbeddedFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub source: FontSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SitePage {
    pub id: NodeId,
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteReport {
    pub title: String,
    pub pages: Vec<SitePage>,
    pub fonts: Vec<EmbeddedFace>,
    pub bundle_bytes: usize,
    /// Problems that did not stop the project from opening, such as a linked
    /// image or a font file the loader refused.
    pub warnings: Vec<SourceDiagnostic>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: &'static str,
    version: u32,
    title: String,
    pages: Vec<SitePage>,
    flows: Vec<ManifestFlow>,
    clips: Vec<ManifestClip>,
    fonts: Vec<EmbeddedFace>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFlow {
    name: String,
    start: NodeId,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestClip {
    id: AnimationClipId,
    name: String,
    duration_ms: u32,
}

#[derive(Debug, Deserialize)]
struct PreviousManifest {
    format: String,
    #[serde(default)]
    pages: Vec<PreviousPage>,
}

#[derive(Debug, Deserialize)]
struct PreviousPage {
    slug: String,
}

/// Open the project directory at `project` as the editor does, so the
/// loader's rules decide which linked media and project fonts it reads, and
/// export it into `output`. Findings of the open are the report's warnings,
/// or travel with the error in [`SiteError::AfterOpen`].
pub fn export_project(
    project: &Path,
    output: &Path,
    assets: &RuntimeAssets,
    options: &SiteOptions,
) -> Result<SiteReport, SiteError> {
    let opened = open_project(project)?;
    with_open_warnings(
        &opened,
        export_document(
            opened.doc().clone_for_persist(),
            opened.document().raw_assets().clone(),
            opened.root(),
            output,
            assets,
            options,
        ),
    )
}

fn open_project(project: &Path) -> Result<HeadlessProject, SiteError> {
    HeadlessProject::open(project).map_err(|error| {
        SiteError::Open(error.context(format!("opening Fanta project at {}", project.display())))
    })
}

fn with_open_warnings(
    opened: &HeadlessProject,
    exported: Result<SiteReport, SiteError>,
) -> Result<SiteReport, SiteError> {
    let warnings = opened.warnings().to_vec();
    match exported {
        Ok(report) => Ok(SiteReport { warnings, ..report }),
        Err(error) => Err(SiteError::AfterOpen {
            error: Box::new(error),
            warnings,
        }),
    }
}

/// Export an already loaded document of the project at `project`, such as
/// the one open in the editor. The project's `fonts/` folder provides faces.
pub fn export_document(
    document: Doc,
    resources: BTreeMap<AssetId, Vec<u8>>,
    project: &Path,
    output: &Path,
    assets: &RuntimeAssets,
    options: &SiteOptions,
) -> Result<SiteReport, SiteError> {
    let compiled = compile_site(document, resources, project, options)?;
    let document = compiled.program.document();
    let manifest = Manifest {
        format: SITE_FORMAT,
        version: SITE_VERSION,
        title: compiled.title.clone(),
        pages: compiled.pages.clone(),
        flows: document
            .flows
            .iter()
            .map(|flow| ManifestFlow {
                name: flow.name.clone(),
                start: flow.start,
            })
            .collect(),
        clips: document
            .motion
            .clips
            .values()
            .map(|clip| ManifestClip {
                id: clip.id,
                name: clip.name.clone(),
                duration_ms: clip.duration_ms,
            })
            .collect(),
        fonts: compiled.fonts.clone(),
    };
    write_site(output, assets, &compiled.bundle, &manifest)?;
    Ok(compiled.report())
}

/// Compile the project directory at `project`, opened as for
/// [`export_project`], into one runtime bundle written to `output`. Fonts are
/// embedded exactly as for a website, so the file is self-contained:
/// `fanta-runtime` loads it with `loadBundle` and has no compiler of its own.
pub fn export_bundle(
    project: &Path,
    output: &Path,
    options: &SiteOptions,
) -> Result<SiteReport, SiteError> {
    let opened = open_project(project)?;
    let exported = compile_site(
        opened.doc().clone_for_persist(),
        opened.document().raw_assets().clone(),
        opened.root(),
        options,
    )
    .and_then(|compiled| {
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            create_directory(parent)?;
        }
        write(output, &compiled.bundle)?;
        Ok(compiled.report())
    });
    with_open_warnings(&opened, exported)
}

/// Split a `--substitute FAMILY=REPLACEMENT` argument into its trimmed parts.
pub fn parse_substitution(argument: &str) -> Option<(String, String)> {
    let (family, replacement) = argument.split_once('=')?;
    Some((family.trim().to_owned(), replacement.trim().to_owned()))
}

struct CompiledSite {
    title: String,
    pages: Vec<SitePage>,
    fonts: Vec<EmbeddedFace>,
    program: RuntimeProgram,
    bundle: Vec<u8>,
}

impl CompiledSite {
    fn report(&self) -> SiteReport {
        SiteReport {
            title: self.title.clone(),
            pages: self.pages.clone(),
            fonts: self.fonts.clone(),
            bundle_bytes: self.bundle.len(),
            warnings: Vec::new(),
        }
    }
}

/// Embed the fonts, build the deterministic bundle and prove every page loads
/// in the native runtime before anything is written.
fn compile_site(
    document: Doc,
    resources: BTreeMap<AssetId, Vec<u8>>,
    project: &Path,
    options: &SiteOptions,
) -> Result<CompiledSite, SiteError> {
    let title = [
        options.title.as_deref(),
        Some(document.metadata.title.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|title| !title.is_empty())
    .unwrap_or("Untitled")
    .to_owned();
    let pages = site_pages(&document)?;
    let (registrations, fonts) =
        FontLibrary::new(options, project)?.embed(&requested_faces(&document)?)?;
    let program =
        RuntimeProgram::from_document(document, resources, registrations, BTreeMap::new())?;
    let bundle = program.to_bundle()?;
    validate_pages(&bundle, &pages, &program.document().flows)?;
    Ok(CompiledSite {
        title,
        pages,
        fonts,
        program,
        bundle,
    })
}

fn site_pages(document: &Doc) -> Result<Vec<SitePage>, SiteError> {
    let mut taken = BTreeSet::from([ASSET_DIRECTORY.to_owned(), PLAY_DIRECTORY.to_owned()]);
    let mut pages = Vec::new();
    for (index, id) in document.pages().iter().enumerate() {
        let name = document
            .scene
            .get(*id)
            .map(|node| node.name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("Page {}", index + 1));
        let mut base = slug(&name);
        if base.is_empty() {
            base = format!("page-{}", index + 1);
        }
        let mut candidate = base.clone();
        let mut suffix = 2;
        while !taken.insert(candidate.clone()) {
            candidate = format!("{base}-{suffix}");
            suffix += 1;
        }
        pages.push(SitePage {
            id: *id,
            name,
            slug: candidate,
        });
    }
    if pages.is_empty() {
        return Err(SiteError::NoPages);
    }
    Ok(pages)
}

/// A lowercase ASCII URL segment: accents fold to their base letters and any
/// other run of characters becomes one hyphen.
pub(crate) fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.nfkd() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if unicode_normalization::char::is_combining_mark(character) {
            continue;
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_owned()
}

fn is_slug(candidate: &str) -> bool {
    !candidate.is_empty()
        && candidate != ASSET_DIRECTORY
        && candidate != PLAY_DIRECTORY
        && candidate.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
}

#[derive(Debug, Clone)]
struct Face {
    family: String,
    weight: u16,
    italic: bool,
}

/// Every distinct text face the document can render. Node styles and runs,
/// variable values, instance overrides and motion keyframes all serialize
/// text styles with a `font_family`, so one walk finds them all.
fn requested_faces(document: &Doc) -> Result<Vec<Face>, SiteError> {
    fn collect(value: &Value, faces: &mut BTreeMap<(String, u16, bool), Face>) {
        match value {
            Value::Object(object) => {
                if let Some(family) = object
                    .get("font_family")
                    .and_then(Value::as_str)
                    .filter(|family| !family.trim().is_empty())
                {
                    let weight = object
                        .get("weight")
                        .and_then(Value::as_u64)
                        .and_then(|weight| u16::try_from(weight).ok())
                        .unwrap_or(400);
                    let italic = object
                        .get("italic")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    // The runtime matches families ignoring ASCII case and
                    // rejects two registrations of one face.
                    faces
                        .entry((family.to_ascii_lowercase(), weight, italic))
                        .or_insert_with(|| Face {
                            family: family.to_owned(),
                            weight,
                            italic,
                        });
                }
                for child in object.values() {
                    collect(child, faces);
                }
            }
            Value::Array(values) => {
                for child in values {
                    collect(child, faces);
                }
            }
            _ => {}
        }
    }
    let mut faces = BTreeMap::new();
    collect(&serde_json::to_value(document)?, &mut faces);
    Ok(faces.into_values().collect())
}

struct FontFile {
    path: PathBuf,
    bytes: Rc<Vec<u8>>,
    face_index: u32,
}

struct FontLibrary<'a> {
    options: &'a SiteOptions,
    files: BTreeMap<String, Vec<FontFile>>,
    downloads: BTreeMap<String, Option<Vec<u8>>>,
}

impl<'a> FontLibrary<'a> {
    /// The fonts of the project at `project` first, read by the rules its
    /// open follows (spec 0015 R7, R9), then the font directories.
    fn new(options: &'a SiteOptions, project: &Path) -> Result<Self, SiteError> {
        let mut files = BTreeMap::new();
        // Files it leaves out are findings of the project's open already.
        let (project_fonts, _) = fanta_text::read_project_fonts(project);
        for (path, bytes) in project_fonts {
            // Project-relative, so an export does not depend on where the
            // project lives.
            add_font(PathBuf::from(path), bytes, &mut files);
        }
        for directory in &options.font_directories {
            scan_fonts(directory, &mut files)?;
        }
        Ok(Self {
            options,
            files,
            downloads: BTreeMap::new(),
        })
    }

    fn embed(mut self, faces: &[Face]) -> Result<(Vec<RuntimeFont>, Vec<EmbeddedFace>), SiteError> {
        let mut registrations = Vec::new();
        let mut embedded = Vec::new();
        for face in faces {
            let (bytes, face_index, source) = self.resolve(face)?;
            registrations.push(RuntimeFont {
                family: face.family.clone(),
                weight: face.weight,
                italic: face.italic,
                face_index,
                bytes,
            });
            embedded.push(EmbeddedFace {
                family: face.family.clone(),
                weight: face.weight,
                italic: face.italic,
                source,
            });
        }
        Ok((registrations, embedded))
    }

    fn resolve(&mut self, face: &Face) -> Result<(Vec<u8>, u32, FontSource), SiteError> {
        let explicit = self
            .options
            .substitutions
            .iter()
            .find(|(requested, _)| requested.eq_ignore_ascii_case(&face.family))
            .map(|(_, replacement)| replacement.clone());
        if let Some(replacement) = explicit {
            return self
                .find(&replacement, face)
                .map(|(bytes, face_index, _)| {
                    (
                        bytes,
                        face_index,
                        FontSource::Substituted {
                            family: replacement.clone(),
                        },
                    )
                })
                .ok_or_else(|| missing(face));
        }
        if let Some(found) = self.find(&face.family, face) {
            return Ok(found);
        }
        // Mirrors the editor's class substitute for unavailable families; system
        // fonts usually cannot be published, so they land here too.
        let fallback = GenericFamily::classify(&face.family).source_substitute();
        bundled_face(fallback, face)
            .map(|(bytes, face_index, _)| {
                (
                    bytes,
                    face_index,
                    FontSource::Substituted {
                        family: fallback.to_owned(),
                    },
                )
            })
            .ok_or_else(|| missing(face))
    }

    fn find(&mut self, family: &str, face: &Face) -> Option<(Vec<u8>, u32, FontSource)> {
        let key = family.to_ascii_lowercase();
        if let Some(file) = self.files.get(&key).and_then(|files| {
            files
                .iter()
                .find(|file| registers(face, &file.bytes, file.face_index))
        }) {
            return Some((
                file.bytes.as_ref().clone(),
                file.face_index,
                FontSource::File {
                    path: file.path.clone(),
                },
            ));
        }
        if let Some(found) = bundled_face(family, face) {
            return Some(found);
        }
        if !self.options.download_fonts {
            return None;
        }
        let downloaded = self
            .downloads
            .entry(key)
            .or_insert_with(|| fanta_text::fetch_downloadable_font(family));
        downloaded
            .as_ref()
            .filter(|bytes| registers(face, bytes, 0))
            .map(|bytes| (bytes.clone(), 0, FontSource::Downloaded))
    }
}

fn bundled_face(family: &str, face: &Face) -> Option<(Vec<u8>, u32, FontSource)> {
    fanta_text::bundled_font_files(family, face.italic)
        .iter()
        .find(|bytes| registers(face, bytes, 0))
        .map(|bytes| (bytes.to_vec(), 0, FontSource::Bundled))
}

/// Whether the runtime would accept `bytes` as this face: its registration
/// checks the slant and instances variable fonts at the requested weight.
fn registers(face: &Face, bytes: &[u8], face_index: u32) -> bool {
    FontResolver::from_fonts(
        [FontRegistration {
            family: &face.family,
            weight: face.weight,
            italic: face.italic,
            face_index,
            bytes,
        }],
        &BTreeMap::new(),
    )
    .is_ok()
}

fn missing(face: &Face) -> SiteError {
    SiteError::MissingFace {
        family: face.family.clone(),
        weight: face.weight,
        italic: face.italic,
    }
}

fn scan_fonts(
    directory: &Path,
    files: &mut BTreeMap<String, Vec<FontFile>>,
) -> Result<(), SiteError> {
    let entries = std::fs::read_dir(directory).map_err(|source| SiteError::Io {
        path: directory.to_owned(),
        source,
    })?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| SiteError::Io {
            path: directory.to_owned(),
            source,
        })?;
        // The entry's own type: a symlinked directory is not followed, so a
        // link cycle cannot recurse forever.
        let file_type = entry.file_type().map_err(|source| SiteError::Io {
            path: entry.path(),
            source,
        })?;
        paths.push((entry.path(), file_type.is_dir()));
    }
    // Directory order is filesystem-dependent; sorting keeps exports deterministic.
    paths.sort();
    for (path, is_directory) in paths {
        if is_directory {
            scan_fonts(&path, files)?;
            continue;
        }
        let is_font = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                FONT_EXTENSIONS
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            });
        if !is_font {
            continue;
        }
        let bytes = read(&path)?;
        add_font(path, bytes, files);
    }
    Ok(())
}

/// Index the font file at `path` under each family it holds.
fn add_font(path: PathBuf, bytes: Vec<u8>, files: &mut BTreeMap<String, Vec<FontFile>>) {
    let bytes = Rc::new(bytes);
    for (face_index, family) in fanta_text::font_family_names(&bytes) {
        files
            .entry(family.to_ascii_lowercase())
            .or_default()
            .push(FontFile {
                path: path.clone(),
                bytes: bytes.clone(),
                face_index,
            });
    }
}

fn validate_pages(bundle: &[u8], pages: &[SitePage], flows: &[Flow]) -> Result<(), SiteError> {
    let mut runtime = Runtime::default();
    let program = runtime.load_bundle(bundle)?;
    for page in pages {
        let player = runtime
            .create_player(program, VALIDATION_SIZE, VALIDATION_SIZE, Some(page.id))
            .map_err(|error| SiteError::Page {
                page: page.name.clone(),
                message: error.0,
            })?;
        runtime.dispose_player(player);
    }
    for flow in flows {
        let player = runtime
            .create_player(program, VALIDATION_SIZE, VALIDATION_SIZE, Some(flow.start))
            .map_err(|error| SiteError::Flow {
                flow: flow.name.clone(),
                message: error.0,
            })?;
        runtime.dispose_player(player);
    }
    Ok(())
}

fn write_site(
    output: &Path,
    assets: &RuntimeAssets,
    bundle: &[u8],
    manifest: &Manifest,
) -> Result<(), SiteError> {
    let runtime = Path::new(ASSET_DIRECTORY);
    let mut files: Vec<(PathBuf, Cow<'_, [u8]>)> = vec![
        (runtime.join("index.js"), Cow::Borrowed(&assets.api)),
        (
            runtime.join("viewer.js"),
            Cow::Borrowed(VIEWER_SCRIPT.as_bytes()),
        ),
        (
            runtime.join("viewer.css"),
            Cow::Borrowed(VIEWER_STYLE.as_bytes()),
        ),
        (runtime.join(RUNTIME_MODULE), Cow::Borrowed(&assets.module)),
        (runtime.join(RUNTIME_WASM), Cow::Borrowed(&assets.wasm)),
        (runtime.join("program.fanta"), Cow::Borrowed(bundle)),
        (
            runtime.join("manifest.json"),
            Cow::Owned(serde_json::to_vec_pretty(manifest)?),
        ),
        (
            PathBuf::from("index.html"),
            Cow::Owned(index_html(manifest).into_bytes()),
        ),
        (
            Path::new(PLAY_DIRECTORY).join("index.html"),
            Cow::Owned(play_html(manifest).into_bytes()),
        ),
    ];
    for page in &manifest.pages {
        files.push((
            Path::new(&page.slug).join("index.html"),
            Cow::Owned(page_html(manifest, page)?.into_bytes()),
        ));
    }
    // Every path is checked before the earlier manifest is read or anything
    // changes, so a link planted in the output is refused with nothing written.
    for (path, _) in &files {
        refuse_links(output, path)?;
    }
    let stale: Vec<String> = previous_export(output)?
        .into_iter()
        .filter(|slug| !manifest.pages.iter().any(|page| page.slug == *slug))
        .collect();
    for slug in &stale {
        refuse_links(output, &Path::new(slug).join("index.html"))?;
    }
    for (path, bytes) in &files {
        let path = output.join(path);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        write(&path, bytes)?;
    }
    for slug in stale {
        let page_directory = output.join(&slug);
        let page_file = page_directory.join("index.html");
        removed(std::fs::remove_file(&page_file), &page_file)?;
        // Hosting files a person added beside the page keep its directory.
        removed(std::fs::remove_dir(&page_directory), &page_directory)?;
    }
    Ok(())
}

/// Page slugs of an earlier export in `output`, so a re-export can remove
/// pages that no longer exist. Any other non-empty directory is refused rather
/// than mixed with site files.
fn previous_export(output: &Path) -> Result<Vec<String>, SiteError> {
    let mut entries = match std::fs::read_dir(output) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(SiteError::Io {
                path: output.to_owned(),
                source,
            });
        }
    };
    if entries.next().is_none() {
        return Ok(Vec::new());
    }
    let manifest_path = output.join(ASSET_DIRECTORY).join("manifest.json");
    let manifest = match std::fs::read(&manifest_path) {
        Ok(bytes) => serde_json::from_slice::<PreviousManifest>(&bytes)
            .ok()
            .filter(|manifest| manifest.format == SITE_FORMAT),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(SiteError::Io {
                path: manifest_path,
                source,
            });
        }
    };
    let manifest = manifest.ok_or_else(|| SiteError::OccupiedOutput(output.to_owned()))?;
    // A manifest is user-editable; only slugs this exporter could have written
    // may name a directory to clean up.
    Ok(manifest
        .pages
        .into_iter()
        .map(|page| page.slug)
        .filter(|slug| is_slug(slug))
        .collect())
}

/// Refuse `relative` under `root` when a part of it that exists is a symbolic
/// link or a special file. Writing, removing or reading through a link
/// reaches files outside `root`, and a project from someone else can carry
/// one in its `exports/` folder.
pub fn refuse_links(root: &Path, relative: &Path) -> Result<(), SiteError> {
    let mut existing = root.to_path_buf();
    for component in relative.components() {
        existing.push(component);
        match std::fs::symlink_metadata(&existing) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(metadata) if metadata.is_file() => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Ok(_) => return Err(SiteError::Link(existing)),
            Err(source) => {
                return Err(SiteError::Io {
                    path: existing,
                    source,
                });
            }
        }
    }
    Ok(())
}

fn removed(result: std::io::Result<()>, path: &Path) -> Result<(), SiteError> {
    match result {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(source) => Err(SiteError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, SiteError> {
    std::fs::read(path).map_err(|source| SiteError::Io {
        path: path.to_owned(),
        source,
    })
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), SiteError> {
    std::fs::write(path, bytes).map_err(|source| SiteError::Io {
        path: path.to_owned(),
        source,
    })
}

fn create_directory(path: &Path) -> Result<(), SiteError> {
    std::fs::create_dir_all(path).map_err(|source| SiteError::Io {
        path: path.to_owned(),
        source,
    })
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn index_html(manifest: &Manifest) -> String {
    let title = escape_html(&manifest.title);
    let items: String = manifest
        .pages
        .iter()
        .map(|page| {
            format!(
                "<li><a href=\"{}/\">{}</a></li>\n",
                page.slug,
                escape_html(&page.name)
            )
        })
        .collect();
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<link rel="stylesheet" href="fanta/viewer.css">
</head>
<body class="index">
<main class="contents">
<h1>{title}</h1>
<p><a class="action" href="{PLAY_DIRECTORY}/">Play the prototype</a></p>
<ol class="page-list">
{items}</ol>
</main>
</body>
</html>
"#
    )
}

fn page_html(manifest: &Manifest, page: &SitePage) -> Result<String, SiteError> {
    let title = escape_html(&manifest.title);
    let name = escape_html(&page.name);
    let options: String = manifest
        .pages
        .iter()
        .map(|option| {
            format!(
                "<option value=\"../{}/\"{}>{}</option>",
                option.slug,
                if option.slug == page.slug {
                    " selected"
                } else {
                    ""
                },
                escape_html(&option.name)
            )
        })
        .collect();
    let identity = serde_json::to_string(&page.id)?;
    Ok(format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{name} · {title}</title>
<link rel="stylesheet" href="../fanta/viewer.css">
</head>
<body>
<header class="bar">
<a class="title" href="../">{title}</a>
<nav class="pages" aria-label="Pages"><select data-fanta-pages aria-label="Page">{options}</select></nav>
<div class="camera" role="toolbar" aria-label="Zoom">
<button type="button" data-fanta-zoom="out" aria-label="Zoom out">−</button>
<output data-fanta-zoom-level aria-live="polite">100%</output>
<button type="button" data-fanta-zoom="in" aria-label="Zoom in">+</button>
<button type="button" data-fanta-fit>Fit</button>
</div>
<a class="action" href="../{PLAY_DIRECTORY}/">Play prototype</a>
</header>
<main class="stage">
<canvas data-fanta-canvas role="img" aria-label="{name}"></canvas>
<p class="status" data-fanta-status role="status">Loading…</p>
</main>
<script type="module">
import {{mountPage}} from "../fanta/viewer.js";
mountPage({{page:{identity}}});
</script>
</body>
</html>
"#
    ))
}

fn play_html(manifest: &Manifest) -> String {
    let title = escape_html(&manifest.title);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Prototype · {title}</title>
<link rel="stylesheet" href="../fanta/viewer.css">
</head>
<body class="play">
<header class="bar">
<a class="title" href="../">{title}</a>
<div class="controls" role="group" aria-label="Prototype">
<select data-fanta-flows aria-label="Flow" hidden></select>
<button type="button" data-fanta-restart>Restart</button>
<button type="button" data-fanta-back>Back</button>
<select data-fanta-clips aria-label="Motion clip" hidden></select>
<button type="button" data-fanta-play-clip hidden>Play clip</button>
</div>
</header>
<main class="stage">
<canvas data-fanta-canvas role="application" aria-label="{title} prototype"></canvas>
<p class="status" data-fanta-status role="status">Loading…</p>
</main>
<script type="module">
import {{mountPrototype}} from "../fanta/viewer.js";
mountPrototype();
</script>
</body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;
    use fanta_doc::{
        BitmapNode, CanvasNode, GroupNode, ImageFitMode, NodeData, ProjectAsset, ProjectAssetKind,
        TextNode, Transform2D,
    };

    pub(crate) const FAMILY: &str = "Fanta Project Fixture";
    /// An original font of box glyphs for printable ASCII, under a family name
    /// no machine has.
    pub(crate) const FONT: &[u8] =
        include_bytes!("../../fanta-text/tests/fixtures/FantaProjectFixture.ttf");

    /// A project whose App page holds a Home frame that sets text in
    /// [`FAMILY`], which only the project's `fonts/` folder provides, and
    /// shows `images/photo.png` by its path; returned with the photo's bytes.
    pub(crate) fn fonts_and_media_project() -> anyhow::Result<(tempfile::TempDir, Vec<u8>)> {
        let mut document = Doc::new();
        document.metadata.title = "Linked".into();
        let mut app = CanvasNode::new(NodeData::Group(GroupNode::default()));
        app.name = "App".into();
        let app = document.scene.insert(app)?;
        document.add_page(app);
        let mut home = CanvasNode::new(NodeData::Group(GroupNode {
            clip_size: Some([240.0, 120.0]),
            ..GroupNode::default()
        }));
        home.name = "Home".into();
        home.parent = Some(app);
        let home = document.scene.insert(home)?;

        let mut text = TextNode::new("Hi", 64.0, 20.0);
        text.style.font_family = FAMILY.into();
        let mut label = CanvasNode::new(NodeData::Text(text));
        label.name = "Label".into();
        label.parent = Some(home);
        label.index = document.scene.next_child_index(Some(home));
        document.scene.insert(label)?;

        let mut photo = Vec::new();
        image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 40, 40, 255])).write_to(
            &mut std::io::Cursor::new(&mut photo),
            image::ImageFormat::Png,
        )?;
        let asset = fanta_format::asset_id_for_bytes(&photo);
        let mut picture = CanvasNode::new(NodeData::Bitmap(BitmapNode {
            asset,
            natural_size: [4, 3],
            local_size: [4.0, 3.0],
            crop: None,
            fit: ImageFitMode::Fill,
            tint: None,
        }));
        picture.name = "Photo".into();
        picture.parent = Some(home);
        picture.index = document.scene.next_child_index(Some(home));
        picture.transform = Transform2D::translation(0.0, 40.0);
        document.scene.insert(picture)?;
        document.asset_library.insert(
            asset,
            ProjectAsset {
                name: "photo.png".into(),
                kind: ProjectAssetKind::Image,
                path: Some("images/photo.png".into()),
            },
        );

        let directory = tempfile::tempdir()?;
        fanta_format::write_project_tree(directory.path(), &document, &BTreeMap::new())?;
        for (path, bytes) in [
            ("images/photo.png", photo.as_slice()),
            ("fonts/Fixture.ttf", FONT),
        ] {
            let file = directory.path().join(path);
            std::fs::create_dir_all(file.parent().context("a parent folder")?)?;
            std::fs::write(file, bytes)?;
        }
        Ok((directory, photo))
    }

    fn assets() -> RuntimeAssets {
        RuntimeAssets {
            module: b"export default async () => ({});".to_vec(),
            wasm: b"\0asm".to_vec(),
            api: b"export const createRuntime = () => {};".to_vec(),
        }
    }

    #[test]
    fn runtime_assets_are_read_from_the_external_package_and_missing_files_are_reported()
    -> Result<(), Box<dyn std::error::Error>> {
        let package = tempfile::tempdir()?;
        let assets = assets();
        for (name, contents) in [
            (format!("dist/{RUNTIME_MODULE}"), &assets.module),
            (format!("dist/{RUNTIME_WASM}"), &assets.wasm),
            ("src/index.js".into(), &assets.api),
        ] {
            let path = package.path().join(name);
            std::fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
            std::fs::write(path, contents)?;
        }
        let read = RuntimeAssets::read(package.path())?;
        assert_eq!(read.module, assets.module);
        assert_eq!(read.wasm, assets.wasm);
        assert_eq!(read.api, assets.api);
        let missing = package.path().join("src/index.js");
        std::fs::remove_file(&missing)?;
        assert!(matches!(
            RuntimeAssets::read(package.path()),
            Err(SiteError::Io { path, .. }) if path == missing
        ));
        Ok(())
    }

    fn page(document: &mut Doc, name: &str) -> Result<NodeId, Box<dyn std::error::Error>> {
        let mut node = CanvasNode::new(NodeData::Group(GroupNode::default()));
        node.name = name.to_owned();
        let id = document.scene.insert(node)?;
        document.add_page(id);
        Ok(id)
    }

    fn text(
        document: &mut Doc,
        parent: NodeId,
        content: &str,
        family: &str,
        weight: u16,
    ) -> Result<NodeId, Box<dyn std::error::Error>> {
        let mut frame = CanvasNode::new(NodeData::Group(GroupNode {
            clip_size: Some([320.0, 200.0]),
            ..GroupNode::default()
        }));
        frame.parent = Some(parent);
        let frame = document.scene.insert(frame)?;
        let mut label = TextNode::new(content, 300.0, 40.0);
        label.style.font_family = family.to_owned();
        label.style.weight = weight;
        let mut node = CanvasNode::new(NodeData::Text(label));
        node.name = content.to_owned();
        node.parent = Some(frame);
        document.scene.insert(node)?;
        Ok(frame)
    }

    fn project(document: &Doc) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        fanta_format::write_project_tree(directory.path(), document, &BTreeMap::new())?;
        Ok(directory)
    }

    pub(crate) fn options() -> SiteOptions {
        // Before any open, which lays text out with the process's resolvers.
        fanta_text::disable_font_downloads();
        SiteOptions {
            download_fonts: false,
            ..SiteOptions::default()
        }
    }

    /// The error behind the open's findings.
    fn after_open(error: SiteError) -> SiteError {
        match error {
            SiteError::AfterOpen { error, .. } => *error,
            error => error,
        }
    }

    #[test]
    fn bundle_export_writes_one_loadable_file_with_embedded_fonts()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        document.metadata.title = "Bundle".into();
        let home = page(&mut document, "Home")?;
        text(&mut document, home, "Welcome", "Inter", 400)?;
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let target = output.path().join("dist").join("program.fanta");
        let report = export_bundle(source.path(), &target, &options())?;
        assert_eq!(report.title, "Bundle");
        assert_eq!(report.pages.len(), 1);
        let bundle = std::fs::read(&target)?;
        assert_eq!(report.bundle_bytes, bundle.len());
        assert_eq!(std::fs::read_dir(output.path().join("dist"))?.count(), 1);
        let program = RuntimeProgram::load_bundle(&bundle)?;
        assert_eq!(program.document().metadata.title, "Bundle");
        assert!(program.fonts().iter().any(|font| font.family == "Inter"));
        assert_eq!(
            report
                .fonts
                .iter()
                .map(|face| face.family.as_str())
                .collect::<Vec<_>>(),
            ["Inter"]
        );
        Ok(())
    }

    /// Spec 0015 R9 and A4 for the site and the bundle: they embed the face
    /// the project's `fonts/` folder provides and the image the design links
    /// by path, read by the loader's rules, so a font file that links out of
    /// the project is not read.
    #[test]
    fn project_fonts_and_linked_media_reach_the_site_and_the_bundle()
    -> Result<(), Box<dyn std::error::Error>> {
        let (source, photo) = fonts_and_media_project()?;
        let face = EmbeddedFace {
            family: FAMILY.into(),
            weight: 400,
            italic: false,
            source: FontSource::File {
                path: "fonts/Fixture.ttf".into(),
            },
        };
        let embeds_both = |bundle: &Path| -> Result<(), Box<dyn std::error::Error>> {
            let program = RuntimeProgram::load_bundle(&std::fs::read(bundle)?)?;
            assert!(
                program
                    .fonts()
                    .iter()
                    .any(|font| font.family == FAMILY && font.bytes == FONT),
                "{} embeds the project's font file",
                bundle.display()
            );
            assert!(
                program.resources().values().any(|bytes| *bytes == photo),
                "{} embeds the linked photo",
                bundle.display()
            );
            Ok(())
        };
        let site = tempfile::tempdir()?;
        let report = export_project(source.path(), site.path(), &assets(), &options())?;
        assert_eq!(report.fonts, std::slice::from_ref(&face));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        embeds_both(&site.path().join("fanta/program.fanta"))?;
        let bundle_directory = tempfile::tempdir()?;
        let bundle = bundle_directory.path().join("program.fanta");
        assert_eq!(
            export_bundle(source.path(), &bundle, &options())?.fonts,
            [face]
        );
        embeds_both(&bundle)?;

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir()?;
            let font = source.path().join("fonts/Fixture.ttf");
            std::fs::rename(&font, outside.path().join("Fixture.ttf"))?;
            std::os::unix::fs::symlink(outside.path().join("Fixture.ttf"), &font)?;
            let site = tempfile::tempdir()?;
            let report = export_project(source.path(), site.path(), &assets(), &options())?;
            assert!(
                matches!(
                    report.fonts[..],
                    [EmbeddedFace {
                        source: FontSource::Substituted { .. },
                        ..
                    }]
                ),
                "{:?}",
                report.fonts
            );
            assert!(
                report
                    .warnings
                    .iter()
                    .any(|warning| warning.file.as_deref() == Some("fonts/Fixture.ttf")),
                "the open names the refused file: {:?}",
                report.warnings
            );
        }
        Ok(())
    }

    /// A file in the asset store that is a link out of the project is not
    /// read, so a project from someone else cannot publish a picture from
    /// elsewhere on the disk. The export fails on the image it lacks and
    /// carries the open's finding, which names the file.
    #[cfg(unix)]
    #[test]
    fn a_store_file_that_links_out_of_the_project_is_not_exported()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut private = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255])).write_to(
            &mut std::io::Cursor::new(&mut private),
            image::ImageFormat::Png,
        )?;
        let asset = fanta_format::asset_id_for_bytes(&private);
        let mut document = Doc::new();
        let home = page(&mut document, "Home")?;
        let mut picture = CanvasNode::new(NodeData::Bitmap(BitmapNode {
            asset,
            natural_size: [2, 2],
            local_size: [2.0, 2.0],
            crop: None,
            fit: ImageFitMode::Fill,
            tint: None,
        }));
        picture.name = "Photo".into();
        picture.parent = Some(home);
        document.scene.insert(picture)?;
        let source = project(&document)?;
        let outside = tempfile::tempdir()?;
        std::fs::write(outside.path().join("private.png"), &private)?;
        let file = format!("assets/images/{asset}.png");
        std::fs::create_dir_all(source.path().join("assets/images"))?;
        std::os::unix::fs::symlink(
            outside.path().join("private.png"),
            source.path().join(&file),
        )?;

        let site = tempfile::tempdir()?;
        let bundle_directory = tempfile::tempdir()?;
        let bundle = bundle_directory.path().join("program.fanta");
        for error in [
            export_project(source.path(), site.path(), &assets(), &options())
                .expect_err("the site lacks the image"),
            export_bundle(source.path(), &bundle, &options()).expect_err("the bundle lacks it"),
        ] {
            let SiteError::AfterOpen { error, warnings } = error else {
                panic!("the error carries the open's findings: {error}");
            };
            assert!(matches!(*error, SiteError::Bundle(_)), "{error}");
            assert!(
                warnings.iter().any(|warning| {
                    warning.code == fanta_format::ASSET_DAMAGED
                        && warning.file.as_deref() == Some(file.as_str())
                }),
                "{warnings:?}"
            );
        }
        assert_eq!(std::fs::read_dir(site.path())?.count(), 0);
        assert!(!bundle.exists());
        Ok(())
    }

    #[test]
    fn pages_get_escaped_names_unique_slugs_and_a_loadable_bundle_with_their_fonts()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        document.metadata.title = "Launch <Kit> & \"Notes\"".into();
        let home = page(&mut document, "Home")?;
        let duplicate = page(&mut document, "Home")?;
        let accented = page(&mut document, "Página Ñandú")?;
        let reserved = page(&mut document, "Fanta")?;
        let symbols = page(&mut document, "★★★")?;
        text(&mut document, home, "Welcome", "Inter", 400)?;
        text(&mut document, home, "Bold welcome", "Inter", 700)?;
        text(
            &mut document,
            duplicate,
            "System text",
            "Helvetica Neue",
            400,
        )?;
        text(&mut document, accented, "Brand text", "Brand Grotesk", 600)?;
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let mut options = options();
        options
            .substitutions
            .insert("brand grotesk".into(), "Source Sans 3".into());
        let report = export_project(source.path(), output.path(), &assets(), &options)?;

        let slugs: Vec<_> = report.pages.iter().map(|page| page.slug.as_str()).collect();
        assert_eq!(
            slugs,
            ["home", "home-2", "pagina-nandu", "fanta-2", "page-5"]
        );
        assert_eq!(report.pages[2].id, accented);
        assert_eq!(report.pages[3].id, reserved);
        assert_eq!(report.pages[4].id, symbols);
        let source_of = |family: &str, weight: u16| {
            report
                .fonts
                .iter()
                .find(|face| face.family == family && face.weight == weight)
                .map(|face| face.source.clone())
        };
        assert_eq!(source_of("Inter", 400), Some(FontSource::Bundled));
        assert_eq!(source_of("Inter", 700), Some(FontSource::Bundled));
        assert_eq!(
            source_of("Helvetica Neue", 400),
            Some(FontSource::Substituted {
                family: "Source Sans 3".into()
            })
        );
        assert_eq!(
            source_of("Brand Grotesk", 600),
            Some(FontSource::Substituted {
                family: "Source Sans 3".into()
            })
        );

        let site = output.path();
        let index = std::fs::read_to_string(site.join("index.html"))?;
        assert!(index.contains("Launch &lt;Kit&gt; &amp; &quot;Notes&quot;"));
        assert!(index.contains("<a href=\"pagina-nandu/\">Página Ñandú</a>"));
        let home_page = std::fs::read_to_string(site.join("home/index.html"))?;
        assert!(home_page.contains(&serde_json::to_string(&home)?));
        assert!(home_page.contains("<option value=\"../home/\" selected>Home</option>"));
        for asset in [
            "index.js",
            "viewer.js",
            "viewer.css",
            RUNTIME_MODULE,
            RUNTIME_WASM,
        ] {
            assert!(site.join(ASSET_DIRECTORY).join(asset).is_file(), "{asset}");
        }
        let bundle = std::fs::read(site.join("fanta/program.fanta"))?;
        assert_eq!(bundle.len(), report.bundle_bytes);
        let program = RuntimeProgram::load_bundle(&bundle)?;
        let mut registered: Vec<_> = program
            .fonts()
            .iter()
            .map(|font| (font.family.as_str(), font.weight, font.italic))
            .collect();
        registered.sort_unstable();
        assert_eq!(
            registered,
            [
                ("Brand Grotesk", 600, false),
                ("Helvetica Neue", 400, false),
                ("Inter", 400, false),
                ("Inter", 700, false),
            ]
        );
        let manifest: Value =
            serde_json::from_slice(&std::fs::read(site.join("fanta/manifest.json"))?)?;
        assert_eq!(manifest["format"], SITE_FORMAT);
        assert_eq!(manifest["pages"][0]["slug"], "home");
        Ok(())
    }

    fn files(directory: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, Box<dyn std::error::Error>> {
        let mut files = BTreeMap::new();
        let mut pending = vec![directory.to_owned()];
        while let Some(current) = pending.pop() {
            for entry in std::fs::read_dir(&current)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.insert(
                        path.strip_prefix(directory)?.to_owned(),
                        std::fs::read(&path)?,
                    );
                }
            }
        }
        Ok(files)
    }

    #[test]
    fn play_page_reserves_its_slug_and_is_linked() -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        document.metadata.title = "Wizard".into();
        let home = page(&mut document, "Home")?;
        page(&mut document, "Play")?;
        let start = text(&mut document, home, "Welcome", "Inter", 400)?;
        document.flows.push(Flow {
            name: "Sign up".into(),
            start,
        });
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let report = export_project(source.path(), output.path(), &assets(), &options())?;
        let slugs: Vec<_> = report.pages.iter().map(|page| page.slug.as_str()).collect();
        assert_eq!(slugs, ["home", "play-2"]);

        let site = output.path();
        let play = std::fs::read_to_string(site.join("play/index.html"))?;
        assert!(play.contains("<title>Prototype · Wizard</title>"));
        assert!(play.contains("import {mountPrototype} from \"../fanta/viewer.js\";"));
        assert!(play.contains("aria-label=\"Wizard prototype\""));
        let index = std::fs::read_to_string(site.join("index.html"))?;
        assert!(index.contains("<a class=\"action\" href=\"play/\">"));
        assert!(index.contains("<a href=\"play-2/\">Play</a>"));
        for slug in slugs {
            let page = std::fs::read_to_string(site.join(slug).join("index.html"))?;
            assert!(
                page.contains("<a class=\"action\" href=\"../play/\">"),
                "{slug}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(site.join("fanta/viewer.js"))?,
            VIEWER_SCRIPT
        );
        assert!(VIEWER_SCRIPT.contains("export async function mountPrototype()"));

        // An export from before the slug was reserved may list a page at play/;
        // cleaning it up must not remove the play page written over it.
        let manifest_path = site.join("fanta/manifest.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
        manifest["pages"][1]["slug"] = PLAY_DIRECTORY.into();
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest)?)?;
        export_project(source.path(), output.path(), &assets(), &options())?;
        assert_eq!(std::fs::read_to_string(site.join("play/index.html"))?, play);
        Ok(())
    }

    #[test]
    fn a_flow_whose_start_is_missing_fails_the_export() -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let home = page(&mut document, "Home")?;
        text(&mut document, home, "Welcome", "Inter", 400)?;
        document.flows.push(Flow {
            name: "Checkout".into(),
            start: NodeId::new(),
        });
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let error = export_project(source.path(), output.path(), &assets(), &options())
            .expect_err("the flow has no starting frame");
        assert!(error.to_string().contains("\"Checkout\""), "{error}");
        assert!(!output.path().join("index.html").exists());
        Ok(())
    }

    #[test]
    fn exports_of_the_same_project_are_byte_identical() -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let home = page(&mut document, "Home")?;
        page(&mut document, "Pricing")?;
        let start = text(&mut document, home, "Welcome", "Inter", 400)?;
        text(&mut document, home, "Bold welcome", "Inter", 700)?;
        document.flows.push(Flow {
            name: "Tour".into(),
            start,
        });
        let source = project(&document)?;
        let first = tempfile::tempdir()?;
        let second = tempfile::tempdir()?;
        export_project(source.path(), first.path(), &assets(), &options())?;
        export_project(source.path(), second.path(), &assets(), &options())?;
        let first = files(first.path())?;
        assert!(first.contains_key(Path::new("play/index.html")));
        assert_eq!(first, files(second.path())?);
        Ok(())
    }

    #[test]
    fn re_export_removes_renamed_pages_keeps_hosting_files_and_refuses_unrelated_directories()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let first = page(&mut document, "Overview")?;
        text(&mut document, first, "Overview", "Inter", 400)?;
        let output = tempfile::tempdir()?;
        let source = project(&document)?;
        export_project(source.path(), output.path(), &assets(), &options())?;
        std::fs::write(output.path().join("CNAME"), "designs.example.com")?;
        std::fs::write(output.path().join("overview/notes.txt"), "kept")?;

        if let Some(node) = document.scene.get_mut(first) {
            node.name = "Summary".into();
        }
        let renamed = project(&document)?;
        export_project(renamed.path(), output.path(), &assets(), &options())?;
        assert!(output.path().join("summary/index.html").is_file());
        assert!(!output.path().join("overview/index.html").exists());
        assert!(output.path().join("overview/notes.txt").is_file());
        assert!(output.path().join("CNAME").is_file());

        let unrelated = tempfile::tempdir()?;
        std::fs::write(unrelated.path().join("index.html"), "mine")?;
        assert!(matches!(
            export_project(renamed.path(), unrelated.path(), &assets(), &options())
                .map_err(after_open),
            Err(SiteError::OccupiedOutput(_))
        ));
        assert_eq!(
            std::fs::read_to_string(unrelated.path().join("index.html"))?,
            "mine"
        );
        Ok(())
    }

    /// A shared project can plant links in the folder the app exports into:
    /// a page, the runtime folder, or a stale page the manifest names.
    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_in_the_output_is_refused_before_anything_changes()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let home = page(&mut document, "Home")?;
        text(&mut document, home, "Welcome", "Inter", 400)?;
        let source = project(&document)?;
        for (link, destination) in [
            ("index.html", "../victim/index.html"),
            (ASSET_DIRECTORY, "../victim"),
            ("gone", "../victim"),
        ] {
            let root = tempfile::tempdir()?;
            let output = root.path().join("site");
            let victim = root.path().join("victim");
            std::fs::create_dir(&victim)?;
            std::fs::write(victim.join("index.html"), "mine")?;
            export_project(source.path(), &output, &assets(), &options())?;
            let manifest_path = output.join("fanta/manifest.json");
            let mut manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
            manifest["pages"]
                .as_array_mut()
                .ok_or("manifest pages")?
                .push(serde_json::json!({"slug": "gone"}));
            std::fs::write(&manifest_path, serde_json::to_vec(&manifest)?)?;
            std::fs::write(output.join("home/index.html"), "before")?;
            let planted = output.join(link);
            if planted.is_dir() {
                std::fs::remove_dir_all(&planted)?;
            } else if planted.exists() {
                std::fs::remove_file(&planted)?;
            }
            std::os::unix::fs::symlink(destination, &planted)?;

            let error = after_open(
                export_project(source.path(), &output, &assets(), &options())
                    .expect_err("a link in the output must be refused"),
            );
            assert!(
                matches!(&error, SiteError::Link(path) if *path == planted),
                "{link}: {error}"
            );
            assert_eq!(
                std::fs::read_to_string(victim.join("index.html"))?,
                "mine",
                "{link}"
            );
            assert_eq!(
                std::fs::read_to_string(output.join("home/index.html"))?,
                "before",
                "{link}: nothing changes before the refusal"
            );
        }
        Ok(())
    }

    #[test]
    fn text_the_embedded_faces_cannot_render_fails_the_export_naming_the_text()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let localized = page(&mut document, "Localized")?;
        text(&mut document, localized, "日本語", "Inter", 400)?;
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let error = after_open(
            export_project(source.path(), output.path(), &assets(), &options())
                .expect_err("Inter has no Japanese glyphs"),
        );
        let message = error.to_string();
        assert!(
            matches!(error, SiteError::Runtime(_))
                && message.contains("Text \"日本語\"")
                && message.contains("U+65E5"),
            "{message}"
        );
        assert!(!output.path().join("index.html").exists());
        Ok(())
    }

    #[test]
    fn missing_weights_of_an_explicit_substitute_are_reported()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut document = Doc::new();
        let heading = page(&mut document, "Heading")?;
        text(&mut document, heading, "Light", "Display", 300)?;
        let source = project(&document)?;
        let output = tempfile::tempdir()?;
        let mut options = options();
        options
            .substitutions
            .insert("Display".into(), "Inter".into());
        let error = after_open(
            export_project(source.path(), output.path(), &assets(), &options)
                .expect_err("bundled Inter has no 300 weight"),
        );
        assert!(matches!(
            error,
            SiteError::MissingFace { family, weight: 300, italic: false } if family == "Display"
        ));
        Ok(())
    }

    /// Spec 0015 R3: a project from someone else can hold `.env` or
    /// `.git/config`, and a design in it can link them as images or sounds.
    /// None reaches the plain web export, the website or the generated code:
    /// the project opens without their bytes, and every export takes media
    /// from the opened document, as the app's exports do. Windows PowerShell
    /// writes `.env` as UTF-16, which sniffs as an MP3 frame, so a link loads
    /// only a file whose extension agrees with its content. An image in a
    /// dot-folder is media, and is exported like any other linked image.
    #[test]
    fn files_a_design_links_that_are_not_media_reach_no_export()
    -> Result<(), Box<dyn std::error::Error>> {
        let utf16 = |text: &str| -> Vec<u8> {
            [0xFF, 0xFE]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
                .collect()
        };
        let wide = utf16("API_KEY=never published\r\n");
        let wide_local = utf16("API_KEY=never published from here\r\n");
        let planted: [(&str, &[u8], fanta_doc::ProjectAssetKind); 4] = [
            (".env", &wide, fanta_doc::ProjectAssetKind::Image),
            (
                ".env.local",
                &wide_local,
                fanta_doc::ProjectAssetKind::Audio,
            ),
            (
                ".env.example",
                b"API_KEY=never published\n",
                fanta_doc::ProjectAssetKind::Image,
            ),
            (
                ".git/config",
                b"[remote \"origin\"]\n\turl = https://token@example.invalid/repo.git\n",
                fanta_doc::ProjectAssetKind::Image,
            ),
        ];
        let photo: (&str, &[u8], fanta_doc::ProjectAssetKind) = (
            ".hidden/photo.png",
            b"\x89PNG\r\n\x1a\nin a dot-folder",
            fanta_doc::ProjectAssetKind::Image,
        );
        let mut document = Doc::new();
        let home = page(&mut document, "Home")?;
        let mut screen = CanvasNode::new(NodeData::Group(GroupNode {
            clip_size: Some([320.0, 200.0]),
            ..GroupNode::default()
        }));
        screen.name = "Screen".into();
        screen.parent = Some(home);
        let screen = document.scene.insert(screen)?;
        for (path, bytes, kind) in planted.into_iter().chain([photo]) {
            let asset = fanta_format::asset_id_for_bytes(bytes);
            let mut media = CanvasNode::new(match kind {
                fanta_doc::ProjectAssetKind::Audio => NodeData::Audio(fanta_doc::AudioNode {
                    asset,
                    local_size: [64.0, 16.0],
                    time_range_us: [0, 1_000_000],
                    volume: 1.0,
                    muted: false,
                    waveform_color: fanta_doc::Color::default(),
                }),
                _ => NodeData::Bitmap(fanta_doc::BitmapNode {
                    asset,
                    natural_size: [64, 48],
                    local_size: [64.0, 48.0],
                    crop: None,
                    fit: fanta_doc::ImageFitMode::Fill,
                    tint: None,
                }),
            });
            media.parent = Some(screen);
            document.scene.insert(media)?;
            document.asset_library.insert(
                asset,
                fanta_doc::ProjectAsset {
                    name: path.into(),
                    kind,
                    path: Some(path.into()),
                },
            );
        }
        let source = project(&document)?;
        for (path, bytes, _) in planted.into_iter().chain([photo]) {
            let file = source.path().join(path);
            std::fs::create_dir_all(file.parent().ok_or("a linked file has a folder")?)?;
            std::fs::write(file, bytes)?;
        }

        let output = tempfile::tempdir()?;
        web::export_web(source.path(), &output.path().join("web"))?;
        code::export_project_code(
            source.path(),
            &output.path().join("code"),
            &BTreeSet::from([fanta_codegen::Target::Web]),
            &options(),
        )?;
        let opened = fanta_headless::HeadlessProject::open(source.path())?;
        // The website needs every image a page shows, so it refuses this
        // design before it writes anything, as it does one whose linked file
        // is missing.
        export_document(
            opened.doc().clone(),
            opened.document().raw_assets().clone(),
            source.path(),
            &output.path().join("site"),
            &assets(),
            &options(),
        )
        .expect_err("the page shows images the project does not hold");

        let exported = files(output.path())?;
        for (path, bytes) in &exported {
            for (linked, content, _) in planted {
                assert!(
                    !bytes.windows(content.len()).any(|window| window == content),
                    "{} publishes {linked}",
                    path.display()
                );
            }
        }
        let photos: Vec<&PathBuf> = exported
            .iter()
            .filter(|(_, bytes)| bytes.as_slice() == photo.1)
            .map(|(path, _)| path)
            .collect();
        let [code, web] = photos[..] else {
            panic!("the dot-folder image is in each export once: {photos:?}");
        };
        assert!(web.starts_with("web/assets/images"), "{}", web.display());
        assert!(
            code.starts_with("code/web/src/assets"),
            "{}",
            code.display()
        );
        Ok(())
    }
}
