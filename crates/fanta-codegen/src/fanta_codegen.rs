//! Generates a React design-system package from a settled Fanta document
//! (spec 0017, ADR 0034): a Tailwind theme from the variables, one component
//! per component set or master grouped by atomic level, one screen per
//! top-level frame of a page, a Storybook story per variant and screen, and a
//! manifest with a hash per file.
//!
//! Pure over the document, like the web export it shares helpers with: the
//! caller renders the goldens [`Generation::goldens`] asks for, and supplies a
//! [`WebRenderSource`] for what Tailwind cannot express.

mod ir;
mod react;
mod tailwind;
mod theme;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result, bail};
use fanta_doc::{AssetId, Doc, ModeId, NodeId, VariableCollectionId};
use fanta_format::WebRenderSource;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The manifest's path in the generated workspace.
pub const MANIFEST_FILE: &str = "fanta-codegen.json";
/// The manifest's `format`, which marks a directory as a generation.
pub const MANIFEST_FORMAT: &str = "fanta-codegen";
/// Story ids, golden file names and story boxes, for the package's tests.
pub const STORIES_FILE: &str = "web/tests/stories.json";
/// Where the caller writes each golden, as `<story id>.png`.
pub const GOLDENS_DIR: &str = "goldens";

/// The npm workspace around the generated web code (ADR 0036): scripts and
/// their lockfile, the Vite, Storybook and Playwright configuration, the
/// golden, accessibility and flow tests, and the CI workflow with its
/// Chromatic job.
const HARNESS: [(&str, &str); 17] = [
    ("package.json", include_str!("../assets/package.json")),
    (
        "package-lock.json",
        include_str!("../assets/package-lock.json"),
    ),
    (".gitignore", include_str!("../assets/gitignore")),
    ("README.md", include_str!("../assets/README.md")),
    (
        ".github/workflows/design-system.yml",
        include_str!("../assets/.github/workflows/design-system.yml"),
    ),
    (
        "web/package.json",
        include_str!("../assets/web/package.json"),
    ),
    ("web/index.html", include_str!("../assets/web/index.html")),
    (
        "web/vite.config.ts",
        include_str!("../assets/web/vite.config.ts"),
    ),
    (
        "web/tsconfig.json",
        include_str!("../assets/web/tsconfig.json"),
    ),
    (
        "web/src/main.tsx",
        include_str!("../assets/web/src/main.tsx"),
    ),
    (
        "web/src/styles.css",
        include_str!("../assets/web/src/styles.css"),
    ),
    (
        "web/.storybook/main.ts",
        include_str!("../assets/web/.storybook/main.ts"),
    ),
    (
        "web/.storybook/preview.tsx",
        include_str!("../assets/web/.storybook/preview.tsx"),
    ),
    (
        "web/playwright.config.ts",
        include_str!("../assets/web/playwright.config.ts"),
    ),
    (
        "web/tests/golden.spec.ts",
        include_str!("../assets/web/tests/golden.spec.ts"),
    ),
    (
        "web/tests/a11y.spec.ts",
        include_str!("../assets/web/tests/a11y.spec.ts"),
    ),
    (
        "web/tests/flows.spec.ts",
        include_str!("../assets/web/tests/flows.spec.ts"),
    ),
];
/// The web package's name in the templates, replaced by one after the project.
const TEMPLATE_PACKAGE: &str = "design-system-web";

/// A node the target cannot express, drawn by the engine into an image.
pub const RASTERIZED: &str = "paint.rasterized";
/// A property the generated code draws differently from the canvas, or drops.
pub const APPROXIMATED: &str = "style.approximated";
/// A component whose variants do not share one structure, emitted as a switch.
pub const VARIANT_SWITCH: &str = "variant.switch";
/// An instance with overrides no component property expresses, emitted inline.
pub const INSTANCE_INLINED: &str = "instance.inlined";
/// A component property the generated component does not expose.
pub const PROPERTY_UNSUPPORTED: &str = "property.unsupported";
/// A prototype interaction the generated code does not perform.
pub const INTERACTION_UNSUPPORTED: &str = "interaction.unsupported";
/// A variable with no CSS form.
pub const TOKEN_SKIPPED: &str = "token.skipped";
/// An image the project does not hold.
pub const ASSET_MISSING: &str = "asset.missing";
/// Text whose contrast with its solid background is below WCAG AA.
pub const CONTRAST: &str = "a11y.contrast";
/// An interactive element smaller than the minimum touch target.
pub const TARGET_SIZE: &str = "a11y.target_size";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// React, Tailwind and Storybook for the web.
    Web,
    /// React Native with Expo and NativeWind (spec 0017 T4).
    Native,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub targets: BTreeSet<Target>,
    /// Recorded in the manifest.
    pub project_name: String,
    /// The faces the text uses, copied to `theme/fonts/` and declared in
    /// `tokens.css`.
    pub fonts: Vec<FontFace>,
}

/// One font face the workspace ships: `file` under `theme/fonts/` holds it,
/// and an `@font-face` rule names it `family` at `weight`.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// A file name, without directories.
    pub file: String,
    pub bytes: Vec<u8>,
}

