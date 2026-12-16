//! Spec 0009 R10: the hostile-edit corpus under `tests/corpus`. Each case is
//! a project folder with one outside edit applied, and `<case>.expected.json`
//! lists what a checker must report for it.

use fanta_doc::value::VarValue;
use fanta_doc::value::VariableType;
use fanta_doc::variables::{Mode, Variable, VariableCollection};
use fanta_doc::{
    AssetId, BoundProp, CanvasNode, Color, ComponentDef, ComponentId, Doc, Fill, GroupNode,
    InstanceNode, ModeId, NodeData, NodeId, TextNode, Transform2D, VariableCollectionId,
    VariableId, VectorNode,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn node(data: NodeData, name: &str, parent: Option<NodeId>, x: f64) -> CanvasNode {
    let mut node = CanvasNode::new(data);
    node.name = name.into();
    node.parent = parent;
    node.transform = Transform2D::translation(x, 0.0);
    node
}

/// One page with a token-bound card, a label, a photo and a component
/// instance, plus the component's own page: every kind of reference the
/// checker follows.
fn base_project() -> (Doc, BTreeMap<AssetId, Vec<u8>>) {
    let mut doc = Doc::new();
    doc.metadata.title = "Corpus".into();
    let page = doc
        .scene
        .insert(node(NodeData::Group(GroupNode::default()), "Home", None, 0.0))
        .unwrap();
    let card = doc
        .scene
        .insert(node(
            NodeData::Vector(VectorNode::rect_solid(0.0, 0.0, 120.0, 80.0, Color::WHITE)),
            "Card",
            Some(page),
            0.0,
        ))
        .unwrap();
    doc.scene
        .insert(node(
            NodeData::Text(TextNode::new("Hello", 100.0, 20.0)),
            "Label",
            Some(page),
            140.0,
        ))
        .unwrap();

    let photo_bytes = b"\x89PNG\r\n\x1a\ncorpus photo".to_vec();
    let asset = fanta_format::asset_id_for_bytes(&photo_bytes);
    let mut photo = VectorNode::rect_solid(0.0, 0.0, 40.0, 40.0, Color::BLACK);
    photo.fills[0] = serde_json::from_value::<Fill>(serde_json::json!({
        "kind": "image", "asset": asset, "mode": "fill",
    }))
    .unwrap();
    doc.scene
        .insert(node(NodeData::Vector(photo), "Photo", Some(page), 260.0))
        .unwrap();

    let component_page = doc
        .scene
        .insert(node(NodeData::Group(GroupNode::default()), "Components", None, 0.0))
        .unwrap();
    let chip_root = doc
        .scene
        .insert(node(
            NodeData::Group(GroupNode {
                clip_size: Some([48.0, 24.0]),
                ..Default::default()
            }),
            "Chip",
            Some(component_page),
            0.0,
        ))
        .unwrap();
    doc.scene
        .insert(node(
            NodeData::Vector(VectorNode::rect_solid(0.0, 0.0, 48.0, 24.0, Color::BLACK)),
            "Chip background",
            Some(chip_root),
            0.0,
        ))
        .unwrap();
    let chip = ComponentId::new();
    doc.components
        .defs
        .insert(chip, ComponentDef::new(chip, chip_root, "Chip"));
    doc.scene
        .insert(node(
            NodeData::Instance(InstanceNode {
                component: chip,
                overrides: Vec::new(),
                prop_values: BTreeMap::new(),
                derived: Vec::new(),
                local_size: [48.0, 24.0],
            }),
            "Chip instance",
            Some(page),
            320.0,
        ))
        .unwrap();
    doc.add_page(page);
    doc.add_page(component_page);

    let collection = VariableCollectionId::new();
    let variable = VariableId::new();
    let mode = ModeId::new();
    doc.variables.collections.insert(
        collection,
        VariableCollection {
            id: collection,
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
        variable,
        Variable {
            id: variable,
            collection,
            name: "Surface".into(),
            ty: VariableType::Color,
            values_by_mode: BTreeMap::from([(mode, VarValue::Color { value: Color::WHITE })]),
            scopes: Vec::new(),
            options: Vec::new(),
        },
    );
    doc.scene
        .get_mut(card)
        .unwrap()
        .bindings
        .insert(BoundProp::FillColor { index: 0 }, variable);

    (doc, BTreeMap::from([(asset, photo_bytes)]))
}


/// What a case must produce, in the order the checker reports it. Messages
/// are not part of the contract; codes, severities and places are.
fn summary(findings: &[fanta_format::SourceDiagnostic]) -> Value {
    Value::Array(
        findings
            .iter()
            .map(|finding| {
                let mut entry = serde_json::Map::new();
                entry.insert("code".into(), json!(finding.code));
                entry.insert("severity".into(), json!(finding.severity));
                if let Some(file) = &finding.file {
                    entry.insert("file".into(), json!(file));
                }
                if let Some(line) = finding.line {
                    entry.insert("line".into(), json!(line));
                }
                Value::Object(entry)
            })
            .collect(),
    )
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

/// Spec 0009 A2: every committed case produces exactly its expected findings.
#[test]
fn every_corpus_case_produces_its_expected_findings() {
    let mut cases = 0;
    for entry in fs::read_dir(corpus_dir()).unwrap() {
        let case = entry.unwrap().path();
        if !case.is_dir() {
            continue;
        }
        let expected: Value =
            serde_json::from_str(&fs::read_to_string(case.with_extension("expected.json")).unwrap())
                .unwrap();
        let findings = fanta_format::check_project(&case).unwrap();
        assert_eq!(summary(&findings), expected, "{}: {findings:#?}", case.display());
        cases += 1;
    }
    assert_eq!(cases, CASES.len(), "a case folder is missing or unlisted");
}

/// Spec 0009 A1: the unedited project has nothing to report.
#[test]
fn the_pristine_case_is_clean() {
    assert_eq!(
        fanta_format::check_project(&corpus_dir().join("pristine")).unwrap(),
        Vec::new()
    );
}

/// Spec 0009 R1: the command's exit status and `--json` output.
#[test]
fn the_command_exits_0_clean_1_on_errors_and_2_outside_a_project() {
    // A test may block on the child it spawns.
    #[allow(clippy::disallowed_methods)]
    let run = |dir: &Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_fanta-check"))
            .arg(dir)
            .arg("--json")
            .output()
            .unwrap()
    };
    let clean = run(&corpus_dir().join("pristine"));
    assert_eq!(clean.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<Value>(&clean.stdout).unwrap(),
        json!([])
    );
    // Warnings alone do not fail the run.
    assert_eq!(run(&corpus_dir().join("missing-token")).status.code(), Some(0));
    let conflict = run(&corpus_dir().join("merge-conflict"));
    assert_eq!(conflict.status.code(), Some(1));
    let findings: Value = serde_json::from_slice(&conflict.stdout).unwrap();
    let marker = findings
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "parse.conflict_marker")
        .unwrap();
    assert_eq!(marker["file"], "pages/home/page.css");
    assert_eq!(run(&corpus_dir()).status.code(), Some(2));
}

/// A case: its folder name, the codes it must produce (sorted), and the edit
/// that makes it from the base project.
type Case = (&'static str, &'static [&'static str], fn(&Path));

const CASES: &[Case] = &[
    ("pristine", &[], |_| {}),
    ("deleted-page-svg", &["manifest.file_missing"], |dir| {
        fs::remove_file(dir.join("pages/home/page.svg")).unwrap();
    }),
    ("deleted-records", &["design.unavailable", "manifest.file_missing"], |dir| {
        fs::remove_file(dir.join("pages/home/nodes.json")).unwrap();
    }),
    ("renamed-id", &["id.not_a_node", "record.no_element"], |dir| {
        edit(dir, "pages/home/page.svg", |svg| {
            let id = id_of(&svg, "card");
            svg.replace(&format!("id=\"{id}\""), "id=\"card\"")
        });
    }),
    ("pasted-element", &["id.duplicate"], |dir| {
        edit(dir, "pages/home/page.svg", |svg| {
            let card = svg.lines().find(|line| line.contains("class=\"card\"")).unwrap();
            svg.replace(card, &format!("{card}\n{card}"))
        });
    }),
    ("reformatted", &[], |dir| {
        for name in ["pages/home/nodes.json", "pages/home/page.json", "doc/variables.json", "fanta.json"] {
            edit(dir, name, |json| {
                serde_json::from_str::<Value>(&json).unwrap().to_string()
            });
        }
        edit(dir, "pages/home/page.css", |css| {
            css.replace("{\n  ", "\n{\n\t").replace(";\n  ", ";\n\t").replace(": ", ":")
        });
        edit(dir, "pages/home/page.svg", |svg| {
            svg.lines()
                .map(|line| {
                    let indent = line.len() - line.trim_start().len();
                    line.replace("\" ", &format!("\"\n{}", " ".repeat(indent + 4)))
                })
                .collect::<Vec<_>>()
                .join("\n")
        });
    }),
    ("resaved-by-vector-app", &["edit.not_kept", "id.not_a_node"], |dir| {
        // What an SVG application does on save: its own namespaces and
        // metadata, presentation attributes folded into `style`, attribute
        // order changed, the stylesheet instructions dropped.
        edit(dir, "pages/home/page.svg", |svg| {
            let body = svg.split_once("<svg ").unwrap().1;
            let card = body.lines().find(|line| line.contains("class=\"card\"")).unwrap();
            let id = id_of(body, "card");
            let resaved = format!(
                "    <rect style=\"fill:#ff0000;stroke:none\" height=\"80\" width=\"120\" y=\"0\" x=\"0\" id=\"{id}\" inkscape:label=\"Card\"/>"
            );
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<svg xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" xmlns:sodipodi=\"http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd\" inkscape:version=\"1.3\" sodipodi:docname=\"page.svg\" {}",
                body.replace(card, &resaved).replacen(
                    "  <defs>",
                    "  <sodipodi:namedview id=\"namedview1\" pagecolor=\"#ffffff\"/>\n  <defs>",
                    1
                )
            )
        });
    }),
    ("merge-conflict", &["design.unavailable", "parse.conflict_marker"], |dir| {
        edit(dir, "pages/home/page.css", |css| {
            let ours = "  fill: var(--theme-surface, #FFFFFF);";
            css.replace(
                ours,
                &format!("<<<<<<< HEAD\n{ours}\n=======\n  fill: #FF0000;\n>>>>>>> feature"),
            )
        });
    }),
    ("missing-token", &["ref.missing_token"], |dir| {
        edit(dir, "pages/home/page.css", |css| {
            css.replace("var(--theme-surface,", "var(--theme-missing,")
        });
    }),
    (
        "deleted-component",
        &["record.missing", "record.missing", "ref.missing_component"],
        |dir| fs::remove_dir_all(dir.join("components/chip")).unwrap(),
    ),
    ("missing-asset", &["ref.missing_asset", "ref.missing_asset"], |dir| {
        fs::remove_dir_all(dir.join("assets/images")).unwrap();
    }),
    ("fnx-pristine", &[], |_| {}),
    ("fnx-merge-conflict", &["design.unavailable", "parse.conflict_marker"], |dir| {
        edit(dir, "pages/home/page.fnx", |fnx| {
            let ours = line_named(&fnx, "Card").to_owned();
            let theirs = ours.replace("name=\"Card\"", "name=\"Card (theirs)\"");
            fnx.replace(
                &ours,
                &format!("<<<<<<< HEAD\n{ours}\n=======\n{theirs}\n>>>>>>> feature"),
            )
        });
    }),
    ("fnx-syntax-error", &["design.unavailable", "parse.fnx"], |dir| {
        edit(dir, "pages/home/page.fnx", |fnx| {
            fnx.replace("name=\"Card\"", "name=Card")
        });
    }),
    ("fnx-added-element", &[], |dir| {
        edit(dir, "pages/home/page.fnx", |fnx| {
            let card = line_named(&fnx, "Card");
            let added = without_id(card).replace("name=\"Card\"", "name=\"Added card\"");
            fnx.replace(card, &format!("{card}\n{added}"))
        });
    }),
    (
        "fnx-deleted-component",
        &["design.unavailable"],
        |dir| fs::remove_dir_all(dir.join("components/chip")).unwrap(),
    ),
    ("fnx-missing-asset", &["ref.missing_asset", "ref.missing_asset"], |dir| {
        fs::remove_dir_all(dir.join("assets/images")).unwrap();
    }),
];

/// The line of an FNX source holding the element with this name.
fn line_named<'a>(fnx: &'a str, name: &str) -> &'a str {
    let needle = format!("name=\"{name}\"");
    fnx.lines().find(|line| line.contains(&needle)).unwrap()
}

