//! `fanta-codegen`: write the workspace `fanta_codegen` generates from a
//! project, with the engine's golden render of every story (spec 0017 T2).
//! A rerun keeps the files the team edited since the last generation and
//! lists them; goldens and stories always follow the design.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use fanta_codegen::{
    Finding, FontFace, GOLDENS_DIR, GoldenRequest, MANIFEST_FILE, MANIFEST_FORMAT, Manifest,
    NATIVE_STORIES_FILE, Options, STORIES_FILE, StoryFrame, Target, sha256_hex,
};
use fanta_doc::Doc;
use fanta_format::runtime::RuntimeFont;
use fanta_headless::export::{
    ExportEncoding, ExportSizing, ProjectRenderSource, export_node, resolve_export_bindings,
};
use fanta_headless::{HeadlessDocument, HeadlessProject};
use fanta_render::{AssetResolver, TextRenderContext};
use fanta_text::{FontRegistration, LayoutEngine};

use crate::{
    EmbeddedFace, FontLibrary, SiteOptions, create_directory, refuse_links, removed,
    requested_faces, slug, write,
};

/// The one folder inside a project a generation may be written to; the
/// project's `.gitignore` leaves it out.
const EXPORTS_DIRECTORY: &str = "exports";

/// What a generation wrote, compared with the generation before it.
#[derive(Debug)]
pub struct CodeReport {
    pub components: Changes,
    pub screens: Changes,
    /// Generated files the team changed since the last generation, left as
    /// they are.
    pub kept: Vec<String>,
    pub findings: Vec<Finding>,
    /// Goldens rendered into `goldens/`.
    pub goldens: usize,
    pub fonts: Vec<EmbeddedFace>,
    /// Goldens that could not be drawn and faces no `@font-face` can load.
    pub warnings: Vec<String>,
}

/// Components or screens added, changed and removed since the previous
/// generation, matched by design id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// Open the project at `project` headlessly and write its code into `output`.
pub fn export_project_code(
    project: &Path,
    output: &Path,
    targets: &BTreeSet<Target>,
    options: &SiteOptions,
) -> Result<CodeReport> {
    let opened = HeadlessProject::open(project)
        .with_context(|| format!("opening Fanta project at {}", project.display()))?;
    export_code(opened.document(), opened.root(), output, targets, options)
}

/// Write the code for `document`, the project at `project` as loaded (unsaved
/// edits included), into `output`. `options` chooses the fonts as for a
/// website, and its title names the project in the manifest.
pub fn export_code(
    document: &HeadlessDocument,
    project: &Path,
    output: &Path,
    targets: &BTreeSet<Target>,
    options: &SiteOptions,
) -> Result<CodeReport> {
    check_location(project, output)?;
    let previous = previous_generation(output)?;
    let doc = document.doc();
    let (registrations, fonts) =
        FontLibrary::new(options, project)?.embed(&requested_faces(doc)?)?;
    let mut warnings = Vec::new();
    let codegen_options = Options {
        targets: targets.clone(),
        project_name: [
            options.title.as_deref(),
            Some(doc.metadata.title.as_str()),
            project.file_name().and_then(OsStr::to_str),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or("Untitled")
        .to_owned(),
        fonts: font_faces(&registrations, &mut warnings),
    };
    // Goldens and engine rasters draw with exactly the faces the workspace
    // ships, never a system font or a download the browser would not have.
    let text = TextRenderContext::new(
        LayoutEngine::from_fonts(
            registrations.iter().map(|font| FontRegistration {
                family: &font.family,
                weight: font.weight,
                italic: font.italic,
                face_index: font.face_index,
                bytes: &font.bytes,
            }),
            &BTreeMap::new(),
        )
        .context("loading the fonts the text uses")?,
    );
    let assets = document.asset_resolver();
    let (mut generation, goldens) = text.with(|| -> Result<_> {
        let render = ProjectRenderSource::new(doc, assets.clone());
        let generation =
            fanta_codegen::generate(doc, document.raw_assets(), &codegen_options, Some(&render))?;
        let goldens = render_goldens(doc, assets, &generation.goldens, &mut warnings);
        Ok((generation, goldens))
    })?;

    for path in [STORIES_FILE, NATIVE_STORIES_FILE] {
        let Some(stories) = generation.files.get_mut(path) else {
            continue;
        };
        let mut frames: Vec<StoryFrame> = serde_json::from_slice(stories)
            .with_context(|| format!("reading the generated {path}"))?;
        for frame in &mut frames {
            if let Some(golden) = goldens.get(&frame.id) {
                frame.width = golden.width;
                frame.height = golden.height;
                frame.offset = golden.offset;
            }
        }
        *stories = serde_json::to_vec_pretty(&frames).with_context(|| format!("writing {path}"))?;
        stories.push(b'\n');
    }
    let rendered = goldens.len();
    for (story, golden) in goldens {
        generation
            .files
            .insert(format!("{GOLDENS_DIR}/{story}.png"), golden.bytes);
    }
    generation.manifest.files = generation
        .files
        .iter()
        .filter(|(path, _)| *path != MANIFEST_FILE)
        .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
        .collect();
    generation
        .files
        .insert(MANIFEST_FILE.to_owned(), generation.manifest.to_json()?);

    let kept = write_workspace(output, &generation.files, previous.as_ref())?;
    let [components_before, screens_before] = designs(previous.as_ref());
    let [components, screens] = designs(Some(&generation.manifest));
    Ok(CodeReport {
        components: changes(&components_before, &components),
        screens: changes(&screens_before, &screens),
        kept,
        findings: generation.findings,
        goldens: rendered,
        fonts,
        warnings,
    })
}

/// Refuse an output inside the project tree other than its `exports/`.
fn check_location(project: &Path, output: &Path) -> Result<()> {
    let project = project
        .canonicalize()
        .with_context(|| format!("resolving {}", project.display()))?;
    let output = resolved(output)?;
    if output.starts_with(&project) && !output.starts_with(project.join(EXPORTS_DIRECTORY)) {
        bail!(
            "{} is inside the project at {}; write the code outside the project or under its {EXPORTS_DIRECTORY}/ folder",
            output.display(),
            project.display()
        );
    }
    Ok(())
}

/// `path` made absolute with symlinks resolved as far as it exists. The rest
/// does not exist yet, so it is applied by name, the way creating it will.
fn resolved(path: &Path) -> Result<PathBuf> {
    let absolute =
        std::path::absolute(path).with_context(|| format!("resolving {}", path.display()))?;
    let mut existing = absolute.as_path();
    let mut missing = Vec::new();
    let mut resolved = loop {
        match existing.canonicalize() {
            Ok(resolved) => break resolved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.extend(existing.components().next_back());
                existing = existing
                    .parent()
                    .with_context(|| format!("resolving {}", path.display()))?;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("resolving {}", existing.display()));
            }
        }
    };
    for component in missing.into_iter().rev() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => resolved.push(name),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
    Ok(resolved)
}

