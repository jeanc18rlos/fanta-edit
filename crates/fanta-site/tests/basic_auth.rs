//! `fanta-site --basic-auth` run the way a person runs it, with the host's
//! password set in its environment (spec 0018 A3).

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fanta_doc::{CanvasNode, Doc, GroupNode, NodeData};

const SENTINEL: &str = "fanta-sentinel-passphrase-5b1e";
const SENTINEL_BASE64: &str = "ZmFudGEtc2VudGluZWwtcGFzc3BocmFzZS01YjFl";
const HOSTING_FILES: [&str; 9] = [
    "README.md",
    "functions/_middleware.js",
    "middleware.js",
    "netlify.toml",
    "netlify/edge-functions/fanta-auth.js",
    "package.json",
    "serve.mjs",
    "site-auth.mjs",
    "vercel.json",
];
const HOST_LINK_STATE: [&str; 3] = [
    ".vercel/project.json",
    ".netlify/state.json",
    ".wrangler/cache/pages.json",
];

fn project() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let mut document = Doc::new();
    document.metadata.title = "Shared".into();
    let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
    page.name = "Home".into();
    let page = document.scene.insert(page)?;
    document.add_page(page);
    let directory = tempfile::tempdir()?;
    fanta_format::write_project_tree(directory.path(), &document, &BTreeMap::new())?;
    Ok(directory)
}

fn runtime() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    for (name, contents) in [
        ("dist/fanta-runtime.mjs", "export default async () => ({});"),
        ("dist/fanta_runtime_wasm.wasm", "\0asm"),
        ("src/index.js", "export const createRuntime = () => {};"),
    ] {
        let path = directory.path().join(name);
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        std::fs::write(path, contents)?;
    }
    Ok(directory)
}

#[allow(
    clippy::disallowed_methods,
    reason = "the test runs the exporter binary as a person would, and waits for it"
)]
fn export(project: &Path, runtime: &Path, output: &Path) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(env!("CARGO_BIN_EXE_fanta-site"))
        .arg(project)
        .arg(output)
        .arg("--runtime")
        .arg(runtime)
        .args(["--offline", "--basic-auth"])
        .env("FANTA_SITE_PASSWORD", SENTINEL)
        .output()?)
}

fn files(directory: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, Box<dyn Error>> {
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

fn asset(name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/hosting")
            .join(name),
    )?)
}

#[test]
fn a_protected_export_holds_no_password_and_keeps_the_hosting_files_outside_public()
-> Result<(), Box<dyn Error>> {
    let project = project()?;
    let runtime = runtime()?;
    let output = tempfile::tempdir()?;
    let run = export(project.path(), runtime.path(), output.path())?;
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let written = files(output.path())?;
    for (path, bytes) in &written {
        for (form, value) in [("as typed", SENTINEL), ("in Base64", SENTINEL_BASE64)] {
            assert!(
                !bytes
                    .windows(value.len())
                    .any(|window| window == value.as_bytes()),
                "{} holds the password {form}",
                path.display()
            );
        }
    }
    let site = Path::new("public");
    for file in [
        "index.html",
        "play/index.html",
        "home/index.html",
        "fanta/program.fanta",
        "fanta/fanta_runtime_wasm.wasm",
    ] {
        assert!(written.contains_key(&site.join(file)), "{file}");
    }
    let outside: BTreeSet<String> = written
        .keys()
        .filter(|path| !path.starts_with(site))
        .map(|path| {
            path.components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    assert_eq!(outside, BTreeSet::from(HOSTING_FILES.map(String::from)));
    for name in HOSTING_FILES {
        assert_eq!(written.get(Path::new(name)), Some(&asset(name)?), "{name}");
    }
    Ok(())
}

#[test]
fn a_re_export_keeps_host_link_state_and_unrelated_folders_are_refused()
-> Result<(), Box<dyn Error>> {
    let project = project()?;
    let runtime = runtime()?;
    let output = tempfile::tempdir()?;
    assert!(
        export(project.path(), runtime.path(), output.path())?
            .status
            .success()
    );
    for state in HOST_LINK_STATE {
        let path = output.path().join(state);
        std::fs::create_dir_all(path.parent().ok_or("missing parent")?)?;
        std::fs::write(path, "linked")?;
    }
    std::fs::write(output.path().join("serve.mjs"), "edited")?;
    let run = export(project.path(), runtime.path(), output.path())?;
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    for state in HOST_LINK_STATE {
        assert_eq!(
            std::fs::read_to_string(output.path().join(state))?,
            "linked"
        );
    }
    assert_eq!(
        std::fs::read(output.path().join("serve.mjs"))?,
        asset("serve.mjs")?
    );

    let unrelated = tempfile::tempdir()?;
    std::fs::write(unrelated.path().join("index.html"), "mine")?;
    let web_app = tempfile::tempdir()?;
    std::fs::create_dir(web_app.path().join("public"))?;
    for name in ["package.json", "README.md", "middleware.js"] {
        std::fs::write(web_app.path().join(name), "mine")?;
    }
    for folder in [unrelated.path(), web_app.path()] {
        let before = files(folder)?;
        let refused = export(project.path(), runtime.path(), folder)?;
        assert!(!refused.status.success(), "{}", folder.display());
        let message = String::from_utf8_lossy(&refused.stderr);
        assert!(
            message.contains("is not a previous password-protected Fanta site export"),
            "{message}"
        );
        assert_eq!(files(folder)?, before, "{}", folder.display());
    }
    Ok(())
}

/// A shared project can carry an earlier export with links in it: the site
/// folder linked to another empty folder, or a hosting file linked to
/// another file. Neither may be written through.
#[cfg(unix)]
#[test]
fn links_where_a_protected_export_writes_are_refused_before_anything_changes()
-> Result<(), Box<dyn Error>> {
    let project = project()?;
    let runtime = runtime()?;
    for (link, destination) in [
        ("public", "../victim/empty"),
        ("README.md", "../victim/notes.txt"),
    ] {
        let root = tempfile::tempdir()?;
        let output = root.path().join("website");
        let victim = root.path().join("victim");
        std::fs::create_dir_all(victim.join("empty"))?;
        std::fs::write(victim.join("notes.txt"), "mine")?;
        assert!(
            export(project.path(), runtime.path(), &output)?
                .status
                .success()
        );
        std::fs::write(output.join("serve.mjs"), "edited")?;
        let planted = output.join(link);
        if planted.is_dir() {
            std::fs::remove_dir_all(&planted)?;
        } else {
            std::fs::remove_file(&planted)?;
        }
        std::os::unix::fs::symlink(destination, &planted)?;

        let refused = export(project.path(), runtime.path(), &output)?;
        assert!(!refused.status.success(), "{link}");
        let message = String::from_utf8_lossy(&refused.stderr);
        assert!(message.contains("symbolic link"), "{link}: {message}");
        assert_eq!(
            std::fs::read_to_string(victim.join("notes.txt"))?,
            "mine",
            "{link}"
        );
        assert_eq!(
            std::fs::read_dir(victim.join("empty"))?.count(),
            0,
            "{link}"
        );
        assert_eq!(
            std::fs::read_to_string(output.join("serve.mjs"))?,
            "edited",
            "{link}: nothing changes before the refusal"
        );
    }
    Ok(())
}
