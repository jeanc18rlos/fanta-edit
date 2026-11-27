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
    assert_eq!(findings[0]["code"], "parse.conflict_marker");
    assert_eq!(findings[0]["file"], "pages/home/page.css");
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
    ("deleted-records", &["manifest.file_missing"], |dir| {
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
    ("merge-conflict", &["parse.conflict_marker"], |dir| {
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
    ("missing-asset", &["ref.missing_asset"], |dir| {
        fs::remove_dir_all(dir.join("assets/images")).unwrap();
    }),
    ("fnx-pristine", &[], |_| {}),
    ("fnx-merge-conflict", &["parse.conflict_marker"], |dir| {
        edit(dir, "pages/home/page.fnx", |fnx| {
            let ours = line_named(&fnx, "Card").to_owned();
            let theirs = ours.replace("name=\"Card\"", "name=\"Card (theirs)\"");
            fnx.replace(
                &ours,
                &format!("<<<<<<< HEAD\n{ours}\n=======\n{theirs}\n>>>>>>> feature"),
            )
        });
    }),
    ("fnx-syntax-error", &["parse.fnx"], |dir| {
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
        &["load.failed"],
        |dir| fs::remove_dir_all(dir.join("components/chip")).unwrap(),
    ),
    ("fnx-missing-asset", &["ref.missing_asset"], |dir| {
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
    fanta_format::write_legacy_project_tree(fnx.path(), &doc, &assets).unwrap();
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

/// Spec 0009 R11, A10 at the format layer: a design with a file that does
/// not parse is left out of the opened document, a save leaves its folder
/// byte-identical, and repairing the file brings the design back.
#[test]
fn a_design_that_does_not_parse_is_left_out_and_survives_a_save() {
    for (broken, design, pages_left) in [
        ("pages/home/page.svg", "pages/home", 1),
        ("pages/home/page.css", "pages/home", 1),
        ("pages/home/nodes.json", "pages/home", 1),
        ("pages/home/page.json", "pages/home", 1),
        ("components/chip/master.svg", "components/chip", 2),
        ("components/chip/def.json", "components/chip", 2),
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
        let hostile = files_in(&root.join(design));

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
        assert_eq!(
            found,
            [
                ("parse.conflict_marker", broken),
                (fanta_format::DESIGN_UNAVAILABLE, design)
            ],
            "{broken}"
        );

        fanta_format::write_web_project_tree(&root, &doc, &assets, None, &session.open_warnings)
            .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(files_in(&root.join(design)), hostile, "{broken}: the save touched the design");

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
/// it lost.
#[test]
fn a_deleted_fnx_source_is_the_file_reported_missing() {
    let scratch = tempfile::tempdir().unwrap();
    copy_tree(&corpus_dir().join("fnx-pristine"), scratch.path());
    fs::remove_file(scratch.path().join("components/chip/master.fnx")).unwrap();
    assert_eq!(
        summary(&fanta_format::check_project(scratch.path()).unwrap()),
        json!([{
            "code": "manifest.file_missing",
            "file": "components/chip/master.fnx",
            "severity": "error",
        }])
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

        fanta_format::write_legacy_project_tree(root, &doc, &assets).unwrap();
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
    let parse_error = ["parse.conflict_marker", UNAVAILABLE];
    // A component whose `def.json` does not parse has no name either, so the
    // page that names it (`component="Chip"`) does not decode and is left
    // out too.
    let nameless = ["parse.conflict_marker", UNAVAILABLE, UNAVAILABLE];
    for (broken, damage, design, codes, pages_left) in [
        ("pages/home/page.fnx", conflict, "pages/home", &parse_error[..], 1),
        ("pages/home/page.fnx", unquoted, "pages/home", &["parse.fnx", UNAVAILABLE][..], 1),
        ("pages/home/page.fnx", unknown_tag, "pages/home", &[UNAVAILABLE][..], 1),
        ("pages/home/page.fnx", bad_value, "pages/home", &[UNAVAILABLE][..], 1),
        ("pages/home/page.json", conflict, "pages/home", &parse_error[..], 1),
        ("components/chip/master.fnx", conflict, "components/chip", &parse_error[..], 2),
        ("components/chip/master.fnx", bad_master_value, "components/chip", &[UNAVAILABLE][..], 2),
        ("components/chip/def.json", conflict, "components/chip", &nameless[..], 1),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().canonicalize().unwrap();
        copy_tree(&corpus_dir().join("fnx-pristine"), &root);
        let original = fs::read_to_string(root.join(broken)).unwrap();
        let damaged = damage(&original);
        assert_ne!(damaged, original, "{broken}: the damage changed nothing");
        fs::write(root.join(broken), damaged).unwrap();
        let hostile = files_in(&root.join(design));

        let (doc, assets, session) =
            fanta_format::WorkspaceSession::open_project_document(&root)
                .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(doc.pages().len(), pages_left, "{broken}");
        assert_eq!(
            doc.components.defs.len(),
            usize::from(!design.starts_with("components")),
            "{broken}"
        );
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
        assert!(
            errors
                .iter()
                .any(|finding| finding.code == UNAVAILABLE && finding.file.as_deref() == Some(design)),
            "{broken}: {errors:#?}"
        );

        fanta_format::write_legacy_project_tree_with_warnings(
            &root,
            &doc,
            &assets,
            &session.open_warnings,
        )
        .unwrap_or_else(|error| panic!("{broken}: {error}"));
        assert_eq!(files_in(&root.join(design)), hostile, "{broken}: the save touched the design");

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
    let error = fanta_format::write_legacy_project_tree_with_warnings(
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
    fanta_format::write_legacy_project_tree(&root, &doc, &assets).unwrap();
    assert_eq!(files_in(&root.join("pages/home")), hostile);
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
    fanta_format::write_legacy_project_tree(&root, &doc, &assets).unwrap();
    assert_eq!(History::new(&root).list().unwrap(), [taken]);
}