/// The manifest of the generation already in `output`; `None` when `output`
/// is missing or empty. Any other directory is refused.
fn previous_generation(output: &Path) -> Result<Option<Manifest>> {
    let mut entries = match std::fs::read_dir(output) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", output.display())),
    };
    if entries.next().is_none() {
        return Ok(None);
    }
    refuse_links(output, Path::new(MANIFEST_FILE))?;
    let path = output.join(MANIFEST_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(
            "{} is not empty and has no {MANIFEST_FILE}, so it is not a previous generation; refusing to write into it",
            output.display()
        ),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let manifest: Manifest = serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "{} is not a fanta-codegen manifest; refusing to write into {}",
            path.display(),
            output.display()
        )
    })?;
    if manifest.format != MANIFEST_FORMAT {
        bail!(
            "{} has format {:?}, not {MANIFEST_FORMAT:?}; refusing to write into {}",
            path.display(),
            manifest.format,
            output.display()
        );
    }
    Ok(Some(manifest))
}

/// Files a rerun replaces even when the team edited them: what the package
/// tests compare against, and the manifest itself.
fn follows_design(path: &str) -> bool {
    path == MANIFEST_FILE
        || path == STORIES_FILE
        || path == NATIVE_STORIES_FILE
        || path.ends_with(".stories.tsx")
        || path
            .strip_prefix(GOLDENS_DIR)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Write `files` into `output` over the generation `previous` describes, and
/// remove the files it wrote that `files` no longer has. A file whose bytes
/// differ from what `previous` recorded, or that no generation wrote, is the
/// team's: it is kept and returned, unless the design always owns it.
fn write_workspace(
    output: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    previous: Option<&Manifest>,
) -> Result<Vec<String>> {
    let manifest = files
        .get(MANIFEST_FILE)
        .context("the generation has no manifest")?;
    // Every path is checked before anything changes, so a refusal leaves the
    // workspace as it was.
    let mut writes = Vec::new();
    for (path, bytes) in files {
        let target = workspace_path(output, path)?
            .with_context(|| format!("the generated path {path:?} leaves the workspace"))?;
        if path != MANIFEST_FILE {
            writes.push((path, bytes, target));
        }
    }
    let mut removals = Vec::new();
    for (path, hash) in previous
        .map(|manifest| &manifest.files)
        .into_iter()
        .flatten()
    {
        // The manifest is a file anyone can edit: only a path this generator
        // could have written may name a file to remove.
        if !files.contains_key(path)
            && let Some(target) = workspace_path(output, path)?
        {
            removals.push((path, hash, target));
        }
    }

    let mut kept = Vec::new();
    // Stale files go first: where the file system ignores case, a component
    // renamed by case alone has the same files under both spellings.
    for (path, hash, target) in removals {
        match read_existing(&target)? {
            None => {}
            Some(current) if follows_design(path) || sha256_hex(&current) == *hash => {
                std::fs::remove_file(&target)
                    .with_context(|| format!("removing {}", target.display()))?;
                for directory in target
                    .ancestors()
                    .skip(1)
                    .take_while(|directory| *directory != output)
                {
                    removed(std::fs::remove_dir(directory), directory)?;
                }
            }
            Some(_) => kept.push(path.clone()),
        }
    }
    let recorded = |path: &str| previous.and_then(|manifest| manifest.files.get(path));
    for (path, bytes, target) in writes {
        match read_existing(&target)? {
            Some(current) if current == *bytes => {}
            Some(current)
                if !follows_design(path) && recorded(path) != Some(&sha256_hex(&current)) =>
            {
                kept.push(path.clone());
            }
            _ => {
                if let Some(parent) = target.parent() {
                    create_directory(parent)?;
                }
                write(&target, bytes)?;
            }
        }
    }
    create_directory(output)?;
    write(&output.join(MANIFEST_FILE), manifest)?;
    kept.sort();
    Ok(kept)
}

/// `path` under `output`, when it is a relative path of plain names. Refused
/// when a part of it that exists is a symbolic link or a special file.
fn workspace_path(output: &Path, path: &str) -> Result<Option<PathBuf>> {
    let relative = Path::new(path);
    if path.is_empty()
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Ok(None);
    }
    refuse_links(output, relative)?;
    Ok(Some(output.join(relative)))
}