/// An element line with its `id` attribute taken out, as someone writes a
/// new element.
fn without_id(line: &str) -> String {
    let id = line.split(" id=\"").nth(1).unwrap().split('"').next().unwrap();
    line.replace(&format!(" id=\"{id}\""), "")
}

fn edit(dir: &Path, name: &str, change: impl FnOnce(String) -> String) {
    let path = dir.join(name);
    let before = fs::read_to_string(&path).unwrap();
    let after = change(before.clone());
    assert_ne!(before, after, "{name}: the edit changed nothing");
    fs::write(path, after).unwrap();
}

/// The `id` of the element with this class.
fn id_of(svg: &str, class: &str) -> String {
    let line = svg
        .lines()
        .find(|line| line.contains(&format!("class=\"{class}\"")))
        .unwrap();
    line.split("id=\"").nth(1).unwrap().split('"').next().unwrap().to_owned()
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

/// Rebuild `tests/corpus` from the base project. Node ids are new on every
/// run, so regenerate only to add or change a case, and review the diff.
/// The declared codes guard against blessing a wrong result.
#[test]
#[ignore = "rewrites tests/corpus; run when adding or changing a case"]
fn regenerate_corpus() {
    let (doc, assets) = base_project();
    let web = tempfile::tempdir().unwrap();
    fanta_format::write_web_project_tree(web.path(), &doc, &assets, None, &[]).unwrap();
    let fnx = tempfile::tempdir().unwrap();
    fanta_format::write_project_tree(fnx.path(), &doc, &assets).unwrap();
    let corpus = corpus_dir();
    for (name, codes, change) in CASES {
        let case = corpus.join(name);
        if case.exists() {
            fs::remove_dir_all(&case).unwrap();
        }
        fs::create_dir_all(&case).unwrap();
        // Only what a load reads: the viewer, guide and editor support files
        // are the same in every project and would bury the case.
        let (base, files): (&Path, &[&str]) = if name.starts_with("fnx-") {
            (fnx.path(), &["fanta.json"])
        } else {
            (web.path(), &["fanta.json", "design.css", "tokens.css"])
        };
        for file in files {
            fs::copy(base.join(file), case.join(file)).unwrap();
        }
        for folder in ["doc", "pages", "components", "assets"] {
            copy_tree(&base.join(folder), &case.join(folder));
        }
        change(&case);
        let findings = fanta_format::check_project(&case).unwrap();
        let mut produced: Vec<&str> = findings.iter().map(|finding| finding.code).collect();
        produced.sort_unstable();
        assert_eq!(&produced, codes, "{name}: {findings:#?}");
        let mut expected = serde_json::to_string_pretty(&summary(&findings)).unwrap();
        expected.push('\n');
        fs::write(case.with_extension("expected.json"), expected).unwrap();
    }
}

fn files_in(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// The files of each design folder.
fn files_of(root: &Path, designs: &[&str]) -> Vec<BTreeMap<PathBuf, Vec<u8>>> {
    designs.iter().map(|design| files_in(&root.join(design))).collect()
}

/// Spec 0009 R11, A10 at the format layer: a design with a file that does
/// not parse is left out of the opened document, a save leaves its folder
/// byte-identical, and repairing the file brings the design back. The
/// Components page holds the chip's master, which is left out with it.
#[test]
fn a_design_that_does_not_parse_is_left_out_and_survives_a_save() {
    for (broken, designs, pages_left) in [
        ("pages/home/page.svg", &["pages/home"][..], 1),
        ("pages/home/page.css", &["pages/home"][..], 1),
        ("pages/home/nodes.json", &["pages/home"][..], 1),
        ("pages/home/page.json", &["pages/home"][..], 1),
        ("components/chip/master.svg", &["components/chip"][..], 2),
        ("components/chip/def.json", &["components/chip"][..], 2),
        ("pages/components/page.css", &["pages/components", "components/chip"][..], 1),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("pristine"), &root);
        let original = fs::read_to_string(root.join(broken)).unwrap();
        fs::write(
            root.join(broken),
            format!("<<<<<<< HEAD\n{original}=======\n>>>>>>> theirs\n"),
        )
        .unwrap();
        let hostile = files_of(&root, designs);

        let (doc, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root)
                .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(doc.pages().len(), pages_left, "{broken}");
        let found: Vec<_> = session
            .open_warnings
            .iter()
            .filter(|finding| finding.severity == fanta_format::SourceSeverity::Error)
            .map(|finding| (finding.code, finding.file.as_deref().unwrap_or_default()))
            .collect();
        let expected: Vec<_> = [("parse.conflict_marker", broken)]
            .into_iter()
            .chain(designs.iter().map(|design| (fanta_format::DESIGN_UNAVAILABLE, *design)))
            .collect();
        assert_eq!(found, expected, "{broken}");

        fanta_format::write_web_project_tree(&root, &doc, &assets, None, &session.open_warnings)
            .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(files_of(&root, designs), hostile, "{broken}: the save touched the design");

        fs::write(root.join(broken), original).unwrap();
        let (repaired, _, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(repaired.pages().len(), 2, "{broken}");
        assert!(
            !session
                .open_warnings
                .iter()
                .any(|finding| finding.severity == fanta_format::SourceSeverity::Error),
            "{broken}: {:#?}",
            session.open_warnings
        );
    }
}

/// A new page whose name maps to the unavailable design's folder must not
/// write over it.
#[test]
fn a_save_refuses_to_write_into_an_unavailable_design() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("pristine"), &root);
    fs::write(root.join("pages/home/page.svg"), "<<<<<<< HEAD\n").unwrap();
    let hostile = files_in(&root.join("pages/home"));
    let (mut doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let page = doc
        .scene
        .insert(node(NodeData::Group(GroupNode::default()), "Home", None, 0.0))
        .unwrap();
    doc.add_page(page);
    let error =
        fanta_format::write_web_project_tree(&root, &doc, &assets, None, &session.open_warnings)
            .unwrap_err();
    assert!(error.to_string().contains("could not be loaded"), "{error}");
    assert_eq!(files_in(&root.join("pages/home")), hostile);
}

/// The editor replaces its session after an outside change, and other hosts
/// save with no findings at all. Neither may cost the user the broken design.
#[test]
fn a_save_without_the_load_findings_still_keeps_an_unparsable_design() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("pristine"), &root);
    fs::write(root.join("pages/home/page.svg"), "<<<<<<< HEAD\n").unwrap();
    let hostile = files_in(&root.join("pages/home"));
    let (doc, assets, _) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();

    let reopened = fanta_format::WorkspaceSession::open(&root).unwrap();
    assert!(
        reopened
            .open_warnings
            .iter()
            .any(|finding| finding.code == fanta_format::DESIGN_UNAVAILABLE)
    );
    fanta_format::write_web_project_tree(&root, &doc, &assets, None, &[]).unwrap();
    assert_eq!(files_in(&root.join("pages/home")), hostile);
}

