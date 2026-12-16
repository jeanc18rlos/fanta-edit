//! `fanta-site --plain`: export a project as plain web files (spec 0007).
//! The projection and writer live in `fanta-format`
//! (`write_web_project_tree`); the renderer-derived data comes from the
//! shared `ProjectRenderSource` in `fanta-headless`, the same one every
//! save path uses (R10). The web files are an export, so they are written
//! outside the project tree (spec 0015 R14).

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use fanta_format::{ProjectManifest, WebReport, write_web_project_tree};
use fanta_headless::HeadlessProject;
use fanta_headless::export::ProjectRenderSource;

/// The project folder that may hold exports: the seeded `.gitignore` ignores
/// it, so an export there leaves the project's history clean.
const EXPORTS_DIRECTORY: &str = "exports";

/// Project `project` into `output`, which must lie outside the project or
/// under its `exports/` folder. The output must be missing, empty, or a
/// previous web export; a project or any other folder is refused rather than
/// overwritten. An image, video or sound a design links by path is stored in
/// the output's `assets/`, as every save into a folder without the file does;
/// another linked file is not exported.
pub fn export_web(project: &Path, output: &Path) -> Result<WebReport> {
    let opened = HeadlessProject::open(project)
        .with_context(|| format!("opening Fanta project at {}", project.display()))?;
    check_output(opened.root(), output)?;
    fs::create_dir_all(output).with_context(|| format!("creating {}", output.display()))?;

    let doc = opened.doc();
    let render = ProjectRenderSource::new(doc, opened.document().asset_resolver());
    let (_, report) = write_web_project_tree(
        output,
        doc,
        opened.document().raw_assets(),
        Some(&render),
        opened.warnings(),
    )?;
    Ok(report)
}

fn check_output(project_root: &Path, output: &Path) -> Result<()> {
    let resolved = resolve(output)?;
    if resolved.starts_with(project_root)
        && !resolved.starts_with(project_root.join(EXPORTS_DIRECTORY))
    {
        bail!(
            "{} is inside the project at {}; export to a folder outside it or under its {EXPORTS_DIRECTORY}/ folder",
            output.display(),
            project_root.display()
        );
    }
    let mut entries = match fs::read_dir(output) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", output.display())),
        Ok(entries) => entries,
    };
    if entries.next().is_none() {
        return Ok(());
    }
    let manifest = match fs::read(output.join("fanta.json")) {
        Ok(manifest) => manifest,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(
            "{} is not empty and not a previous web export; refusing to overwrite it",
            output.display()
        ),
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}/fanta.json", output.display()));
        }
    };
    // An export marks itself as web storage. Any other folder with a manifest
    // is a project, and writing an export over it would prune its sources.
    if !serde_json::from_slice::<ProjectManifest>(&manifest)
        .is_ok_and(|manifest| manifest.storage.as_deref() == Some("web"))
    {
        bail!(
            "{} is a Fanta project, not a web export; refusing to overwrite it",
            output.display()
        );
    }
    Ok(())
}