fn read_existing(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// The manifest's components and screens by design id, each with the name
/// the report gives it and its hash.
fn designs(manifest: Option<&Manifest>) -> [BTreeMap<String, (String, String)>; 2] {
    let Some(manifest) = manifest else {
        return Default::default();
    };
    [
        manifest
            .components
            .iter()
            .map(|component| {
                let name = format!("{}/{}", component.level, component.name);
                (component.design.clone(), (name, component.hash.clone()))
            })
            .collect(),
        manifest
            .screens
            .iter()
            .map(|screen| {
                let entry = (screen.name.clone(), screen.hash.clone());
                (screen.design.clone(), entry)
            })
            .collect(),
    ]
}

fn changes(
    before: &BTreeMap<String, (String, String)>,
    after: &BTreeMap<String, (String, String)>,
) -> Changes {
    let mut changes = Changes::default();
    for (design, now) in after {
        match before.get(design) {
            None => changes.added.push(now.0.clone()),
            Some(then) if then != now => changes.changed.push(now.0.clone()),
            Some(_) => {}
        }
    }
    for (design, then) in before {
        if !after.contains_key(design) {
            changes.removed.push(then.0.clone());
        }
    }
    changes
}

/// The faces the workspace ships, named after the family inside each file
/// and its content, so one file serves every face it registers.
fn font_faces(fonts: &[RuntimeFont], warnings: &mut Vec<String>) -> Vec<FontFace> {
    let mut faces = Vec::new();
    for font in fonts {
        if font.face_index != 0 {
            warnings.push(format!(
                "Could not declare {} {} with @font-face: it is face {} of a font collection; add it as its own font file",
                font.family, font.weight, font.face_index
            ));
            continue;
        }
        let name = fanta_text::font_family_names(&font.bytes)
            .into_iter()
            .next()
            .map(|(_, name)| slug(&name))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "font".to_owned());
        let extension = match font.bytes.get(..4) {
            Some(b"OTTO") => "otf",
            Some(b"ttcf") => "ttc",
            _ => "ttf",
        };
        faces.push(FontFace {
            family: font.family.clone(),
            weight: font.weight,
            italic: font.italic,
            file: format!("{name}-{}.{extension}", &sha256_hex(&font.bytes)[..16]),
            bytes: font.bytes.clone(),
        });
    }
    faces
}

/// A golden and the box its story renders in, in CSS pixels.
struct Golden {
    bytes: Vec<u8>,
    width: f64,
    height: f64,
    /// Where the node's own box sits in the golden: past its shadows and
    /// strokes.
    offset: [f64; 2],
}