/// Everything one generation produces, before any disk I/O.
#[derive(Debug)]
pub struct Generation {
    /// Workspace-relative path (forward slashes) to bytes, the manifest
    /// included.
    pub files: BTreeMap<String, Vec<u8>>,
    /// One render per story, written to `goldens/<story>.png`.
    pub goldens: Vec<GoldenRequest>,
    pub manifest: Manifest,
    pub findings: Vec<Finding>,
}

/// The golden one story is compared with: `node` drawn alone at `scale`, on
/// a copy of the document with `modes` added to its active modes.
#[derive(Debug, Clone, PartialEq)]
pub struct GoldenRequest {
    pub story: String,
    pub node: NodeId,
    pub modes: BTreeMap<VariableCollectionId, ModeId>,
    pub scale: f64,
}

/// One entry of `web/tests/stories.json`: the box a story renders in, with
/// the node at `offset`, which is the golden's size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryFrame {
    pub id: String,
    pub golden: String,
    pub width: f64,
    pub height: f64,
    pub offset: [f64; 2],
}

/// Something the generated code cannot match exactly, or a design-time
/// accessibility problem, per node where there is one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Finding {
    /// The node's prefixed id (`n_…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    pub code: String,
    pub message: String,
}

impl Finding {
    pub(crate) fn new(node: Option<NodeId>, code: &str, message: impl Into<String>) -> Self {
        Self {
            node: node.map(|node| node.to_string()),
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

/// `fanta-codegen.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub project: String,
    pub components: Vec<ManifestComponent>,
    pub screens: Vec<ManifestScreen>,
    /// SHA-256 of every generated file but the manifest itself.
    pub files: BTreeMap<String, String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestComponent {
    pub name: String,
    pub level: String,
    pub design: String,
    pub files: Vec<String>,
    /// SHA-256 over the component's files and their hashes.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestScreen {
    pub name: String,
    pub design: String,
    pub route: String,
    pub files: Vec<String>,
    pub hash: String,
    /// The screen's navigate-on-click reactions, for the flow tests.
    pub links: Vec<ManifestLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestLink {
    pub node: String,
    pub to: String,
}

impl Manifest {
    /// The manifest file's bytes: pretty JSON and a trailing newline.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        json_bytes(self)
    }
}

/// Generate the workspace for `doc`. `assets` holds the project's image
/// bytes by id; `render` draws what the targets cannot express (without it,
/// those nodes are left out and listed in the findings).
pub fn generate(
    doc: &Doc,
    assets: &BTreeMap<AssetId, Vec<u8>>,
    options: &Options,
    render: Option<&dyn WebRenderSource>,
) -> Result<Generation> {
    if options.targets.contains(&Target::Native) {
        bail!("the React Native target is not generated yet (spec 0017 T4)");
    }
    let mut findings = Vec::new();
    let theme = theme::Theme::new(doc, &mut findings);
    let module = ir::build(doc, assets, render, &theme, &mut findings);

    let mut files = BTreeMap::new();
    files.insert(
        "theme/tokens.css".to_owned(),
        theme
            .tokens_css(doc, &options.fonts, &mut findings)
            .into_bytes(),
    );
    for face in &options.fonts {
        files.insert(format!("theme/fonts/{}", face.file), face.bytes.clone());
    }
    files.insert(
        "theme/tailwind.theme.cjs".to_owned(),
        theme.tailwind_theme().into_bytes(),
    );
    files.insert("theme/tokens.json".to_owned(), theme.tokens_json(doc)?);
    if options.targets.contains(&Target::Web) {
        react::emit(&module, &theme, &mut files, &mut findings);
        let package = format!(
            "{}-web",
            fanta_format::slugify(&options.project_name, "design-system")
        );
        for (path, template) in HARNESS {
            files.insert(
                path.to_owned(),
                template.replace(TEMPLATE_PACKAGE, &package).into_bytes(),
            );
        }
    }

    let mut frames = Vec::new();
    let mut goldens = Vec::new();
    for story in module
        .components
        .iter()
        .flat_map(|component| &component.stories)
        .chain(module.screens.iter().flat_map(|screen| &screen.stories))
    {
        frames.push(StoryFrame {
            id: story.id.clone(),
            golden: format!("{}.png", story.id),
            width: story.frame.width,
            height: story.frame.height,
            offset: story.frame.offset,
        });
        goldens.push(GoldenRequest {
            story: story.id.clone(),
            node: story.node,
            modes: story.modes.clone(),
            scale: 1.0,
        });
    }
    frames.sort_by(|left, right| left.id.cmp(&right.id));
    goldens.sort_by(|left, right| left.story.cmp(&right.story));
    if options.targets.contains(&Target::Web) {
        files.insert(STORIES_FILE.to_owned(), json_bytes(&frames)?);
    }

    findings.sort();
    findings.dedup();
    let hashes: BTreeMap<String, String> = files
        .iter()
        .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
        .collect();
    let components = module
        .components
        .iter()
        .map(|component| {
            let directory = format!("web/src/{}/", component.directory());
            let (files, hash) = files_under(&hashes, &directory);
            ManifestComponent {
                name: component.name.clone(),
                level: component.level.folder().to_owned(),
                design: component.design.to_string(),
                files,
                hash,
            }
        })
        .collect();
    let screens = module
        .screens
        .iter()
        .map(|screen| {
            let (files, hash) = files_under(&hashes, &format!("web/src/screens/{}/", screen.name));
            ManifestScreen {
                name: screen.name.clone(),
                design: screen.root.id.to_string(),
                route: screen.route.clone(),
                files,
                hash,
                links: screen
                    .links
                    .iter()
                    .map(|(node, route)| ManifestLink {
                        node: node.to_string(),
                        to: route.clone(),
                    })
                    .collect(),
            }
        })
        .collect();
    let manifest = Manifest {
        format: MANIFEST_FORMAT.to_owned(),
        version: 1,
        project: options.project_name.clone(),
        components,
        screens,
        files: hashes,
        findings: findings.clone(),
    };
    files.insert(MANIFEST_FILE.to_owned(), manifest.to_json()?);
    Ok(Generation {
        files,
        goldens,
        manifest,
        findings,
    })
}

fn files_under(hashes: &BTreeMap<String, String>, directory: &str) -> (Vec<String>, String) {
    let mut hasher = Sha256::new();
    let mut files = Vec::new();
    for (path, hash) in hashes.range(directory.to_owned()..) {
        if !path.starts_with(directory) {
            break;
        }
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(hash.as_bytes());
        hasher.update([0]);
        files.push(path.clone());
    }
    (files, hex(&hasher.finalize()))
}

/// The first of `candidate(1)`, `candidate(2)`, … that is not `taken`.
pub(crate) fn first_free(
    taken: impl Fn(&str) -> bool,
    candidate: impl Fn(u32) -> String,
) -> String {
    (1..)
        .map(&candidate)
        .find(|name| !taken(name))
        .unwrap_or_else(|| candidate(1))
}

pub(crate) fn json_bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value).context("serializing generated JSON")?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The hash the manifest records for a file's bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Storybook's story id for `export` in a file titled `title`: the title and
/// the export name's start case, each lowercased with every run of other
/// characters turned into `-` (`toId(title, storyNameFromExport(export))`).
pub(crate) fn story_id(title: &str, export: &str) -> String {
    format!("{}--{}", sanitize(title), sanitize(&start_case(export)))
}

/// Storybook's `sanitize` for the ASCII names this crate generates.
fn sanitize(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            out.push(character);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// The word breaks of Storybook's `toStartCaseStr`, in its order, each pass
/// matching left to right without overlap as the JavaScript regexes do.
fn start_case(text: &str) -> String {
    let characters: Vec<char> = text
        .chars()
        .map(|character| match character {
            '_' | '-' | '.' => ' ',
            other => other,
        })
        .collect();
    // /([^\n])([A-Z])([a-z])/g → "$1 $2$3"
    let mut pass = Vec::with_capacity(characters.len() * 2);
    let mut index = 0;
    while index < characters.len() {
        if index + 2 < characters.len()
            && characters[index] != '\n'
            && characters[index + 1].is_ascii_uppercase()
            && characters[index + 2].is_ascii_lowercase()
        {
            pass.extend([
                characters[index],
                ' ',
                characters[index + 1],
                characters[index + 2],
            ]);
            index += 3;
        } else {
            pass.push(characters[index]);
            index += 1;
        }
    }
    let pairs: [fn(char, char) -> bool; 3] = [
        |first, second| first.is_ascii_lowercase() && second.is_ascii_uppercase(),
        |first, second| first.is_ascii_alphabetic() && second.is_ascii_digit(),
        |first, second| first.is_ascii_digit() && second.is_ascii_alphabetic(),
    ];
    for split in pairs {
        let mut next = Vec::with_capacity(pass.len() * 2);
        let mut index = 0;
        while index < pass.len() {
            if index + 1 < pass.len() && split(pass[index], pass[index + 1]) {
                next.extend([pass[index], ' ', pass[index + 1]]);
                index += 2;
            } else {
                next.push(pass[index]);
                index += 1;
            }
        }
        pass = next;
    }
    pass.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_ids_follow_storybook() {
        assert_eq!(
            story_id("Atoms/Button", "StateHover"),
            "atoms-button--state-hover"
        );
        assert_eq!(
            story_id("Atoms/Button", "SizeSmallStateDefault"),
            "atoms-button--size-small-state-default"
        );
        assert_eq!(story_id("Screens/Home", "Default"), "screens-home--default");
        assert_eq!(
            story_id("Atoms/Icon", "Size2XlThemeDark"),
            "atoms-icon--size-2-xl-theme-dark"
        );
        assert_eq!(
            story_id("Molecules/Card", "LoggedIn"),
            "molecules-card--logged-in"
        );
        assert_eq!(
            story_id("Atoms/Badge", "KindABCDef"),
            "atoms-badge--kind-abc-def"
        );
    }
}