/// `path` made absolute with the links in its existing part resolved, so an
/// output that does not exist yet still compares with the canonical project
/// root, and a link cannot smuggle it into the project.
fn resolve(path: &Path) -> Result<PathBuf> {
    let absolute =
        std::path::absolute(path).with_context(|| format!("resolving {}", path.display()))?;
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            component => {
                resolved.push(component);
                match resolved.canonicalize() {
                    Ok(canonical) => resolved = canonical,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(error)
                            .with_context(|| format!("resolving {}", resolved.display()));
                    }
                }
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use fanta_doc::color::Color;
    use fanta_doc::value::VarValue;
    use fanta_doc::variables::{Mode, Variable, VariableCollection};
    use fanta_doc::{
        CanvasNode, Doc, GroupNode, ModeId, NodeData, NodeId, Operation, Transform2D, VectorNode,
    };

    fn write_fixture_project() -> (tempfile::TempDir, NodeId) {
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
        let collection_id = fanta_doc::VariableCollectionId::new();
        let variable_id = fanta_doc::VariableId::new();
        let mut card_id = None;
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
            if name == "Card" {
                card_id = Some(layer.id);
                // Bound to the Surface variable inserted below; ids are the
                // defaults, so the forward reference resolves.
                layer
                    .bindings
                    .insert(fanta_doc::BoundProp::FillColor { index: 0 }, variable_id);
            }
            doc.apply(Operation::create_node(layer)).expect("layer");
        }
        let card_id = card_id.expect("card id");

        let (light, dark) = (ModeId::new(), ModeId::new());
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
                variable_order: Vec::new(),
            },
        );
        doc.variables.variables.insert(
            variable_id,
            Variable {
                id: variable_id,
                collection: collection_id,
                name: "Surface".into(),
                ty: fanta_doc::value::VariableType::Color,
                values_by_mode: [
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
                ]
                .into(),
                scopes: Vec::new(),
                options: Vec::new(),
            },
        );

        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &BTreeMap::new())
            .expect("write the project");
        (directory, card_id)
    }

    /// The fixture exported into a folder of its own, outside the project.
    fn export_fixture() -> (tempfile::TempDir, tempfile::TempDir, NodeId) {
        let (project, card) = write_fixture_project();
        let output = tempfile::tempdir().expect("output directory");
        export_web(project.path(), output.path()).expect("export");
        (project, output, card)
    }

    /// A1 and A3 (T1 scope): the full web-format file set appears (R1), with
    /// no FNX, no FSS and no wasm, and a second export over the first is
    /// byte-identical (R5).
    #[test]
    fn exports_the_file_set_deterministically() {
        let (project, _) = write_fixture_project();
        let scratch = tempfile::tempdir().expect("output directory");
        let output = scratch.path();
        let report = export_web(project.path(), output).expect("export");
        assert_eq!(report.pages.len(), 2);
        assert!(report.pages.iter().all(|page| page.error.is_none()));

        for file in [
            "fanta.json",
            "index.html",
            "viewer.js",
            "canvas.js",
            "editor.js",
            "tokens.css",
            "design.css",
            "pages.js",
            "report.json",
            "pages/home/page.svg",
            "pages/home/page.css",
            "pages/home/map.json",
            "pages/home/nodes.json",
            "pages/about/page.svg",
            "pages/about/page.css",
            "pages/about/map.json",
            "pages/about/nodes.json",
        ] {
            assert!(output.join(file).is_file(), "missing {file}");
        }
        // Spec 0015 R14: an export is not a project, so it gets no agent
        // guide, editor support or output folders.
        for name in [
            "AGENTS.md",
            "fanta.md",
            "fnx.d.ts",
            ".prettierrc.json",
            ".prettierignore",
            ".gitignore",
            "previews",
            "exports",
        ] {
            assert!(!output.join(name).exists(), "the export holds {name}");
        }
        let manifest = fs::read_to_string(output.join("fanta.json")).expect("manifest");
        assert!(
            manifest.contains("\"storage\": \"web\""),
            "the manifest must mark web storage:\n{manifest}"
        );
        let home = fs::read_to_string(output.join("pages/home/page.svg")).expect("home svg");
        assert!(
            home.contains("data-name=\"Card\""),
            "nodes keep their names:\n{home}"
        );
        assert!(home.contains("<rect"), "a rectangle emits a <rect>:\n{home}");
        let css = fs::read_to_string(output.join("pages/home/page.css")).expect("page css");
        assert!(
            css.contains("fill: var(--theme-surface, #FFFFFF);"),
            "a bound fill styles through the token:\n{css}"
        );
        let aggregator = fs::read_to_string(output.join("design.css")).expect("design css");
        assert!(
            aggregator.contains("@import url(\"pages/home/page.css\");"),
            "design.css imports each page stylesheet:\n{aggregator}"
        );
        let mut snapshot = BTreeMap::new();
        for entry in walk(output) {
            snapshot.insert(entry.clone(), fs::read(&entry).expect("read"));
        }
        assert!(
            !snapshot.keys().any(|path| {
                path.extension()
                    .is_some_and(|e| e == "wasm" || e == "fnx" || e == "fss")
            }),
            "the projection must not ship WebAssembly or FNX sources"
        );

        let second = export_web(project.path(), output).expect("re-export");
        assert_eq!(second.pages.len(), 2);
        for (path, bytes) in &snapshot {
            assert_eq!(
                &fs::read(path).expect("re-read"),
                bytes,
                "{} changed across identical exports",
                path.display()
            );
        }
    }

    /// A2 (T1 scope): the id map names every node with its display-form id.
    #[test]
    fn page_map_lists_nodes_by_display_id() {
        let (_project, output, card) = export_fixture();
        let map: serde_json::Value = serde_json::from_slice(
            &fs::read(output.path().join("pages/home/map.json")).expect("map"),
        )
        .expect("parse");
        let id = card.to_string();
        assert!(id.starts_with("n_"), "display ids are prefixed, got {id}");
        assert_eq!(map["nodes"][&id]["name"], "Card");
        let bounds = map["nodes"][&id]["bounds"].as_array().expect("bounds");
        assert_eq!(bounds[2].as_f64(), Some(120.0));
        assert_eq!(bounds[3].as_f64(), Some(80.0));
    }

    /// R6 groundwork: `nodes.json` carries the complete node records keyed by
    /// the persisted (bare ULID) id form.
    #[test]
    fn nodes_json_holds_full_records_by_persisted_id() {
        let (_project, output, card) = export_fixture();
        let nodes: serde_json::Value = serde_json::from_slice(
            &fs::read(output.path().join("pages/home/nodes.json")).expect("nodes"),
        )
        .expect("parse");
        let bare = serde_json::to_value(card).expect("key");
        let bare = bare.as_str().expect("string key");
        assert!(
            nodes.get(bare).is_some(),
            "nodes.json keys are bare ULIDs; missing {bare} in:\n{nodes}"
        );
        assert_eq!(nodes[bare]["name"], "Card");
    }

    /// A5: every mode appears as a class and the default mode fills `:root`.
    #[test]
    fn tokens_css_carries_modes_as_classes() {
        let (_project, output, _) = export_fixture();
        let css = fs::read_to_string(output.path().join("tokens.css")).expect("css");
        assert!(css.contains(".theme--light {"), "missing light scope in:\n{css}");
        assert!(css.contains(".theme--dark {"), "missing dark scope in:\n{css}");
        assert!(
            css.contains("--theme-surface: #FFFFFF;"),
            "missing light value in:\n{css}"
        );
        assert!(
            css.contains("--theme-surface: #000000;"),
            "missing dark value in:\n{css}"
        );
        assert!(css.contains(":root {"), "missing :root in:\n{css}");
    }

    /// Spec 0015 R9, the linked-media half: an image the design links by its
    /// project path is stored in the export's `assets/`, where its page draws
    /// it. A linked file that is not media is not exported, and a symlink in
    /// the output is never written through, nor a file left at a linked path.
    #[test]
    fn stores_linked_media_in_the_export_and_nothing_else() {
        let (project, _) = write_fixture_project();
        let (mut doc, assets) = fanta_format::read_project_tree(project.path()).expect("read");
        let photo = b"\x89PNG\r\n\x1a\nlinked photo".to_vec();
        let secret = b"API_KEY=not for the web".to_vec();
        for (path, bytes) in [("images/photo.png", &photo), ("notes/secret.txt", &secret)] {
            let asset = fanta_format::asset_id_for_bytes(bytes);
            let mut image = CanvasNode::new(NodeData::Bitmap(fanta_doc::BitmapNode {
                asset,
                natural_size: [64, 48],
                local_size: [64.0, 48.0],
                crop: None,
                fit: fanta_doc::ImageFitMode::Fill,
                tint: None,
            }));
            image.parent = doc.pages().first().copied();
            doc.apply(Operation::create_node(image)).expect("image");
            doc.asset_library.insert(
                asset,
                fanta_doc::ProjectAsset {
                    name: path.into(),
                    kind: fanta_doc::ProjectAssetKind::Image,
                    path: Some(path.into()),
                },
            );
            let file = project.path().join(path);
            fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            fs::write(&file, bytes).expect("linked file");
        }
        fanta_format::write_project_tree(project.path(), &doc, &assets).expect("save");

        let scratch = tempfile::tempdir().expect("output");
        let output = scratch.path().join("site");
        export_web(project.path(), &output).expect("export");
        let victim = scratch.path().join("victim");
        fs::create_dir_all(&victim).expect("victim folder");
        fs::write(victim.join("photo.png"), b"not the export's").expect("victim file");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&victim, output.join("images")).expect("planted link");
        export_web(project.path(), &output).expect("export over the planted link");

        assert_eq!(
            fs::read(victim.join("photo.png")).expect("victim file"),
            b"not the export's"
        );
        let stored: Vec<PathBuf> = walk(&output.join("assets"))
            .into_iter()
            .filter(|path| fs::read(path).is_ok_and(|bytes| bytes == photo))
            .collect();
        let [stored] = &stored[..] else {
            panic!("the photo is stored once in the export: {stored:?}");
        };
        let href = stored
            .strip_prefix(&output)
            .expect("inside the export")
            .to_string_lossy()
            .replace('\\', "/");
        assert!(href.starts_with("assets/images/"), "{href}");
        let home = fs::read_to_string(output.join("pages/home/page.svg")).expect("home svg");
        assert!(home.contains(&format!("href=\"{href}\"")), "{home}");
        for file in walk(&output) {
            let bytes = fs::read(&file).expect("exported file");
            assert!(
                !bytes.windows(secret.len()).any(|window| window == secret),
                "{} publishes the linked text file",
                file.display()
            );
        }
    }

    /// Spec 0015 R14: the web files never land among the project's sources,
    /// however the output path names the project; its git-ignored exports/
    /// folder is the one place inside it an export may go.
    #[test]
    fn refuses_an_output_inside_the_project_except_its_exports_folder() {
        let (project, _) = write_fixture_project();
        let outside = tempfile::tempdir().expect("outside directory");
        let project_name = project.path().file_name().expect("project folder name");
        let mut inside = vec![
            project.path().to_path_buf(),
            project.path().join("web"),
            project.path().join("pages").join("web"),
            outside.path().join("..").join(project_name).join("web"),
        ];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(project.path(), outside.path().join("link"))
                .expect("link to the project");
            inside.push(outside.path().join("link").join("web"));
        }
        for output in &inside {
            let error = export_web(project.path(), output).expect_err("must refuse");
            assert!(
                error.to_string().contains("is inside the project"),
                "{}: {error:#}",
                output.display()
            );
        }
        assert!(!project.path().join("web").exists());
        assert!(!project.path().join("pages").join("web").exists());

        let exports = project.path().join("exports").join("web");
        export_web(project.path(), &exports).expect("export into exports/");
        assert!(exports.join("index.html").is_file());
    }

    /// The export prunes what it did not write, so it must never write over a
    /// project (a manifest without web storage) or an unrelated folder.
    #[test]
    fn refuses_to_overwrite_a_project_or_an_unrelated_folder() {
        let (project, _) = write_fixture_project();
        let other = tempfile::tempdir().expect("other project");
        fanta_format::scaffold_project_tree(other.path()).expect("scaffold a project");
        let manifest = fs::read(other.path().join("fanta.json")).expect("manifest");
        let error = export_web(project.path(), other.path()).expect_err("must refuse");
        assert!(
            error.to_string().contains("is a Fanta project"),
            "{error:#}"
        );
        assert_eq!(
            fs::read(other.path().join("fanta.json")).expect("kept"),
            manifest
        );
        assert!(!other.path().join("index.html").exists());

        let unrelated = tempfile::tempdir().expect("unrelated folder");
        fs::write(unrelated.path().join("keep.txt"), "user file").expect("file");
        let error = export_web(project.path(), unrelated.path()).expect_err("must refuse");
        assert!(error.to_string().contains("refusing"), "{error:#}");
        assert_eq!(
            fs::read_to_string(unrelated.path().join("keep.txt")).expect("kept"),
            "user file"
        );
    }

    /// Spec 0015 A10: exporting a git project, beside it or into its
    /// git-ignored exports/ folder, leaves `git status` clean.
    #[test]
    fn exporting_leaves_the_project_git_status_clean() {
        let (project, _) = write_fixture_project();
        git(project.path(), &["init", "--quiet"]);
        git(project.path(), &["add", "--all"]);
        git(project.path(), &["commit", "--quiet", "-m", "Fixture"]);
        let outside = tempfile::tempdir().expect("output directory");
        export_web(project.path(), outside.path()).expect("export beside the project");
        export_web(project.path(), &project.path().join("exports").join("web"))
            .expect("export into exports/");
        assert_eq!(git(project.path(), &["status", "--porcelain"]), "");
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "a test may block on the git command it runs"
    )]
    fn git(directory: &Path, arguments: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(directory)
            .args(["-c", "user.name=Fanta"])
            .args(["-c", "user.email=fanta@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(arguments)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }

    fn walk(directory: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut stack = vec![directory.to_path_buf()];
        while let Some(directory) = stack.pop() {
            let Ok(entries) = fs::read_dir(&directory) else {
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
}