/// Render every request on a copy of `doc` with the request's modes active,
/// keyed by story. A golden that cannot be drawn becomes a warning.
fn render_goldens(
    doc: &Doc,
    assets: Option<Arc<dyn AssetResolver>>,
    requests: &[GoldenRequest],
    warnings: &mut Vec<String>,
) -> BTreeMap<String, Golden> {
    let mut by_modes: BTreeMap<_, Vec<&GoldenRequest>> = BTreeMap::new();
    for request in requests {
        by_modes.entry(&request.modes).or_default().push(request);
    }
    let mut goldens = BTreeMap::new();
    for (modes, requests) in by_modes {
        let mut themed = doc.clone_for_persist();
        themed
            .active_modes
            .extend(modes.iter().map(|(collection, mode)| (*collection, *mode)));
        let resolved = resolve_export_bindings(&themed);
        for request in requests {
            let golden = export_node(
                &themed,
                assets.clone(),
                request.node,
                ExportEncoding::Png,
                ExportSizing::Scale(request.scale),
            )
            .and_then(|image| {
                let own = resolved
                    .scene
                    .world_bounds(request.node)
                    .context("the node has no box")?;
                // The export centres the drawn bounds in the image.
                let width = f64::from(image.width) / request.scale;
                let height = f64::from(image.height) / request.scale;
                let center = image.bounds.center();
                Ok(Golden {
                    bytes: image.bytes,
                    width,
                    height,
                    offset: [
                        round(own.min_x - (center.x - width / 2.0)),
                        round(own.min_y - (center.y - height / 2.0)),
                    ],
                })
            });
            match golden {
                Ok(golden) => {
                    goldens.insert(request.story.clone(), golden);
                }
                Err(error) => warnings.push(format!(
                    "Could not render the golden of story {}: {error:#}",
                    request.story
                )),
            }
        }
    }
    goldens
}

