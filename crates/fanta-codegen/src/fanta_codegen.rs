//! Generates React and React Native design-system packages from a settled
//! Fanta document (spec 0019, ADR 0038): a Tailwind theme from the variables,
//! one component per component set or master grouped by atomic level, one
//! screen per top-level frame of a page, a Storybook story per variant and
//! screen, and a manifest with a hash per file.
//!
//! Pure over the document, like the web export it shares helpers with: the
//! caller renders the goldens [`Generation::goldens`] asks for, and supplies a
//! [`WebRenderSource`] for what Tailwind cannot express.

mod ir;
mod native;
mod react;
mod tailwind;
mod theme;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result};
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
/// The React Native package's copy of [`STORIES_FILE`].
pub const NATIVE_STORIES_FILE: &str = "native/tests/stories.json";
/// Where the caller writes each golden, as `<story id>.png`.
pub const GOLDENS_DIR: &str = "goldens";

/// The npm workspace around the generated packages (ADR 0040): its scripts
/// and the lockfile of both packages, which `npm ci` also installs one of,
/// and the CI workflow with its Chromatic job.
const HARNESS: [(&str, &str); 5] = [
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
];
/// The web package's Vite, Storybook and Playwright configuration and its
/// golden, accessibility and flow tests.
const WEB_HARNESS: [(&str, &str); 12] = [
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
/// The Expo app's configuration (Metro and Babel with NativeWind, Tailwind 3
/// over the shared theme), its root layout, the Storybook on
/// react-native-web, and the golden and accessibility tests against it.
const NATIVE_HARNESS: [(&str, &str); 16] = [
    (
        "native/package.json",
        include_str!("../assets/native/package.json"),
    ),
    ("native/app.json", include_str!("../assets/native/app.json")),
    (
        "native/babel.config.js",
        include_str!("../assets/native/babel.config.js"),
    ),
    (
        "native/metro.config.js",
        include_str!("../assets/native/metro.config.js"),
    ),
    (
        "native/tailwind.config.js",
        include_str!("../assets/native/tailwind.config.js"),
    ),
    (
        "native/postcss.config.js",
        include_str!("../assets/native/postcss.config.js"),
    ),
    (
        "native/nativewind-env.d.ts",
        include_str!("../assets/native/nativewind-env.d.ts"),
    ),
    (
        "native/tsconfig.json",
        include_str!("../assets/native/tsconfig.json"),
    ),
    (
        "native/app/_layout.tsx",
        include_str!("../assets/native/app/_layout.tsx"),
    ),
    (
        "native/src/lib/golden-frame.tsx",
        include_str!("../assets/native/src/lib/golden-frame.tsx"),
    ),
    (
        "native/src/lib/svg.ts",
        include_str!("../assets/native/src/lib/svg.ts"),
    ),
    (
        "native/.storybook/main.ts",
        include_str!("../assets/native/.storybook/main.ts"),
    ),
    (
        "native/.storybook/preview.tsx",
        include_str!("../assets/native/.storybook/preview.tsx"),
    ),
    (
        "native/playwright.config.ts",
        include_str!("../assets/native/playwright.config.ts"),
    ),
    (
        "native/tests/golden.spec.ts",
        include_str!("../assets/native/tests/golden.spec.ts"),
    ),
    (
        "native/tests/a11y.spec.ts",
        include_str!("../assets/native/tests/a11y.spec.ts"),
    ),
];
/// The packages' names in the templates, replaced by ones after the project.
const TEMPLATE_PACKAGES: [(Target, &str); 2] = [
    (Target::Web, "design-system-web"),
    (Target::Native, "design-system-native"),
];

/// A node the target cannot express, drawn by the engine into an image.
pub const RASTERIZED: &str = "paint.rasterized";
/// A property the generated code draws differently from the canvas, or drops.
pub const APPROXIMATED: &str = "style.approximated";
/// A component whose variants do not share one structure, emitted as a switch.
pub const VARIANT_SWITCH: &str = "variant.switch";
/// An instance with overrides no component property expresses, emitted inline.
pub const INSTANCE_INLINED: &str = "instance.inlined";
/// An instance whose text is set to nothing, which leaves no height behind it.
pub const TEXT_EMPTY: &str = "text.empty";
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
    /// React Native with Expo and NativeWind (spec 0019 T4).
    Native,
}