fn storage_of(root: &Path) -> Value {
    let manifest: Value = serde_json::from_slice(&fs::read(root.join("fanta.json")).unwrap()).unwrap();
    manifest.get("storage").cloned().unwrap_or(Value::Null)
}

/// Spec 0015 R11: a save converts a web-storage project to FNX, but a design
/// the load left out keeps its web files and the manifest keeps saying web
/// storage, so they are still read once repaired. The save after the repair
/// converts that design too, and drops the flag. The writer finds the left
/// out design by itself when the caller has no findings.
#[test]
fn a_design_left_out_of_the_conversion_keeps_web_storage_until_it_converts() {
    for with_findings in [true, false] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("pristine"), &root);
        let broken = root.join("pages/home/page.svg");
        let original = fs::read_to_string(&broken).unwrap();
        fs::write(&broken, format!("<<<<<<< HEAD\n{original}=======\n>>>>>>> theirs\n")).unwrap();
        let hostile = files_in(&root.join("pages/home"));
        let (doc, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        let findings = if with_findings { session.open_warnings } else { Vec::new() };
        fanta_format::write_project_tree_with_warnings(&root, &doc, &assets, &findings).unwrap();

        assert_eq!(files_in(&root.join("pages/home")), hostile, "{with_findings}");
        assert!(root.join("pages/components/page.fnx").is_file());
        assert!(root.join("components/chip/master.fnx").is_file());
        for converted in ["pages/components/page.svg", "components/chip/nodes.json", "design.css"] {
            assert!(!root.join(converted).exists(), "{converted} is left");
        }
        assert_eq!(storage_of(&root), "web", "{with_findings}");

        fs::write(&broken, &original).unwrap();
        let (repaired, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(repaired.pages().len(), 2);
        fanta_format::write_project_tree_with_warnings(
            &root,
            &repaired,
            &assets,
            &session.open_warnings,
        )
        .unwrap();
        assert_eq!(web_files_in(&root), Vec::<PathBuf>::new());
        assert_eq!(storage_of(&root), Value::Null);
        assert_eq!(fanta_format::check_project(&root).unwrap(), Vec::new());
    }
}

/// The project-relative files under `root` that only web storage writes.
fn web_files_in(root: &Path) -> Vec<PathBuf> {
    files_in(root)
        .into_keys()
        .filter_map(|path| path.strip_prefix(root).map(Path::to_path_buf).ok())
        .filter(|path| fanta_format::is_web_storage_file(path))
        .collect()
}

/// Move the corpus label to x 200 and make it say "Changed".
fn edit_label(doc: &mut Doc) -> NodeId {
    let label = doc
        .pages()
        .iter()
        .flat_map(|page| doc.scene.descendants_of(*page))
        .find(|id| doc.scene.get(*id).is_some_and(|node| node.name == "Label"))
        .unwrap();
    let node = doc.scene.get_mut(label).unwrap();
    node.transform = Transform2D::translation(200.0, 0.0);
    let NodeData::Text(text) = &mut node.data else {
        panic!("the label is a text node");
    };
    text.content = "Changed".into();
    label
}

/// That `reopened` holds the saved document with its label edit (R11:
/// property-equal; presence state is not saved).
fn assert_saved(reopened: &Doc, saved: &Doc, label: NodeId, context: &str) {
    let node = reopened.scene.get(label).unwrap();
    assert_eq!(node.transform.0.translation.x, 200.0, "{context}");
    let NodeData::Text(text) = &node.data else {
        panic!("the label is a text node");
    };
    assert_eq!(text.content, "Changed", "{context}");
    let persisted = |doc: &Doc| {
        let mut value = serde_json::to_value(doc).unwrap();
        for presence in ["selection", "history", "viewport", "active_page"] {
            value.as_object_mut().unwrap().remove(presence);
        }
        value
    };
    assert_eq!(persisted(reopened), persisted(saved), "{context}");
}

/// Spec 0015 R11: a converting save while the project on disk does not load,
/// here because a merge left conflict markers in a shared file after the
/// project was opened. The writer cannot tell which designs a load would
/// leave out, but every design it writes is in the document: their web files
/// go, and the reopened project shows the edit, not the old SVG's values.
#[test]
fn a_converting_save_keeps_its_edit_when_the_project_on_disk_does_not_load() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("pristine"), &root);
    let (mut doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let label = edit_label(&mut doc);
    let variables = root.join("doc/variables.json");
    let original = fs::read_to_string(&variables).unwrap();
    fs::write(
        &variables,
        format!("<<<<<<< HEAD\n{original}=======\n{{}}\n>>>>>>> theirs\n"),
    )
    .unwrap();
    fanta_format::write_project_tree_with_warnings(&root, &doc, &assets, &session.open_warnings)
        .unwrap();

    assert_eq!(web_files_in(&root), Vec::<PathBuf>::new());
    assert_eq!(storage_of(&root), Value::Null);
    let (reopened, _, _) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_saved(&reopened, &doc, label, "reopened");
}

/// Spec 0015 R11: a converting save while a web file of the design it writes
/// no longer parses. The writer keeps the files it cannot load next to the
/// FNX it writes, and the project stays in web storage. A design with FNX
/// source is read from it alone, so the edit shows whether or not the old
/// file is repaired, and the next save removes the leftovers.
#[test]
fn a_design_with_fnx_source_ignores_web_files_left_beside_it() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("pristine"), &root);
    let (mut doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let label = edit_label(&mut doc);
    let broken = root.join("pages/home/page.svg");
    let original = fs::read_to_string(&broken).unwrap();
    fs::write(
        &broken,
        format!("<<<<<<< HEAD\n{original}=======\n>>>>>>> theirs\n"),
    )
    .unwrap();
    fanta_format::write_project_tree_with_warnings(&root, &doc, &assets, &session.open_warnings)
        .unwrap();
    assert!(root.join("pages/home/page.fnx").is_file());
    assert!(broken.is_file());
    assert_eq!(storage_of(&root), "web");

    for repaired in [false, true] {
        if repaired {
            fs::write(&broken, &original).unwrap();
        }
        let context = format!("repaired: {repaired}");
        let (reopened, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(reopened.pages().len(), 2, "{context}");
        assert!(
            !session
                .open_warnings
                .iter()
                .any(|finding| finding.code == fanta_format::DESIGN_UNAVAILABLE),
            "{context}: {:#?}",
            session.open_warnings
        );
        assert_saved(&reopened, &doc, label, &context);
        if repaired {
            fanta_format::write_project_tree_with_warnings(
                &root,
                &reopened,
                &assets,
                &session.open_warnings,
            )
            .unwrap();
        }
    }
    assert_eq!(web_files_in(&root), Vec::<PathBuf>::new());
    assert_eq!(storage_of(&root), Value::Null);
    let (converted, _, _) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_saved(&converted, &doc, label, "converted");
}

/// Spec 0009 R6: the snapshot store under `.fanta/` is invisible to the
/// check, the loader and the save.
#[test]
fn the_snapshot_store_is_skipped_by_the_check_the_loader_and_the_save() {
    use fanta_format::history::{History, SnapshotReason};
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("pristine"), &root);
    let taken = History::new(&root).record(SnapshotReason::BeforeSave).unwrap();

    assert_eq!(fanta_format::check_project(&root).unwrap(), Vec::new());
    let (doc, assets, session) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    fanta_format::write_web_project_tree(&root, &doc, &assets, None, &[]).unwrap();
    assert_eq!(History::new(&root).list().unwrap(), [taken]);
}

fn sample_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples/auth-wizard")
}

/// Spec 0015 A11 (R15): the FNX sample, whose instances name variant sets,
/// has nothing to report.
#[test]
fn the_fnx_sample_is_clean() {
    assert_eq!(fanta_format::check_project(&sample_dir()).unwrap(), Vec::new());
}

