//! `fanta-compile` run the way a person runs it. Unix only: the test plants
//! a symlink and moves the font cache by pointing `HOME` elsewhere.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::error::Error;
use std::process::Command;

use fanta_doc::{BitmapNode, CanvasNode, Doc, GroupNode, ImageFitMode, NodeData, TextNode};

/// With `--offline` the open lays text out without the font bank and
/// without the faces earlier downloads cached, which live under `HOME`, an
/// empty folder here. A compile that fails after the project opened prints
/// the open's findings first: here, that the asset store links the image out
/// of the project, which is why the bundle lacks it.
#[allow(
    clippy::disallowed_methods,
    reason = "the test runs the compiler binary as a person would, and waits for it"
)]
#[test]
fn an_offline_compile_leaves_the_font_cache_alone_and_names_what_the_open_refused()
-> Result<(), Box<dyn Error>> {
    let mut document = Doc::new();
    let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
    page.name = "Home".into();
    let page = document.scene.insert(page)?;
    document.add_page(page);
    let mut text = TextNode::new("Hello", 200.0, 40.0);
    // On the font bank and in no bundle: only a download provides it.
    text.style.font_family = "Lobster".into();
    let mut label = CanvasNode::new(NodeData::Text(text));
    label.parent = Some(page);
    document.scene.insert(label)?;
    let private = b"\x89PNG\r\n\x1a\nprivate".to_vec();
    let asset = fanta_format::asset_id_for_bytes(&private);
    let mut picture = CanvasNode::new(NodeData::Bitmap(BitmapNode {
        asset,
        natural_size: [2, 2],
        local_size: [2.0, 2.0],
        crop: None,
        fit: ImageFitMode::Fill,
        tint: None,
    }));
    picture.name = "Photo".into();
    picture.parent = Some(page);
    picture.index = document.scene.next_child_index(Some(page));
    document.scene.insert(picture)?;
    let project = tempfile::tempdir()?;
    fanta_format::write_project_tree(project.path(), &document, &BTreeMap::new())?;
    let outside = tempfile::tempdir()?;
    std::fs::write(outside.path().join("private.png"), &private)?;
    let file = format!("assets/images/{asset}.png");
    std::fs::create_dir_all(project.path().join("assets/images"))?;
    std::os::unix::fs::symlink(
        outside.path().join("private.png"),
        project.path().join(&file),
    )?;

    let home = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    let compiled = Command::new(env!("CARGO_BIN_EXE_fanta-compile"))
        .arg(project.path())
        .arg(output.path().join("program.fanta"))
        .arg("--offline")
        .env("HOME", home.path())
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .output()?;
    let stderr = String::from_utf8(compiled.stderr)?;
    assert!(!compiled.status.success(), "{stderr}");
    let finding = stderr
        .find(&format!(
            "warning: {file} links to a file outside the project"
        ))
        .ok_or_else(|| format!("the finding names the file: {stderr}"))?;
    let error = stderr
        .find("Error: ")
        .ok_or_else(|| format!("the error follows the finding: {stderr}"))?;
    assert!(finding < error, "{stderr}");
    for cache in ["Library/Caches/fanta", ".cache/fanta"] {
        assert!(!home.path().join(cache).exists(), "{cache}: {stderr}");
    }
    Ok(())
}