impl Target {
    /// The workspace folder of the target's package.
    pub(crate) fn package(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Native => "native",
        }
    }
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
    let mut findings = Vec::new();
    let theme = theme::Theme::new(doc, &mut findings);
    let mut modules = Vec::new();
    for target in &options.targets {
        let module = ir::build(doc, assets, render, &theme, &mut findings, *target);
        modules.push((*target, module));
    }
    // Every target's IR has the same components, screens and stories.
    let fallback;
    let primary = match modules.first() {
        Some((_, module)) => module,
        None => {
            fallback = ir::build(doc, assets, render, &theme, &mut findings, Target::Web);
            &fallback
        }
    };

    let mut files = BTreeMap::new();
    files.insert(
        "theme/tokens.css".to_owned(),
        theme
            .tokens_css(doc, &options.fonts, &mut findings, Target::Web)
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
    let slug = fanta_format::slugify(&options.project_name, "design-system");
    let named = |template: &str| {
        TEMPLATE_PACKAGES
            .iter()
            .fold(template.to_owned(), |text, (target, name)| {
                text.replace(name, &format!("{slug}-{}", target.package()))
            })
    };
    for (index, (target, module)) in modules.iter().enumerate() {
        let harness: &[(&str, &str)] = match target {
            Target::Web => {
                react::emit(module, &theme, &mut files, &mut findings);
                &WEB_HARNESS
            }
            Target::Native => {
                native::emit(module, doc, &theme, &mut files, &mut findings);
                &NATIVE_HARNESS
            }
        };
        let workspace: &[(&str, &str)] = if index == 0 { &HARNESS } else { &[] };
        for &(path, template) in workspace.iter().chain(harness) {
            files.insert(path.to_owned(), named(template).into_bytes());
        }
    }
    if let Some(package) = files.get_mut("package.json") {
        *package = root_package(&String::from_utf8_lossy(package), &options.targets).into_bytes();
    }

    let mut frames = Vec::new();
    let mut goldens = Vec::new();
    for story in primary
        .components
        .iter()
        .flat_map(|component| &component.stories)
        .chain(primary.screens.iter().flat_map(|screen| &screen.stories))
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
    for (target, _) in &modules {
        let path = match target {
            Target::Web => STORIES_FILE,
            Target::Native => NATIVE_STORIES_FILE,
        };
        files.insert(path.to_owned(), json_bytes(&frames)?);
    }

    findings.sort();
    findings.dedup();
    let hashes: BTreeMap<String, String> = files
        .iter()
        .map(|(path, bytes)| (path.clone(), sha256_hex(bytes)))
        .collect();
    let packages: Vec<&str> = modules.iter().map(|(target, _)| target.package()).collect();
    let directories = |under: &str| -> Vec<String> {
        packages
            .iter()
            .map(|package| format!("{package}/src/{under}/"))
            .collect()
    };
    let components = primary
        .components
        .iter()
        .map(|component| {
            let (files, hash) = files_under(&hashes, &directories(&component.directory()));
            ManifestComponent {
                name: component.name.clone(),
                level: component.level.folder().to_owned(),
                design: component.design.to_string(),
                files,
                hash,
            }
        })
        .collect();
    let screens = primary
        .screens
        .iter()
        .map(|screen| {
            let (files, hash) =
                files_under(&hashes, &directories(&format!("screens/{}", screen.name)));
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

/// The workspace's `package.json` with only the generated packages: the
/// template lists both, and its lockfile locks both, which `npm ci` accepts
/// with one package missing.
fn root_package(template: &str, targets: &BTreeSet<Target>) -> String {
    let workspaces: Vec<String> = targets
        .iter()
        .map(|target| format!("    \"{}\"", target.package()))
        .collect();
    let package = template.replace("    \"web\",\n    \"native\"", &workspaces.join(",\n"));
    if targets.contains(&Target::Web) {
        package
    } else {
        package.replace("--workspace=web", "--workspace=native")
    }
}

/// The files under `directories` and one hash over their paths and hashes.
fn files_under(hashes: &BTreeMap<String, String>, directories: &[String]) -> (Vec<String>, String) {
    let mut hasher = Sha256::new();
    let mut files = Vec::new();
    for directory in directories {
        for (path, hash) in hashes.range(directory.clone()..) {
            if !path.starts_with(directory.as_str()) {
                break;
            }
            hasher.update(path.as_bytes());
            hasher.update([0]);
            hasher.update(hash.as_bytes());
            hasher.update([0]);
            files.push(path.clone());
        }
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