/// Spec 0015 R15: an FNX design that lost its source is reported by the file
/// it lost, and the instance of it on the home page is not a missing
/// component.
#[test]
fn a_deleted_fnx_source_is_the_file_reported_missing() {
    let scratch = tempfile::tempdir().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), scratch.path());
    fs::remove_file(scratch.path().join("components/chip/master.fnx")).unwrap();
    assert_eq!(
        summary(&fanta_format::check_project(scratch.path()).unwrap()),
        json!([
            {"code": "design.unavailable", "file": "components/chip", "severity": "error"},
            {
                "code": "manifest.file_missing",
                "file": "components/chip/master.fnx",
                "severity": "error",
            },
        ])
    );
}

fn node_id_in(line: &str) -> NodeId {
    let id = line.split(" id=\"").nth(1).unwrap().split('"').next().unwrap();
    serde_json::from_value(Value::String(id.to_owned())).unwrap()
}

fn named(doc: &Doc, name: &str) -> Vec<NodeId> {
    doc.scene
        .roots()
        .iter()
        .flat_map(|root| doc.scene.descendants_of(*root))
        .filter(|id| doc.scene.get(*id).is_some_and(|node| node.name == name))
        .collect()
}

/// Spec 0015 A8 (R12): an element added without an id, one removed and two
/// swapped in `page.fnx` survive the load and the next save, in the current
/// layout and in the older one, whose ids are inline and which has no id
/// sidecar.
#[test]
fn elements_added_removed_and_reordered_in_fnx_survive_a_load_and_a_save() {
    let current = tempfile::tempdir().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), current.path());
    let older = tempfile::tempdir().unwrap();
    copy_tree(&sample_dir(), older.path());
    assert!(!older.path().join("pages/auth/page.ids.json").exists());
    // (project, page source, element copied, element removed, siblings swapped)
    for (root, page, copied, removed, [first, second]) in [
        (current.path(), "pages/home/page.fnx", "Card", "Photo", ["Label", "Chip instance"]),
        (older.path(), "pages/auth/page.fnx", "Glow 0", "Slot 0", ["Glow 1", "Glow 2"]),
    ] {
        let source = fs::read_to_string(root.join(page)).unwrap();
        let (copied_line, removed_line) = (line_named(&source, copied), line_named(&source, removed));
        let (first_line, second_line) = (line_named(&source, first), line_named(&source, second));
        let added = without_id(copied_line)
            .replace(&format!("name=\"{copied}\""), "name=\"Added by hand\"");
        let mut edited = Vec::new();
        for line in source.lines() {
            if line == removed_line {
                continue;
            }
            edited.push(match line {
                _ if line == first_line => second_line,
                _ if line == second_line => first_line,
                _ => line,
            });
            if line == copied_line {
                edited.push(&added);
            }
        }
        fs::write(root.join(page), edited.join("\n") + "\n").unwrap();
        let (copied_id, removed_id) = (node_id_in(copied_line), node_id_in(removed_line));
        let (first_id, second_id) = (node_id_in(first_line), node_id_in(second_line));

        let check = |doc: &Doc| -> NodeId {
            let [added] = named(doc, "Added by hand")[..] else {
                panic!("{page}: one added element");
            };
            assert!(!source.contains(&added.0.to_string()), "{page}: the id is new");
            let parent = doc.scene.get(copied_id).unwrap().parent;
            assert_eq!(doc.scene.get(added).unwrap().parent, parent, "{page}");
            assert!(doc.scene.get(removed_id).is_none(), "{page}: {removed} stays removed");
            let siblings = doc.scene.children_of(doc.scene.get(first_id).unwrap().parent);
            let position = |id| siblings.iter().position(|sibling| *sibling == id).unwrap();
            assert!(position(second_id) < position(first_id), "{page}: the swap stays");
            added
        };
        let (doc, assets) = fanta_format::read_project_tree(root)
            .unwrap_or_else(|error| panic!("{page}: {error}"));
        let minted = check(&doc);
        let (opened, _, _) = fanta_format::WorkspaceSession::open_project_document(root)
            .unwrap_or_else(|error| panic!("{page}: {error}"));
        assert_eq!(check(&opened), minted, "{page}: the session load mints the same id");

        fanta_format::write_project_tree(root, &doc, &assets).unwrap();
        // The save may move a page to its name's slug, so count sidecars.
        let sidecars = files_in(&root.join("pages"))
            .into_keys()
            .filter(|path| path.ends_with("page.ids.json"))
            .count();
        assert_eq!(sidecars, doc.pages().len(), "{page}: each page gets its id sidecar");
        let (saved, _) = fanta_format::read_project_tree(root).unwrap();
        assert_eq!(check(&saved), minted, "{page}: the minted id survives the save");
    }
}

/// Spec 0015 A9 (R13), the FNX twin of
/// `a_design_that_does_not_parse_is_left_out_and_survives_a_save`: an FNX
/// design with a file that does not parse, or a source that does not decode,
/// is left out of the opened document, a save through the FNX writer leaves
/// its folder byte-identical, and repairing the file brings the design back.
#[test]
fn an_fnx_design_that_does_not_parse_or_decode_is_left_out_and_survives_a_save() {
    const UNAVAILABLE: &str = fanta_format::DESIGN_UNAVAILABLE;
    let conflict: fn(&str) -> String =
        |original| format!("<<<<<<< HEAD\n{original}=======\n>>>>>>> theirs\n");
    let unquoted: fn(&str) -> String = |original| original.replace("name=\"Card\"", "name=Card");
    let unknown_tag: fn(&str) -> String = |original| original.replacen("<Text ", "<Txet ", 1);
    let bad_value: fn(&str) -> String = |original| {
        let line = line_named(original, "Label");
        original.replace(line, &line.replace("opacity={1.0}", "opacity={\"high\"}"))
    };
    let bad_master_value: fn(&str) -> String = |original| {
        let line = line_named(original, "Chip background");
        original.replace(line, &line.replace("opacity={1.0}", "opacity={\"high\"}"))
    };
    let bad_root_value: fn(&str) -> String =
        |original| original.replacen("opacity={1.0}", "opacity={\"high\"}", 1);
    let retagged_root: fn(&str) -> String =
        |original| original.replacen("<Frame ", "<Rect width={10.0} height={10.0} ", 1);
    let parse_error = ["parse.conflict_marker", UNAVAILABLE];
    // A component whose `def.json` does not parse has no name either, so the
    // page that names it (`component="Chip"`) does not decode and is left
    // out too.
    let nameless = ["parse.conflict_marker", UNAVAILABLE, UNAVAILABLE];
    // The Components page holds the chip's master, which is left out with it.
    let hosting = ["pages/components", "components/chip"];
    for (broken, damage, designs, codes, pages_left, defs_left) in [
        ("pages/home/page.fnx", conflict, &["pages/home"][..], &parse_error[..], 1, 1),
        ("pages/home/page.fnx", unquoted, &["pages/home"][..], &["parse.fnx", UNAVAILABLE][..], 1, 1),
        ("pages/home/page.fnx", unknown_tag, &["pages/home"][..], &[UNAVAILABLE][..], 1, 1),
        ("pages/home/page.fnx", bad_value, &["pages/home"][..], &[UNAVAILABLE][..], 1, 1),
        ("pages/home/page.json", conflict, &["pages/home"][..], &parse_error[..], 1, 1),
        ("components/chip/master.fnx", conflict, &["components/chip"][..], &parse_error[..], 2, 0),
        ("components/chip/master.fnx", bad_master_value, &["components/chip"][..], &[UNAVAILABLE][..], 2, 0),
        ("components/chip/def.json", conflict, &["components/chip", "pages/home"][..], &nameless[..], 1, 0),
        ("pages/components/page.fnx", conflict, &hosting[..], &["parse.conflict_marker", UNAVAILABLE, UNAVAILABLE][..], 1, 0),
        ("pages/components/page.fnx", bad_root_value, &hosting[..], &[UNAVAILABLE, UNAVAILABLE][..], 1, 0),
        ("pages/components/page.fnx", retagged_root, &hosting[..], &[UNAVAILABLE, UNAVAILABLE][..], 1, 0),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("fnx-pristine"), &root);
        let original = fs::read_to_string(root.join(broken)).unwrap();
        let damaged = damage(&original);
        assert_ne!(damaged, original, "{broken}: the damage changed nothing");
        fs::write(root.join(broken), damaged).unwrap();
        let hostile = files_of(&root, designs);

        let (doc, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root)
                .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(doc.pages().len(), pages_left, "{broken}");
        assert_eq!(doc.components.defs.len(), defs_left, "{broken}");
        let errors: Vec<_> = session
            .open_warnings
            .iter()
            .filter(|finding| finding.severity == fanta_format::SourceSeverity::Error)
            .collect();
        assert_eq!(
            errors.iter().map(|finding| finding.code).collect::<Vec<_>>(),
            codes,
            "{broken}: {errors:#?}"
        );
        for design in designs {
            assert!(
                errors.iter().any(|finding| {
                    finding.code == UNAVAILABLE && finding.file.as_deref() == Some(*design)
                }),
                "{broken}: {design}: {errors:#?}"
            );
        }
        // Findings are written into the project: they name files relative to
        // it, never by where this checkout happens to be.
        let location = scratch.path().to_string_lossy().into_owned();
        assert!(
            errors.iter().all(|finding| !finding.message.contains(&location)),
            "{broken}: {errors:#?}"
        );

        fanta_format::write_project_tree_with_warnings(
            &root,
            &doc,
            &assets,
            &session.open_warnings,
        )
        .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(files_of(&root, designs), hostile, "{broken}: the save touched the design");

        fs::write(root.join(broken), original).unwrap();
        let (repaired, _, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(repaired.pages().len(), 2, "{broken}");
        assert_eq!(repaired.components.defs.len(), 1, "{broken}");
        assert!(
            !session
                .open_warnings
                .iter()
                .any(|finding| finding.severity == fanta_format::SourceSeverity::Error),
            "{broken}: {:#?}",
            session.open_warnings
        );
    }
}