/// Hundredths of a pixel, as the generator writes story boxes.
fn round(value: f64) -> f64 {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanta_doc::color::Color;
    use fanta_doc::value::{VarValue, VariableType};
    use fanta_doc::variables::{Mode, Variable, VariableCollection};
    use fanta_doc::{
        BoundProp, CanvasNode, ComponentDef, ComponentId, Fill, GroupNode, InstanceNode, ModeId,
        NodeData, NodeId, Operation, TextNode, Transform2D, VariableCollectionId, VariableId,
    };

    const CHIP: ComponentId = ComponentId::from_u128(9000);
    const CHIP_ROOT: NodeId = NodeId::from_u128(3);
    /// What the CLI generates by default.
    const TARGETS: [Target; 2] = [Target::Web, Target::Native];

    fn create(
        doc: &mut Doc,
        id: u128,
        parent: Option<NodeId>,
        name: &str,
        data: NodeData,
    ) -> Result<NodeId> {
        let mut node = CanvasNode::new(data);
        node.id = NodeId::from_u128(id);
        node.name = name.to_owned();
        node.parent = parent;
        node.index = doc.scene.next_child_index(parent);
        doc.apply(Operation::create_node(node))?;
        Ok(NodeId::from_u128(id))
    }

    /// A Theme collection with Light and Dark, an `Atoms/Chip` master whose
    /// fill is bound to Theme/Accent, and a Home screen holding a chip.
    fn design() -> Result<Doc> {
        let mut doc = Doc::new();
        doc.metadata.title = "Codegen Fixture".into();
        let theme = VariableCollectionId::from_u128(1);
        let (light, dark) = (ModeId::from_u128(1), ModeId::from_u128(2));
        doc.apply(Operation::CreateVariableCollection {
            collection: Box::new(VariableCollection {
                id: theme,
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
                variable_order: Vec::new(),
            }),
        })?;
        let accent = VariableId::from_u128(1);
        doc.apply(Operation::CreateVariable {
            variable: Box::new(Variable {
                id: accent,
                collection: theme,
                name: "Accent".into(),
                ty: VariableType::Color,
                values_by_mode: [
                    (
                        light,
                        VarValue::Color {
                            value: Color::rgb(37, 99, 235),
                        },
                    ),
                    (
                        dark,
                        VarValue::Color {
                            value: Color::rgb(249, 115, 22),
                        },
                    ),
                ]
                .into(),
                scopes: Vec::new(),
                options: Vec::new(),
            }),
        })?;

        let components = create(
            &mut doc,
            1,
            None,
            "Components",
            NodeData::Group(GroupNode::default()),
        )?;
        doc.add_page(components);
        let chip = create(
            &mut doc,
            3,
            Some(components),
            "Atoms/Chip",
            NodeData::Group(GroupNode {
                clip_size: Some([96.0, 32.0]),
                background: Some(Fill::solid(Color::WHITE)),
                ..GroupNode::default()
            }),
        )?;
        if let Some(node) = doc.scene.get_mut(chip) {
            node.bindings
                .insert(BoundProp::FillColor { index: 0 }, accent);
        }
        let mut label = TextNode::new("Chip", 64.0, 20.0);
        label.style.font_family = "Inter".into();
        label.style.size_px = 14.0;
        label.style.color = Color::WHITE;
        let label = create(&mut doc, 4, Some(chip), "Label", NodeData::Text(label))?;
        if let Some(node) = doc.scene.get_mut(label) {
            node.transform = Transform2D::translation(16.0, 6.0);
        }
        doc.apply(Operation::DefineComponent {
            def: Box::new(ComponentDef::new(CHIP, chip, "Atoms/Chip")),
        })?;

        let app = create(
            &mut doc,
            2,
            None,
            "App",
            NodeData::Group(GroupNode::default()),
        )?;
        doc.add_page(app);
        let home = create(
            &mut doc,
            5,
            Some(app),
            "Home",
            NodeData::Group(GroupNode {
                clip_size: Some([240.0, 120.0]),
                background: Some(Fill::solid(Color::WHITE)),
                ..GroupNode::default()
            }),
        )?;
        let instance = create(
            &mut doc,
            6,
            Some(home),
            "Chip",
            NodeData::Instance(InstanceNode {
                component: CHIP,
                overrides: Vec::new(),
                prop_values: BTreeMap::new(),
                derived: Vec::new(),
                local_size: [96.0, 32.0],
            }),
        )?;
        if let Some(node) = doc.scene.get_mut(instance) {
            node.transform = Transform2D::translation(16.0, 16.0);
        }
        Ok(doc)
    }

    fn project(doc: &Doc) -> Result<tempfile::TempDir> {
        let directory = tempfile::tempdir()?;
        fanta_format::write_project_tree(directory.path(), doc, &BTreeMap::new())?;
        Ok(directory)
    }

    fn generate(project: &Path, output: &Path) -> Result<CodeReport> {
        export_project_code(
            project,
            output,
            &BTreeSet::from(TARGETS),
            &crate::tests::options(),
        )
    }

    fn snapshot(directory: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
        let mut files = BTreeMap::new();
        let mut pending = vec![directory.to_path_buf()];
        while let Some(current) = pending.pop() {
            for entry in std::fs::read_dir(&current)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.insert(
                        path.strip_prefix(directory)?.to_path_buf(),
                        std::fs::read(&path)?,
                    );
                }
            }
        }
        Ok(files)
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "the test reads the project's git status, as a person would"
    )]
    fn git(directory: &Path, arguments: &[&str]) -> Result<String> {
        let output = std::process::Command::new("git")
            .current_dir(directory)
            .args([
                "-c",
                "user.name=Fanta Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(arguments)
            .output()?;
        if !output.status.success() {
            bail!(
                "git {arguments:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(String::from_utf8(output.stdout)?)
    }

    fn golden_pixel(output: &Path, story: &str, at: (u32, u32)) -> Result<[u8; 4]> {
        let golden = image::load_from_memory(&std::fs::read(
            output.join(GOLDENS_DIR).join(format!("{story}.png")),
        )?)?
        .to_rgba8();
        Ok(golden.get_pixel(at.0, at.1).0)
    }

    /// A1: the same project gives the same bytes twice, written into the
    /// project's git-ignored `exports/`, and the project's git status stays
    /// clean.
    #[test]
    fn generating_twice_gives_the_same_bytes_and_a_clean_project() -> Result<()> {
        let project = project(&design()?)?;
        git(project.path(), &["init", "--quiet"])?;
        git(project.path(), &["add", "--all"])?;
        git(
            project.path(),
            &["commit", "--quiet", "--no-verify", "-m", "Fixture"],
        )?;
        let output = project.path().join("exports/code");

        let first = generate(project.path(), &output)?;
        assert_eq!(first.components.added, ["atoms/Chip"]);
        assert_eq!(first.screens.added, ["Home"]);
        assert!(
            first.kept.is_empty() && first.warnings.is_empty(),
            "{first:?}"
        );
        let files = snapshot(&output)?;
        for story in [
            "atoms-chip--default",
            "atoms-chip--default-theme-dark",
            "screens-home--default",
        ] {
            assert!(
                files.contains_key(Path::new(&format!("goldens/{story}.png"))),
                "missing the golden of {story}: {:?}",
                files.keys()
            );
        }
        assert_eq!(
            first.goldens,
            files
                .keys()
                .filter(|path| path.starts_with("goldens"))
                .count()
        );
        assert_eq!(
            files[Path::new(STORIES_FILE)],
            files[Path::new(NATIVE_STORIES_FILE)],
            "both packages' stories take the goldens' boxes"
        );
        let manifest: Manifest = serde_json::from_slice(&files[Path::new(MANIFEST_FILE)])?;
        let recorded: BTreeSet<&str> = manifest.files.keys().map(String::as_str).collect();
        let written: BTreeSet<String> = files
            .keys()
            .filter(|path| *path != Path::new(MANIFEST_FILE))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            recorded,
            written.iter().map(String::as_str).collect(),
            "the manifest hashes every file it wrote"
        );
        let font = written
            .iter()
            .find(|path| path.starts_with("theme/fonts/inter-") && path.ends_with(".ttf"))
            .expect("the Inter face is copied");
        let tokens = String::from_utf8_lossy(&files[Path::new("theme/tokens.css")]).into_owned();
        assert!(
            tokens.contains(&format!(
                "font-family: 'Inter';\n  src: url(\"{}\");",
                font.trim_start_matches("theme/")
            )),
            "{tokens}"
        );

        let second = generate(project.path(), &output)?;
        assert_eq!(second.components, Changes::default());
        assert_eq!(second.screens, Changes::default());
        assert!(second.kept.is_empty());
        assert!(
            snapshot(&output)? == files,
            "the second generation changed bytes"
        );
        assert_eq!(git(project.path(), &["status", "--porcelain"])?, "");
        Ok(())
    }

    /// A8: an edited component survives a rerun and is listed, while its
    /// stories and goldens follow the changed design.
    #[test]
    fn an_edited_component_is_kept_while_stories_and_goldens_refresh() -> Result<()> {
        let mut doc = design()?;
        let output = tempfile::tempdir()?;
        let output = output.path().join("code");
        let first = project(&doc)?;
        generate(first.path(), &output)?;
        let component = output.join("web/src/components/atoms/Chip/Chip.tsx");
        let stories = output.join("web/src/components/atoms/Chip/Chip.stories.tsx");
        let golden = output.join("goldens/atoms-chip--default.png");
        let edited = format!(
            "{}// Wired to the API by the team.\n",
            std::fs::read_to_string(&component)?
        );
        std::fs::write(&component, &edited)?;
        std::fs::write(&stories, "// a story the team broke\n")?;
        let first_golden = std::fs::read(&golden)?;

        if let Some(GroupNode { clip_size, .. }) = doc
            .scene
            .get_mut(CHIP_ROOT)
            .and_then(|node| node.data.as_group_mut())
        {
            *clip_size = Some([128.0, 32.0]);
        }
        let second = project(&doc)?;
        let report = generate(second.path(), &output)?;
        assert_eq!(report.components.changed, ["atoms/Chip"]);
        assert_eq!(report.kept, ["web/src/components/atoms/Chip/Chip.tsx"]);
        assert_eq!(std::fs::read_to_string(&component)?, edited);
        let manifest: Manifest =
            serde_json::from_slice(&std::fs::read(output.join(MANIFEST_FILE))?)?;
        assert_eq!(
            manifest
                .files
                .get("web/src/components/atoms/Chip/Chip.stories.tsx"),
            Some(&sha256_hex(&std::fs::read(&stories)?)),
            "the stories follow the design"
        );
        assert_ne!(std::fs::read(&golden)?, first_golden);
        let frames: Vec<StoryFrame> =
            serde_json::from_slice(&std::fs::read(output.join(STORIES_FILE))?)?;
        let frame = frames
            .iter()
            .find(|frame| frame.id == "atoms-chip--default")
            .context("the chip's story box")?;
        assert_eq!(
            (frame.width, frame.height, frame.offset),
            (128.0, 32.0, [0.0, 0.0])
        );
        let decoded = image::load_from_memory(&std::fs::read(&golden)?)?;
        assert_eq!((decoded.width(), decoded.height()), (128, 32));

        let third = generate(second.path(), &output)?;
        assert_eq!(
            third.kept,
            ["web/src/components/atoms/Chip/Chip.tsx"],
            "the edit stays the team's"
        );
        Ok(())
    }

    /// Spec 0015 R9 and A4 for the code: the face the project's `fonts/`
    /// folder provides ships in `theme/fonts/` with an `@font-face` rule, and
    /// each package carries the image the design links by path.
    #[test]
    fn project_fonts_and_linked_media_reach_the_code() -> Result<()> {
        let (project, photo) = crate::tests::fonts_and_media_project()?;
        let output = tempfile::tempdir()?;
        let report = generate(project.path(), output.path())?;
        assert_eq!(
            report
                .fonts
                .iter()
                .map(|face| (face.family.as_str(), &face.source))
                .collect::<Vec<_>>(),
            [(
                crate::tests::FAMILY,
                &crate::FontSource::File {
                    path: "fonts/Fixture.ttf".into()
                }
            )]
        );
        let files = snapshot(output.path())?;
        let (font, _) = files
            .iter()
            .find(|(path, bytes)| path.starts_with("theme/fonts") && *bytes == crate::tests::FONT)
            .context("the project's font file is in theme/fonts/")?;
        let tokens = String::from_utf8_lossy(&files[Path::new("theme/tokens.css")]).into_owned();
        assert!(
            tokens.contains(&format!(
                "font-family: '{}';\n  src: url(\"{}\");",
                crate::tests::FAMILY,
                font.strip_prefix("theme")?.display()
            )),
            "{tokens}"
        );
        for package in ["web", "native"] {
            assert!(
                files.iter().any(|(path, bytes)| {
                    path.starts_with(Path::new(package).join("src/assets")) && *bytes == photo
                }),
                "{package} carries the linked photo: {:?}",
                files.keys()
            );
        }
        Ok(())
    }

    /// A component whose fill is bound to a token renders each mode's value.
    #[test]
    fn light_and_dark_goldens_of_a_bound_fill_differ() -> Result<()> {
        let project = project(&design()?)?;
        let output = tempfile::tempdir()?;
        generate(project.path(), output.path())?;
        let light = golden_pixel(output.path(), "atoms-chip--default", (4, 4))?;
        let dark = golden_pixel(output.path(), "atoms-chip--default-theme-dark", (4, 4))?;
        assert_eq!(light, [37, 99, 235, 255]);
        assert_eq!(dark, [249, 115, 22, 255]);
        Ok(())
    }

    #[test]
    fn an_unrelated_directory_is_refused_and_left_alone() -> Result<()> {
        let project = project(&design()?)?;
        let output = tempfile::tempdir()?;
        std::fs::write(output.path().join("notes.md"), "mine")?;
        let error = generate(project.path(), output.path()).expect_err("must refuse");
        assert!(error.to_string().contains("refusing"), "{error:#}");
        assert_eq!(snapshot(output.path())?.len(), 1);
        Ok(())
    }

    #[test]
    fn an_output_in_the_project_outside_exports_is_refused() -> Result<()> {
        let project = project(&design()?)?;
        for inside in ["code", "exports/../code", "pages/code"] {
            let error =
                generate(project.path(), &project.path().join(inside)).expect_err("must refuse");
            assert!(
                error.to_string().contains("inside the project"),
                "{inside}: {error:#}"
            );
        }
        assert!(!project.path().join("code").exists());
        Ok(())
    }

    fn generation(entries: &[(&str, &str)]) -> Result<BTreeMap<String, Vec<u8>>> {
        let mut files: BTreeMap<String, Vec<u8>> = entries
            .iter()
            .map(|(path, contents)| ((*path).to_owned(), contents.as_bytes().to_vec()))
            .collect();
        let manifest = Manifest {
            format: MANIFEST_FORMAT.to_owned(),
            version: 1,
            project: "Fixture".into(),
            components: Vec::new(),
            screens: Vec::new(),
            files: files
                .iter()
                .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
                .collect(),
            findings: Vec::new(),
        };
        files.insert(MANIFEST_FILE.to_owned(), manifest.to_json()?);
        Ok(files)
    }

    /// R12: a rerun removes what the design no longer produces only when the
    /// team did not edit it; stories and goldens follow the design anyway,
    /// and a file no generation wrote is never replaced.
    #[test]
    fn a_rerun_replaces_and_removes_only_unedited_files() -> Result<()> {
        let output = tempfile::tempdir()?;
        let output = output.path();
        let first = generation(&[
            ("web/a.ts", "a"),
            ("web/gone/b.ts", "b"),
            ("web/gone/c.ts", "c"),
            ("web/Old.stories.tsx", "story"),
            ("goldens/old.png", "png"),
        ])?;
        assert!(write_workspace(output, &first, None)?.is_empty());
        std::fs::write(output.join("web/a.ts"), "a, edited")?;
        std::fs::write(output.join("web/gone/c.ts"), "c, edited")?;
        std::fs::write(output.join("web/Old.stories.tsx"), "story, edited")?;
        std::fs::write(output.join("web/new.ts"), "the team's")?;
        std::fs::write(output.join("notes.md"), "the team's")?;

        let previous: Manifest = serde_json::from_slice(&first[MANIFEST_FILE])?;
        let second = generation(&[("web/a.ts", "a2"), ("web/new.ts", "generated")])?;
        let kept = write_workspace(output, &second, Some(&previous))?;
        assert_eq!(kept, ["web/a.ts", "web/gone/c.ts", "web/new.ts"]);
        assert_eq!(
            std::fs::read_to_string(output.join("web/a.ts"))?,
            "a, edited"
        );
        assert_eq!(
            std::fs::read_to_string(output.join("web/new.ts"))?,
            "the team's"
        );
        assert!(!output.join("web/gone/b.ts").exists());
        assert!(output.join("web/gone/c.ts").exists());
        assert!(!output.join("web/Old.stories.tsx").exists());
        assert!(
            !output.join("goldens").exists(),
            "an emptied folder goes too"
        );
        assert!(output.join("notes.md").exists());
        assert_eq!(
            std::fs::read(output.join(MANIFEST_FILE))?,
            second[MANIFEST_FILE]
        );
        Ok(())
    }

    /// Where the file system ignores case (macOS, Windows), both spellings of
    /// a component renamed by case alone name the same files.
    #[test]
    fn a_rename_by_case_only_moves_unedited_files_and_keeps_edited_ones() -> Result<()> {
        let output = tempfile::tempdir()?;
        let output = output.path();
        let first = generation(&[
            ("web/Field/Field.tsx", "Field"),
            ("web/Field/Field.stories.tsx", "Field story"),
            ("web/Field/index.ts", "export * from \"./Field\";"),
            ("web/Tag/Tag.tsx", "Tag"),
        ])?;
        write_workspace(output, &first, None)?;
        std::fs::write(output.join("web/Tag/Tag.tsx"), "Tag, edited")?;

        let previous: Manifest = serde_json::from_slice(&first[MANIFEST_FILE])?;
        let renamed = [
            ("web/FIELD/FIELD.tsx", "FIELD"),
            ("web/FIELD/FIELD.stories.tsx", "FIELD story"),
            ("web/FIELD/index.ts", "export * from \"./FIELD\";"),
        ];
        let second = generation(&[renamed.as_slice(), &[("web/TAG/TAG.tsx", "TAG")]].concat())?;
        let kept = write_workspace(output, &second, Some(&previous))?;
        for (path, contents) in renamed {
            assert_eq!(
                std::fs::read_to_string(output.join(path))?,
                contents,
                "{path}"
            );
        }
        let folders = std::fs::read_dir(output.join("web"))?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<Result<BTreeSet<_>>>()?;
        assert!(
            folders.contains("FIELD") && !folders.contains("Field"),
            "{folders:?}"
        );
        assert_eq!(
            std::fs::read_to_string(output.join("web/Tag/Tag.tsx"))?,
            "Tag, edited"
        );
        assert!(
            kept.iter().any(|path| path == "web/Tag/Tag.tsx"),
            "{kept:?}"
        );
        assert!(
            kept.iter()
                .all(|path| path.eq_ignore_ascii_case("web/Tag/Tag.tsx")),
            "only the edit is the team's: {kept:?}"
        );
        Ok(())
    }

    /// A link the team's repository carries at a generated path, or a folder
    /// link with a manifest entry under it, must not let a rerun write or
    /// remove a file outside the workspace.
    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_in_the_workspace_is_refused_before_anything_changes() -> Result<()> {
        for (link, destination) in [
            ("web/tests/stories.json", "../../../victim/notes.txt"),
            ("goldens", "../victim"),
        ] {
            let root = tempfile::tempdir()?;
            let output = root.path().join("code");
            let victim = root.path().join("victim");
            std::fs::create_dir(&victim)?;
            std::fs::write(victim.join("notes.txt"), "mine")?;
            std::fs::write(victim.join("keep.txt"), "mine")?;
            let first = generation(&[
                ("web/a.ts", "a"),
                ("web/tests/stories.json", "[]"),
                ("goldens/a.png", "png"),
            ])?;
            write_workspace(&output, &first, None)?;
            let planted = output.join(link);
            if planted.is_dir() {
                std::fs::remove_dir_all(&planted)?;
            } else {
                std::fs::remove_file(&planted)?;
            }
            std::os::unix::fs::symlink(destination, &planted)?;
            let mut previous: Manifest = serde_json::from_slice(&first[MANIFEST_FILE])?;
            previous
                .files
                .insert("goldens/keep.txt".into(), sha256_hex(b"mine"));

            let second = generation(&[("web/a.ts", "a2"), ("web/tests/stories.json", "[1]")])?;
            let error =
                write_workspace(&output, &second, Some(&previous)).expect_err("must refuse");
            assert!(error.to_string().contains("symbolic link"), "{error:#}");
            assert_eq!(std::fs::read_to_string(victim.join("notes.txt"))?, "mine");
            assert_eq!(std::fs::read_to_string(victim.join("keep.txt"))?, "mine");
            assert_eq!(
                std::fs::read_to_string(output.join("web/a.ts"))?,
                "a",
                "{link}: nothing changes before the refusal"
            );
        }
        Ok(())
    }

    /// The previous manifest is read before anything is written; a link
    /// there would read a file outside the workspace, or hang on a pipe.
    #[cfg(unix)]
    #[test]
    fn a_linked_manifest_is_refused_before_it_is_read() -> Result<()> {
        let root = tempfile::tempdir()?;
        let output = root.path().join("code");
        std::fs::create_dir(&output)?;
        let elsewhere = root.path().join("manifest.json");
        std::fs::write(
            &elsewhere,
            &generation(&[("web/a.ts", "a")])?[MANIFEST_FILE],
        )?;
        std::os::unix::fs::symlink(&elsewhere, output.join(MANIFEST_FILE))?;
        let error = previous_generation(&output).expect_err("must refuse");
        assert!(error.to_string().contains("symbolic link"), "{error:#}");
        Ok(())
    }

    #[test]
    fn changes_match_components_by_design_id() {
        let designs = |entries: [(&str, &str, &str); 3]| {
            entries
                .into_iter()
                .map(|(design, name, hash)| (design.to_owned(), (name.to_owned(), hash.to_owned())))
                .collect::<BTreeMap<_, _>>()
        };
        let before = designs([
            ("n_1", "atoms/Button", "1"),
            ("n_2", "atoms/Badge", "2"),
            ("n_3", "atoms/Old", "3"),
        ]);
        let after = designs([
            ("n_1", "atoms/Button", "1"),
            ("n_2", "atoms/Tag", "2"),
            ("n_4", "atoms/New", "4"),
        ]);
        assert_eq!(
            changes(&before, &after),
            Changes {
                added: vec!["atoms/New".into()],
                changed: vec!["atoms/Tag".into()],
                removed: vec!["atoms/Old".into()],
            }
        );
    }
}