/// The FNX twin of `a_save_refuses_to_write_into_an_unavailable_design`.
#[test]
fn an_fnx_save_refuses_to_write_into_an_unavailable_design() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    fs::write(root.join("pages/home/page.fnx"), "<<<<<<< HEAD\n").unwrap();
    let hostile = files_in(&root.join("pages/home"));
    let (mut doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let page = doc
        .scene
        .insert(node(NodeData::Group(GroupNode::default()), "Home", None, 0.0))
        .unwrap();
    doc.add_page(page);
    let error = fanta_format::write_project_tree_with_warnings(
        &root,
        &doc,
        &assets,
        &session.open_warnings,
    )
    .unwrap_err();
    assert!(error.to_string().contains("could not be loaded"), "{error}");
    assert_eq!(files_in(&root.join("pages/home")), hostile);
}

/// The FNX twin of
/// `a_save_without_the_load_findings_still_keeps_an_unparsable_design`.
#[test]
fn an_fnx_save_without_the_load_findings_still_keeps_an_unparsable_design() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    fs::write(root.join("pages/home/page.fnx"), "<<<<<<< HEAD\n").unwrap();
    let hostile = files_in(&root.join("pages/home"));
    let (doc, assets, _) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();

    let reopened = fanta_format::WorkspaceSession::open(&root).unwrap();
    assert!(
        reopened
            .open_warnings
            .iter()
            .any(|finding| finding.code == fanta_format::DESIGN_UNAVAILABLE)
    );
    fanta_format::write_project_tree(&root, &doc, &assets).unwrap();
    assert_eq!(files_in(&root.join("pages/home")), hostile);
}

/// Paste the card's explicit id onto the label in the home page's FNX.
fn give_the_label_the_card_id(root: &Path) {
    edit(root, "pages/home/page.fnx", |fnx| {
        let (card, label) = (line_named(&fnx, "Card"), line_named(&fnx, "Label"));
        let (card_id, label_id) = (node_id_in(card), node_id_in(label));
        fnx.replace(label, &label.replace(&label_id.0.to_string(), &card_id.0.to_string()))
    });
}

/// The decode-failure twins of
/// `an_fnx_save_without_the_load_findings_still_keeps_an_unparsable_design`:
/// a page whose FNX parses but does not decode is left out of the load, and a
/// save without the load's findings keeps it, through either writer.
#[test]
fn a_save_without_the_load_findings_keeps_an_fnx_design_that_does_not_decode() {
    let damages: [(&str, fn(&Path)); 3] = [
        ("a value of the wrong type", |root| {
            edit(root, "pages/home/page.fnx", |fnx| {
                let label = line_named(&fnx, "Label");
                fnx.replace(label, &label.replace("opacity={1.0}", "opacity={\"high\"}"))
            });
        }),
        ("a component nothing defines", |root| {
            fs::remove_dir_all(root.join("components/chip")).unwrap();
        }),
        ("an explicit id on two elements", give_the_label_the_card_id),
    ];
    for (damage, apply) in damages {
        for web_writer in [false, true] {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().canonicalize().unwrap();
            copy_tree(&corpus_dir().join("fnx-pristine"), &root);
            apply(&root);
            let hostile = files_in(&root.join("pages/home"));
            let (doc, assets, session) =
                fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
            assert_eq!(doc.pages().len(), 1, "{damage}");
            assert!(
                session.open_warnings.iter().any(|finding| {
                    finding.code == fanta_format::DESIGN_UNAVAILABLE
                        && finding.file.as_deref() == Some("pages/home")
                }),
                "{damage}: {:#?}",
                session.open_warnings
            );

            let saved = if web_writer {
                fanta_format::write_web_project_tree(&root, &doc, &assets, None, &[]).map(|_| ())
            } else {
                fanta_format::write_project_tree(&root, &doc, &assets).map(|_| ())
            };
            saved.unwrap_or_else(|error| panic!("{damage}: {error}"));
            assert_eq!(files_in(&root.join("pages/home")), hostile, "{damage}");
        }
    }
}

/// A repeated explicit id fails the FNX load, so a session that only indexes
/// the project also carries the finding that keeps the page.
#[test]
fn a_session_reports_an_fnx_page_that_repeats_an_explicit_id() {
    let scratch = tempfile::tempdir().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), scratch.path());
    give_the_label_the_card_id(scratch.path());
    let session = fanta_format::WorkspaceSession::open(scratch.path()).unwrap();
    let found: Vec<_> = session
        .open_warnings
        .iter()
        .map(|finding| (finding.code, finding.file.as_deref().unwrap_or_default()))
        .collect();
    assert_eq!(
        found,
        [
            ("id.duplicate", "pages/home/page.fnx"),
            (fanta_format::DESIGN_UNAVAILABLE, "pages/home"),
        ]
    );
}

/// `report.json` is part of the project: a design left out because its source
/// does not decode is reported by its project-relative file, not by where
/// this checkout happens to be.
#[test]
fn a_report_names_a_design_that_does_not_decode_by_its_project_path() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    fs::remove_dir_all(root.join("components/chip")).unwrap();
    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    fanta_format::write_web_project_tree(&root, &doc, &assets, None, &session.open_warnings)
        .unwrap();
    let report = fs::read_to_string(root.join("report.json")).unwrap();
    assert!(report.contains("pages/home/page.fnx: parse error: unknown component"), "{report}");
    assert!(!report.contains(&*scratch.path().to_string_lossy()), "{report}");
}

/// Spec 0015 A9 (R13, R15): the check loads the project as the editor does.
/// A component whose FNX does not decode is `design.unavailable`, its
/// instance is not a missing component, and the rest is still checked: the
/// photo on the home page paints an asset whose file is gone.
#[test]
fn the_check_reports_a_design_that_does_not_decode_and_checks_the_rest() {
    let scratch = tempfile::tempdir().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), scratch.path());
    edit(scratch.path(), "components/chip/master.fnx", |fnx| {
        let background = line_named(&fnx, "Chip background");
        fnx.replace(background, &background.replace("opacity={1.0}", "opacity={\"high\"}"))
    });
    fs::remove_dir_all(scratch.path().join("assets/images")).unwrap();
    let findings = fanta_format::check_project(scratch.path()).unwrap();
    assert_eq!(
        summary(&findings),
        json!([
            {"code": "ref.missing_asset", "file": "assets/index.json", "line": 4, "severity": "error"},
            {"code": "design.unavailable", "file": "components/chip", "severity": "error"},
            {"code": "ref.missing_asset", "file": "pages/home/page.fnx", "line": 11, "severity": "error"},
        ]),
        "{findings:#?}"
    );
    let location = scratch.path().to_string_lossy().into_owned();
    assert!(
        findings.iter().all(|finding| !finding.message.contains(&location)),
        "{findings:#?}"
    );
}

/// The FNX twin of
/// `the_snapshot_store_is_skipped_by_the_check_the_loader_and_the_save`.
#[test]
fn the_snapshot_store_is_skipped_by_the_check_the_loader_and_the_fnx_save() {
    use fanta_format::history::{History, SnapshotReason};
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let taken = History::new(&root).record(SnapshotReason::BeforeSave).unwrap();

    assert_eq!(fanta_format::check_project(&root).unwrap(), Vec::new());
    let (doc, assets, session) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    fanta_format::write_project_tree(&root, &doc, &assets).unwrap();
    assert_eq!(History::new(&root).list().unwrap(), [taken]);
}

/// Add `element` as the last child of the home page in `page.fnx`.
fn add_to_home(root: &Path, element: &str) {
    edit(root, "pages/home/page.fnx", |fnx| {
        fnx.replacen(
            "\n    </Frame>\n",
            &format!("\n      {element}\n    </Frame>\n"),
            1,
        )
    });
}

fn bitmaps(doc: &Doc) -> Vec<(NodeId, fanta_doc::BitmapNode)> {
    doc.scene
        .roots()
        .iter()
        .flat_map(|root| doc.scene.descendants_of(*root))
        .filter_map(|id| match &doc.scene.get(id)?.data {
            NodeData::Bitmap(bitmap) => Some((id, bitmap.clone())),
            _ => None,
        })
        .collect()
}

/// Spec 0015 A1 (R1, R2, R4): an image typed into `page.fnx` with the path
/// of a file in the project loads with that file's bytes and the node's size
/// as its pixel size, gives the check nothing to report, and keeps its path
/// through a save, which leaves the file as it is and copies nothing into
/// `assets/`. The web writer, which every save uses until spec 0015 T6,
/// keeps the path too. The link's id is not the id the same bytes get in
/// the store, and the next load gives it again.
#[test]
fn an_image_linked_by_its_path_loads_and_keeps_its_path_through_a_save() {
    let photo = b"\x89PNG\r\n\x1a\nlinked photo".to_vec();
    for web in [false, true] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("fnx-pristine"), &root);
        let (pristine, _) = fanta_format::read_project_tree(&root).unwrap();
        fs::create_dir_all(root.join("images")).unwrap();
        fs::write(root.join("images/photo.png"), &photo).unwrap();
        add_to_home(
            &root,
            r#"<Image asset="images/photo.png" x={0} y={0} width={64} height={48} />"#,
        );
        let stored = files_in(&root.join("assets"));

        let (doc, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(session.open_warnings, Vec::new());
        assert_eq!(fanta_format::check_project(&root).unwrap(), Vec::new());
        assert_eq!(doc.scene.len(), pristine.scene.len() + 1);
        let [(_, image)] = &bitmaps(&doc)[..] else {
            panic!("one image");
        };
        let asset = image.asset;
        assert_ne!(asset, fanta_format::asset_id_for_bytes(&photo));
        assert_eq!(image.natural_size, [64, 48]);
        assert_eq!(assets.get(&asset), Some(&photo));
        assert_eq!(
            doc.asset_library[&asset].path.as_deref(),
            Some("images/photo.png")
        );

        if web {
            fanta_format::write_web_project_tree(
                &root,
                &doc,
                &assets,
                None,
                &session.open_warnings,
            )
            .unwrap();
            let records = fs::read_to_string(root.join("pages/home/nodes.json")).unwrap();
            assert!(
                records.contains(r#""asset": "images/photo.png""#),
                "{records}"
            );
            let svg = fs::read_to_string(root.join("pages/home/page.svg")).unwrap();
            assert!(svg.contains(r#"href="images/photo.png""#), "{svg}");
        } else {
            fanta_format::write_project_tree_with_warnings(
                &root,
                &doc,
                &assets,
                &session.open_warnings,
            )
            .unwrap();
            let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
            assert!(source.contains(r#"asset="images/photo.png""#), "{source}");
        }
        assert_eq!(fs::read(root.join("images/photo.png")).unwrap(), photo);
        assert_eq!(files_in(&root.join("assets")), stored, "web: {web}");

        let (reopened, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        assert_eq!(session.open_warnings, Vec::new(), "web: {web}");
        assert_eq!(
            fanta_format::check_project(&root).unwrap(),
            Vec::new(),
            "web: {web}"
        );
        let [(_, image)] = &bitmaps(&reopened)[..] else {
            panic!("one image");
        };
        assert_eq!(image.asset, asset);
        assert_eq!(assets.get(&asset), Some(&photo));
    }
}

/// Spec 0015 R2: a linked file stays where it is even inside `assets/`, where
/// a file named by an asset id that the save does not write is pruned. The
/// store's index does not speak for it, before the save or after.
#[test]
fn a_file_linked_inside_the_asset_store_survives_a_save() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let photo = b"\x89PNG\r\n\x1a\nlinked from the store".to_vec();
    let file = format!(
        "assets/images/{}.png",
        fanta_format::asset_id_for_bytes(&photo)
    );
    fs::write(root.join(&file), &photo).unwrap();
    add_to_home(
        &root,
        &format!(r#"<Image asset="{file}" x={{0}} y={{0}} width={{64}} height={{48}} />"#),
    );
    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    fanta_format::write_project_tree(&root, &doc, &assets).unwrap();
    assert_eq!(fs::read(root.join(&file)).unwrap(), photo);
    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    assert!(source.contains(&format!("asset=\"{file}\"")), "{source}");
    let (_, _, session) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    fanta_format::read_project_tree(&root).unwrap();
}

/// Spec 0015 A2 (R3): an `asset` that climbs out of the project, an absolute
/// path, a URL and a symlink out of the project are each a finding on their
/// node. None is read, the project opens, and a save keeps what was written.
#[test]
fn asset_paths_that_leave_the_project_are_refused_and_never_read() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    let root = base.join("project");
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let secret = b"\x89PNG\r\n\x1a\noutside the project".to_vec();
    fs::write(base.join("outside.png"), &secret).unwrap();
    let mut links = vec![
        ("Up", "../outside.png"),
        ("Absolute", "/etc/hostname"),
        ("Url", "https://example.com/photo.png"),
    ];
    #[cfg(unix)]
    {
        fs::create_dir_all(base.join("elsewhere")).unwrap();
        fs::write(base.join("elsewhere/photo.png"), &secret).unwrap();
        std::os::unix::fs::symlink(base.join("elsewhere"), root.join("escape")).unwrap();
        links.push(("Escape", "escape/photo.png"));
    }
    for (name, path) in &links {
        add_to_home(
            &root,
            &format!(
                r#"<Image asset="{path}" name="{name}" x={{0}} y={{0}} width={{64}} height={{48}} />"#
            ),
        );
    }

    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert!(
        !assets.values().any(|bytes| *bytes == secret),
        "a refused path is never read"
    );
    for (name, path) in &links {
        let [id] = named(&doc, name)[..] else {
            panic!("{name}: one image");
        };
        let display = id.to_string();
        let findings: Vec<_> = session
            .open_warnings
            .iter()
            .filter(|finding| finding.node_id.as_deref() == Some(display.as_str()))
            .collect();
        assert_eq!(
            findings
                .iter()
                .map(|finding| finding.code)
                .collect::<Vec<_>>(),
            ["ref.asset_outside_project"],
            "{name}: {findings:#?}"
        );
        assert!(findings[0].message.contains(path), "{name}: {findings:#?}");
    }
    assert_eq!(
        session.open_warnings.len(),
        links.len(),
        "{:#?}",
        session.open_warnings
    );
    let checked = fanta_format::check_project(&root).unwrap();
    assert!(
        checked
            .iter()
            .all(|finding| finding.code == "ref.asset_outside_project"),
        "{checked:#?}"
    );
    assert_eq!(checked.len(), links.len());

    let stored = files_in(&root.join("assets"));
    fanta_format::write_project_tree_with_warnings(
        &root,
        &doc,
        &assets,
        &session.open_warnings,
    )
    .unwrap();
    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    for (_, path) in &links {
        assert!(
            source.contains(&format!("asset=\"{path}\"")),
            "{path}: {source}"
        );
    }
    assert_eq!(files_in(&root.join("assets")), stored);
    assert_eq!(fs::read(base.join("outside.png")).unwrap(), secret);
}

/// Spec 0015 R3: a project from someone else can hold `.env` or `.git/config`
/// beside its designs, and an `asset` may name them. They are not images,
/// video or sound, so their bytes are never loaded, which keeps them out of
/// every save, copy and export; each is a finding on its node, and a save
/// keeps the link as written. A linked file must be media by its extension
/// and by its content: Windows PowerShell writes `.env` as UTF-16 with a byte
/// order mark, whose first bytes are those of an MP3 frame. An image in a
/// dot-folder loads like any other linked image.
#[test]
fn linked_files_that_are_not_media_are_never_loaded() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let wide: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(
            "API_KEY=never loaded\r\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        )
        .collect();
    let planted: [(&str, &[u8]); 3] = [
        (".env", &wide),
        (".env.example", b"API_KEY=never loaded\n"),
        (
            ".git/config",
            b"[remote \"origin\"]\n\turl = https://token@example.invalid/repo.git\n",
        ),
    ];
    let links = [
        (
            "Env",
            r#"<Image asset=".env" name="Env" x={0} y={0} width={64} height={48} />"#,
            ".env",
        ),
        (
            "Sound",
            r#"<Audio asset=".env" name="Sound" x={0} y={0} width={64} height={16} time_range_us={[0, 1000000]} />"#,
            ".env",
        ),
        (
            "Example",
            r#"<Image asset=".env.example" name="Example" x={0} y={0} width={64} height={48} />"#,
            ".env.example",
        ),
        (
            "Git",
            r#"<Image asset=".git/config" name="Git" x={0} y={0} width={64} height={48} />"#,
            ".git/config",
        ),
    ];
    let photo = b"\x89PNG\r\n\x1a\nin a dot-folder".to_vec();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::create_dir_all(root.join(".hidden")).unwrap();
    fs::write(root.join(".hidden/photo.png"), &photo).unwrap();
    for (path, bytes) in planted {
        fs::write(root.join(path), bytes).unwrap();
    }
    for (_, element, _) in links {
        add_to_home(&root, element);
    }
    add_to_home(
        &root,
        r#"<Image asset=".hidden/photo.png" name="Hidden" x={0} y={0} width={64} height={48} />"#,
    );

    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    for (path, bytes) in planted {
        assert!(
            !assets.values().any(|loaded| loaded == bytes),
            "{path} is loaded as an asset"
        );
    }
    for (name, _, path) in links {
        let [id] = named(&doc, name)[..] else {
            panic!("{name}: one node");
        };
        let display = id.to_string();
        let findings: Vec<_> = session
            .open_warnings
            .iter()
            .filter(|finding| finding.node_id.as_deref() == Some(display.as_str()))
            .map(|finding| (finding.code, finding.file.as_deref()))
            .collect();
        assert_eq!(findings, [("asset.damaged", Some(path))], "{name}");
    }
    let [hidden] = named(&doc, "Hidden")[..] else {
        panic!("one image in a dot-folder");
    };
    let Some(NodeData::Bitmap(image)) = doc.scene.get(hidden).map(|node| &node.data) else {
        panic!("the dot-folder image is an image");
    };
    assert_eq!(assets.get(&image.asset), Some(&photo));
    assert_eq!(
        session.open_warnings.len(),
        links.len(),
        "{:#?}",
        session.open_warnings
    );

    let stored = files_in(&root.join("assets"));
    fanta_format::write_project_tree_with_warnings(&root, &doc, &assets, &session.open_warnings)
        .unwrap();
    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    for (_, _, path) in links {
        assert!(
            source.contains(&format!("asset=\"{path}\"")),
            "{path}: {source}"
        );
    }
    for (path, bytes) in planted {
        assert_eq!(fs::read(root.join(path)).unwrap(), bytes);
    }
    assert!(source.contains("asset=\".hidden/photo.png\""), "{source}");
    assert_eq!(files_in(&root.join("assets")), stored);

    // Save As and the web export store an absent linked image in their own
    // `assets/`; no other linked file reaches them.
    let copies = tempfile::tempdir().unwrap();
    let saved_as = copies.path().join("saved-as");
    let web = copies.path().join("web");
    fanta_format::write_project_tree_with_warnings(
        &saved_as,
        &doc,
        &assets,
        &session.open_warnings,
    )
    .unwrap();
    fanta_format::write_web_project_tree(&web, &doc, &assets, None, &session.open_warnings)
        .unwrap();
    for copy in [&saved_as, &web] {
        let written = files_in(copy);
        for (file, bytes) in &written {
            for (path, content) in planted {
                assert!(
                    !bytes.windows(content.len()).any(|window| window == content),
                    "{} holds {path}",
                    file.display()
                );
            }
        }
        assert!(
            written.iter().any(
                |(file, bytes)| file.starts_with(copy.join("assets/images")) && *bytes == photo
            ),
            "{} lacks the dot-folder image",
            copy.display()
        );
    }
}

/// Spec 0015 A3 (R5, R6): a hash-named file the index does not list loads
/// with a warning, and the next save lists it. A listed file whose bytes
/// changed, one deleted and one truncated are each a finding that names the
/// file and the node that paints it; the project opens, and a save, even one
/// given none of the load's findings, leaves those files as they were.
#[test]
fn asset_store_problems_are_findings_and_a_save_leaves_the_files_alone() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let extra = b"\x89PNG\r\n\x1a\nnot in the index".to_vec();
    let id = fanta_format::asset_id_for_bytes(&extra);
    let file = format!("assets/images/{id}.png");
    fs::write(root.join(&file), &extra).unwrap();
    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let unindexed = json!([{"code": "asset.unindexed", "file": file, "severity": "warning"}]);
    assert_eq!(summary(&session.open_warnings), unindexed);
    assert_eq!(
        summary(&fanta_format::check_project(&root).unwrap()),
        unindexed
    );
    assert_eq!(assets.get(&id), Some(&extra));
    fanta_format::write_project_tree(&root, &doc, &assets).unwrap();
    let index: Value =
        serde_json::from_slice(&fs::read(root.join("assets/index.json")).unwrap()).unwrap();
    assert!(index["assets"].get(id.to_string()).is_some(), "{index}");
    let (_, _, session) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());

    let changed: fn(&mut Vec<u8>) = |bytes| bytes[12] ^= 1;
    let truncated: fn(&mut Vec<u8>) = |bytes| bytes.truncate(8);
    for (case, damage) in [
        ("changed", Some(changed)),
        ("deleted", None),
        ("truncated", Some(truncated)),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("fnx-pristine"), &root);
        let images: Vec<PathBuf> = files_in(&root.join("assets/images")).into_keys().collect();
        let [photo] = &images[..] else {
            panic!("the pristine project holds one image");
        };
        let photo = photo
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let (code, file) = match damage {
            Some(damage) => {
                let mut bytes = fs::read(root.join(&photo)).unwrap();
                damage(&mut bytes);
                fs::write(root.join(&photo), bytes).unwrap();
                ("asset.damaged", photo.as_str())
            }
            None => {
                fs::remove_file(root.join(&photo)).unwrap();
                ("ref.missing_asset", "assets/index.json")
            }
        };
        let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
        let painter = node_id_in(line_named(&source, "Photo")).to_string();
        let left = files_in(&root.join("assets"));

        let (doc, assets, session) = fanta_format::WorkspaceSession::open_project_document(&root)
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        let found: Vec<_> = session
            .open_warnings
            .iter()
            .map(|finding| {
                (
                    finding.code,
                    finding.file.as_deref(),
                    finding.node_id.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [(code, Some(file), Some(painter.as_str()))],
            "{case}"
        );
        assert!(
            session.open_warnings[0].message.contains("\"Photo\""),
            "{case}"
        );
        assert!(assets.is_empty(), "{case}: damaged bytes are not loaded");

        fanta_format::write_project_tree(&root, &doc, &assets).unwrap();
        let saved = files_in(&root.join("assets"));
        let files = |all: &BTreeMap<PathBuf, Vec<u8>>| {
            all.iter()
                .filter(|(path, _)| !path.ends_with("index.json"))
                .map(|(path, bytes)| (path.clone(), bytes.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            files(&saved),
            files(&left),
            "{case}: the save left the files as they were"
        );
        if damage.is_some() {
            assert_eq!(saved, left, "{case}: the save kept the index record");
            let (_, _, session) =
                fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
            assert_eq!(
                session
                    .open_warnings
                    .iter()
                    .map(|finding| finding.code)
                    .collect::<Vec<_>>(),
                ["asset.damaged"],
                "{case}: the next load still finds the file damaged"
            );
        }
    }

    // Repaired between the load and the save, as the repair skill tells an
    // agent to do while a host keeps the project open: the load's finding
    // keeps the file and its record, and the next load verifies it.
    for (case, damage) in [("changed", changed), ("truncated", truncated)] {
        for web in [false, true] {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().canonicalize().unwrap();
            copy_tree(&corpus_dir().join("fnx-pristine"), &root);
            let images: Vec<PathBuf> = files_in(&root.join("assets/images")).into_keys().collect();
            let [photo] = &images[..] else {
                panic!("the pristine project holds one image");
            };
            let original = fs::read(photo).unwrap();
            let mut bytes = original.clone();
            damage(&mut bytes);
            fs::write(photo, bytes).unwrap();
            let (doc, assets, session) =
                fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
            assert_eq!(
                summary(&session.open_warnings)[0]["code"],
                "asset.damaged",
                "{case}"
            );
            fs::write(photo, &original).unwrap();
            if web {
                fanta_format::write_web_project_tree(
                    &root,
                    &doc,
                    &assets,
                    None,
                    &session.open_warnings,
                )
                .unwrap();
            } else {
                fanta_format::write_project_tree_with_warnings(
                    &root,
                    &doc,
                    &assets,
                    &session.open_warnings,
                )
                .unwrap();
            }
            assert_eq!(
                fs::read(photo).unwrap(),
                original,
                "{case}, web: {web}: the save kept the repaired file"
            );
            let (_, assets, session) =
                fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
            assert_eq!(session.open_warnings, Vec::new(), "{case}, web: {web}");
            assert_eq!(
                assets.into_values().collect::<Vec<_>>(),
                [original],
                "{case}, web: {web}: the next load verifies it"
            );
        }
    }
}

/// Spec 0015 R3 for the asset store: a stored file that is a symlink out of
/// the project is never read. It is an `asset.damaged` finding on the node
/// that paints it, a load without a findings sink fails on it, and a save
/// leaves the link and its index record as they are, copying nothing in.
#[cfg(unix)]
#[test]
fn a_store_file_that_links_out_of_the_project_is_never_read() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    let root = base.join("project");
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let images: Vec<PathBuf> = files_in(&root.join("assets/images")).into_keys().collect();
    let [photo] = &images[..] else {
        panic!("the pristine project holds one image");
    };
    let outside = base.join("photo.png");
    fs::rename(photo, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, photo).unwrap();
    let file = photo
        .strip_prefix(&root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    let painter = node_id_in(line_named(&source, "Photo")).to_string();
    let index = fs::read(root.join("assets/index.json")).unwrap();

    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    let found: Vec<_> = session
        .open_warnings
        .iter()
        .map(|finding| {
            (
                finding.code,
                finding.file.as_deref(),
                finding.node_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [("asset.damaged", Some(file.as_str()), Some(painter.as_str()))]
    );
    assert!(assets.is_empty(), "the file it links to is not read");
    assert!(fanta_format::read_project_tree(&root).is_err());

    fanta_format::write_project_tree_with_warnings(&root, &doc, &assets, &session.open_warnings)
        .unwrap();
    assert!(
        fs::symlink_metadata(photo)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the save kept the link"
    );
    assert_eq!(fs::read(root.join("assets/index.json")).unwrap(), index);
    assert_eq!(
        files_in(&root.join("assets/images"))
            .into_keys()
            .collect::<Vec<_>>(),
        images
    );
}

/// Spec 0015 R2: a linked file's id comes from its path and its bytes. Two
/// links to equal bytes each keep their own path through a save, and a link
/// to a copy of a stored asset neither takes that asset over nor removes its
/// file, so an element that paints the stored asset keeps it.
#[test]
fn links_to_equal_bytes_keep_their_paths_and_the_stored_asset_its_file() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let images: Vec<PathBuf> = files_in(&root.join("assets/images")).into_keys().collect();
    let [stored] = &images[..] else {
        panic!("the pristine project holds one image");
    };
    let bytes = fs::read(stored).unwrap();
    let links = [
        ("Left", "images/left.png"),
        ("Right", "images/right.png"),
        ("Copy", "images/copy.png"),
    ];
    fs::create_dir_all(root.join("images")).unwrap();
    for (name, path) in links {
        fs::write(root.join(path), &bytes).unwrap();
        add_to_home(
            &root,
            &format!(
                r#"<Image asset="{path}" name="{name}" x={{0}} y={{0}} width={{64}} height={{48}} />"#
            ),
        );
    }
    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    let photo = line_named(&source, "Photo").to_owned();
    let store = files_in(&root.join("assets"));

    let (doc, assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    let ids: Vec<AssetId> = links
        .iter()
        .map(|(name, _)| {
            let [node] = named(&doc, name)[..] else {
                panic!("{name}: one image");
            };
            match &doc.scene.get(node).unwrap().data {
                NodeData::Bitmap(bitmap) => bitmap.asset,
                other => panic!("{name}: {other:?}"),
            }
        })
        .collect();
    assert!(
        ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2],
        "{ids:?}"
    );
    assert!(!ids.contains(&fanta_format::asset_id_for_bytes(&bytes)));
    fanta_format::write_project_tree_with_warnings(
        &root,
        &doc,
        &assets,
        &session.open_warnings,
    )
    .unwrap();

    let source = fs::read_to_string(root.join("pages/home/page.fnx")).unwrap();
    for (name, path) in links {
        assert!(
            line_named(&source, name).contains(&format!("asset=\"{path}\"")),
            "{name}: {source}"
        );
    }
    // Its size is in the stylesheet now.
    let photo = photo.replace(" height={40.0}", "").replace(" width={40.0}", "");
    assert_eq!(line_named(&source, "Photo"), photo);
    assert_eq!(files_in(&root.join("assets")), store);
    let (_, _, session) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    assert_eq!(session.open_warnings, Vec::new());
    assert_eq!(fanta_format::check_project(&root).unwrap(), Vec::new());
}

/// Spec 0015 R2 and R6 for a save into another folder (Save As, a new
/// project, an import, a format export): a linked image the folder does not
/// hold is stored in its `assets/` and named by id, so the copy opens with
/// the image. A linked file that is not media is not copied.
#[test]
fn a_copy_of_a_project_stores_the_linked_images_it_lacks() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap().join("original");
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let photo = b"\x89PNG\r\n\x1a\nlinked photo".to_vec();
    fs::create_dir_all(root.join("images")).unwrap();
    fs::write(root.join("images/photo.png"), &photo).unwrap();
    fs::write(root.join("notes.txt"), b"not an image").unwrap();
    add_to_home(
        &root,
        r#"<Image asset="images/photo.png" name="Linked" x={0} y={0} width={64} height={48} />"#,
    );
    add_to_home(
        &root,
        r#"<Image asset="notes.txt" name="Notes" x={0} y={0} width={64} height={48} />"#,
    );
    let original = files_in(&root);
    let (doc, assets, _) = fanta_format::WorkspaceSession::open_project_document(&root).unwrap();

    let copy = scratch.path().canonicalize().unwrap().join("copy");
    fanta_format::scaffold_project_tree(&copy).unwrap();
    fanta_format::write_project_tree(&copy, &doc, &assets).unwrap();
    assert_eq!(files_in(&root), original, "the original is untouched");
    assert!(!copy.join("images").exists());
    assert!(!copy.join("notes.txt").exists());

    let (copied, copied_assets, session) =
        fanta_format::WorkspaceSession::open_project_document(&copy).unwrap();
    let [linked] = named(&copied, "Linked")[..] else {
        panic!("one linked image");
    };
    let NodeData::Bitmap(bitmap) = &copied.scene.get(linked).unwrap().data else {
        panic!("an image");
    };
    assert_eq!(copied_assets.get(&bitmap.asset), Some(&photo));
    assert_eq!(copied.asset_library[&bitmap.asset].path, None);
    let [notes] = named(&copied, "Notes")[..] else {
        panic!("one notes image");
    };
    let found: Vec<_> = session
        .open_warnings
        .iter()
        .map(|finding| {
            (
                finding.code,
                finding.file.as_deref(),
                finding.node_id.clone(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [(
            "ref.missing_asset",
            Some("notes.txt"),
            Some(notes.to_string())
        )]
    );
}

/// Spec 0015 R1 in the editor's incremental reload: a changed page that
/// links media by path, or holds an element without a name, asks for the
/// full reader, which resolves both, instead of failing the reload.
#[test]
fn an_incremental_reload_leaves_links_and_unnamed_elements_to_the_full_reader() {
    let pristine =
        fs::read_to_string(corpus_dir().join("fnx-pristine/pages/home/page.fnx")).unwrap();
    let unnamed = without_id(line_named(&pristine, "Photo")).replace(" name=\"Photo\"", "");
    for element in [
        r#"<Image asset="images/photo.png" name="Linked" x={0} y={0} width={64} height={48} />"#,
        unnamed.trim(),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("fnx-pristine"), &root);
        fs::create_dir_all(root.join("images")).unwrap();
        fs::write(root.join("images/photo.png"), b"\x89PNG\r\n\x1a\nlinked").unwrap();
        add_to_home(&root, element);
        let (doc, _, session) =
            fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
        let baseline = session.disk_snapshot();
        edit(&root, "pages/home/page.fnx", |fnx| {
            fnx.replace("name=\"Photo\"", "name=\"Renamed photo\"")
        });

        let mut reopened = fanta_format::WorkspaceSession::open(&root).unwrap();
        let report = reopened.reconcile_from_disk_snapshot(&baseline).unwrap();
        assert!(!report.requires_full_reload, "{element}");
        let (applied, _) = reopened
            .apply_report_to_owned_doc(doc, &report)
            .unwrap_or_else(|error| panic!("{element}: {error}"));
        assert_eq!(
            applied,
            fanta_format::IncrementalDocApply::RequiresFullReload,
            "{element}"
        );
        fanta_format::WorkspaceSession::open_project_document(&root).unwrap();
    }
}

/// Spec 0015 R6 for source edits: validating a page edit does not refuse it
/// for a damaged file in the store, and reports that file and a link to a
/// file the project lacks, which the open would report too.
#[test]
fn source_edit_validation_reports_asset_problems_instead_of_refusing() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), &root);
    let images: Vec<PathBuf> = files_in(&root.join("assets/images")).into_keys().collect();
    let [photo] = &images[..] else {
        panic!("the pristine project holds one image");
    };
    let mut bytes = fs::read(photo).unwrap();
    bytes[12] ^= 1;
    fs::write(photo, bytes).unwrap();
    let page = root.join("pages/home/page.fnx");
    let source = fs::read_to_string(&page).unwrap().replacen(
        "\n    </Frame>\n",
        "\n      <Image asset=\"images/typo.png\" name=\"Typo\" x={0} y={0} width={64} height={48} />\n    </Frame>\n",
        1,
    );

    let (edit, diagnostics) =
        fanta_format::apply_project_source_edit_with_diagnostics(&root, &page, &source)
            .expect("a damaged store file does not refuse a page edit");
    assert_eq!(fs::read_to_string(&page).unwrap(), source);
    let [typo] = named(&edit.document, "Typo")[..] else {
        panic!("one linked image");
    };
    let mut codes: Vec<_> = diagnostics
        .iter()
        .map(|finding| (finding.code, finding.node_id.clone()))
        .collect();
    codes.sort();
    let painter = node_id_in(line_named(&source, "Photo")).to_string();
    assert_eq!(
        codes,
        [
            ("asset.damaged", Some(painter)),
            ("ref.missing_asset", Some(typo.to_string())),
        ],
        "{diagnostics:#?}"
    );

    let metadata = root.join("doc/metadata.json");
    let json = fs::read_to_string(&metadata).unwrap();
    let (_, diagnostics) =
        fanta_format::validate_project_json_edit_with_diagnostics(&root, &metadata, &json)
            .expect("a damaged store file does not refuse a JSON edit");
    assert!(
        diagnostics
            .iter()
            .any(|finding| finding.code == "asset.damaged"),
        "{diagnostics:#?}"
    );
}
