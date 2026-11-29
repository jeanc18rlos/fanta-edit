//! The cloud engine worker: runs an ordered list of steps on one Fanta
//! project and answers with each step's result. The wire format is frozen by
//! `docs/cloud-engine-contracts.md`; change both together. `fanta-engine run
//! --request` runs the same path on a request file.

use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use base64::Engine as _;
use fanta_api::{DesignSession, DirectoryFetcher, ExportEncoding, ExportSizing};
use fanta_design_ops::{CommentDraft, DesignOp};
use fanta_headless::{HeadlessProject, MAX_RENDER_DIMENSION, PageRef, RenderTarget};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub mod server;
pub mod source;

/// The longest a run may take; Cloud Run ends the request at 300 s.
pub const MAX_DEADLINE_MS: u64 = 280_000;
/// The most steps one run takes. Each render and export step is capped, and
/// this caps how many a run can stack before the deadline is next checked.
pub const MAX_STEPS: usize = 32;
pub const MAX_RENDER_TARGETS: usize = 8;
/// The most data rows one `export_batch` step renders.
pub const MAX_BATCH_ROWS: usize = 8;
/// The most the overlay's decoded files may add up to.
pub const MAX_OVERLAY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    /// Echoed in the response and in logs.
    pub request_id: String,
    /// Milliseconds the run may take, at most [`MAX_DEADLINE_MS`].
    pub deadline_ms: u64,
    pub source: Source,
    pub steps: Vec<Step>,
}

/// Where the project comes from. The engine works on a private copy and never
/// writes to the source.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    /// A commit of a GitHub repository, read with an installation token scoped
    /// to that repository.
    Github {
        /// `owner/name`.
        repo: String,
        /// The full 40-character commit SHA.
        sha: String,
        /// The project folder inside the repository, `/`-separated; empty for
        /// the repository root.
        #[serde(default)]
        path: String,
        token: Token,
        /// Unpushed files from the open app, laid over the commit.
        #[serde(default)]
        overlay: Option<Overlay>,
    },
    /// A project directory on the engine's own disk. Development only.
    Dir { dir: PathBuf },
}

/// A credential that never appears in `Debug` output, so logging a request
/// cannot leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(pub String);

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Token(<redacted>)")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub files: Vec<OverlayFile>,
}

/// One changed file: either its new content or `deleted: true`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayFile {
    /// Relative to the project folder, `/`-separated.
    pub path: String,
    #[serde(default)]
    pub content_b64: Option<String>,
    #[serde(default)]
    pub deleted: bool,
}

/// One step of a run. Steps share one loaded document, in order.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// A struct variant so `deny_unknown_fields` applies: serde ignores extra
    /// fields beside a unit variant's tag.
    Inspect {},
    CreatePage {
        name: String,
    },
    Apply {
        /// The page parentless ops place on; the project's default page when
        /// omitted.
        #[serde(default)]
        page: Option<PageRef>,
        label: String,
        ops: Vec<DesignOp>,
        /// When false, check the batch and roll it back.
        #[serde(default = "default_commit")]
        commit: bool,
    },
    AddComments {
        label: String,
        comments: Vec<CommentDraft>,
    },
    Project {
        page: PageRef,
        #[serde(default = "default_project_depth")]
        depth: u32,
        #[serde(default = "default_project_limit")]
        limit: usize,
    },
    Render {
        targets: Vec<RenderTarget>,
    },
    /// Fill the project's template with one row of data as one undo step:
    /// text variables by key, placeholder images by name.
    FillTemplate {
        label: String,
        row: BTreeMap<String, String>,
    },
    /// Fill a copy of the project for each row and export a page, or one node
    /// of it, as PNG. The project itself does not change.
    ExportBatch {
        page: PageRef,
        /// Export only this node of the page (prefixed id).
        #[serde(default)]
        node: Option<String>,
        rows: Vec<BTreeMap<String, String>>,
        /// Cap on the longer output side in pixels, at most
        /// [`MAX_RENDER_DIMENSION`].
        #[serde(default = "default_export_dimension")]
        max_dimension: u32,
    },
    Changeset {
        /// Include each changed file's content.
        #[serde(default)]
        contents: bool,
        /// Include the operation journal the app replays.
        #[serde(default)]
        ops: bool,
    },
}

fn default_commit() -> bool {
    true
}

fn default_project_depth() -> u32 {
    8
}

fn default_project_limit() -> usize {
    50
}

fn default_export_dimension() -> u32 {
    MAX_RENDER_DIMENSION
}

impl Step {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Inspect {} => "inspect",
            Self::CreatePage { .. } => "create_page",
            Self::Apply { .. } => "apply",
            Self::AddComments { .. } => "add_comments",
            Self::Project { .. } => "project",
            Self::Render { .. } => "render",
            Self::FillTemplate { .. } => "fill_template",
            Self::ExportBatch { .. } => "export_batch",
            Self::Changeset { .. } => "changeset",
        }
    }
}

/// What `GET /healthz` answers, and the `engine` of every run response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub version: String,
    pub git_sha: String,
    /// The newest project schema this engine reads.
    pub schema_version: u32,
    /// `step:<name>` for every step this build runs.
    pub capabilities: Vec<String>,
}

impl EngineInfo {
    pub fn current() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            git_sha: option_env!("FANTA_ENGINE_GIT_SHA")
                .unwrap_or("unknown")
                .to_owned(),
            schema_version: fanta_doc::SCHEMA_VERSION,
            capabilities: [
                "inspect",
                "create_page",
                "apply",
                "add_comments",
                "project",
                "render",
                "fill_template",
                "export_batch",
                "changeset",
            ]
            .into_iter()
            .map(|step| format!("step:{step}"))
            .chain(
                fanta_design_ops::DESIGN_OP_CAPABILITIES
                    .iter()
                    .map(|capability| (*capability).to_owned()),
            )
            .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResponse {
    pub request_id: String,
    pub engine: EngineInfo,
    pub source: SourceInfo,
    /// One entry per step that ran. A failed step is the last entry: the run
    /// stops there.
    pub results: Vec<StepResult>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceInfo {
    /// The commit the run read; `None` for a `dir` source.
    pub sha: Option<String>,
    /// The project's `fanta.json` `project_id`.
    pub project_id: Option<String>,
    pub warnings: Vec<String>,
    pub fonts: FontReport,
}

/// Font families the project names that this engine does not have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FontReport {
    pub missing: Vec<String>,
    pub substituted: Vec<FontSubstitution>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontSubstitution {
    pub family: String,
    pub used: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub step: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Unauthorized,
    Forbidden,
    /// The repository, commit or project folder does not exist, or the token
    /// cannot see it.
    NotFound,
    /// The project was saved by a newer Fanta than this engine.
    SchemaTooNew,
    PayloadTooLarge,
    ProjectLoadFailed,
    Busy,
    DeadlineExceeded,
    Internal,
    /// A step ran and failed; the run stopped there. Only in step results.
    StepFailed,
}

impl ErrorCode {
    /// The HTTP status a request-level error answers with.
    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::SchemaTooNew => 409,
            Self::PayloadTooLarge => 413,
            Self::ProjectLoadFailed => 422,
            Self::Busy => 429,
            Self::DeadlineExceeded => 504,
            Self::Internal | Self::StepFailed => 500,
        }
    }
}

/// A request-level failure: the body of a non-200 response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineError {
    pub error: ErrorBody,
}

impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            error: ErrorBody {
                code,
                message: message.into(),
            },
        }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:?} ({}): {}",
            self.error.code,
            self.error.code.status(),
            self.error.message
        )
    }
}

impl std::error::Error for EngineError {}

/// Check what can be checked before the project is read.
pub fn validate(request: &RunRequest) -> Result<(), EngineError> {
    let bad_request = |message: String| Err(EngineError::new(ErrorCode::BadRequest, message));
    if request.deadline_ms == 0 || request.deadline_ms > MAX_DEADLINE_MS {
        return bad_request(format!(
            "deadline_ms must be between 1 and {MAX_DEADLINE_MS}"
        ));
    }
    if request.steps.is_empty() || request.steps.len() > MAX_STEPS {
        return bad_request(format!("a run takes 1 to {MAX_STEPS} steps"));
    }
    if let Source::Github {
        repo,
        sha,
        path,
        overlay,
        ..
    } = &request.source
    {
        // Both parts go into GitHub API paths, so `..` must not pass.
        let name = |part: &str| {
            !matches!(part, "" | "." | "..")
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        if !repo
            .split_once('/')
            .is_some_and(|(owner, name_part)| name(owner) && name(name_part))
        {
            return bad_request(format!("repo {repo:?} must be owner/name"));
        }
        if sha.len() != 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
            return bad_request("sha must be a full 40-character commit SHA".into());
        }
        source::relative_path(path)?;
        for file in overlay.iter().flat_map(|overlay| &overlay.files) {
            source::overlay_path(&file.path)?;
        }
    }
    for (index, step) in request.steps.iter().enumerate() {
        if let Step::Render { targets } = step
            && (targets.is_empty() || targets.len() > MAX_RENDER_TARGETS)
        {
            return bad_request(format!(
                "step {index} renders {} targets; a render step takes 1 to {MAX_RENDER_TARGETS}",
                targets.len()
            ));
        }
        if let Step::ExportBatch { rows, .. } = step
            && (rows.is_empty() || rows.len() > MAX_BATCH_ROWS)
        {
            return bad_request(format!(
                "step {index} exports {} rows; an export_batch step takes 1 to {MAX_BATCH_ROWS}",
                rows.len()
            ));
        }
    }
    if let Source::Github {
        overlay: Some(overlay),
        ..
    } = &request.source
    {
        let mut total = 0;
        for file in &overlay.files {
            match (&file.content_b64, file.deleted) {
                (Some(content), false) => {
                    total += content.len() / 4 * 3;
                }
                (None, true) => {}
                _ => {
                    return bad_request(format!(
                        "overlay file {:?} needs either content_b64 or deleted: true",
                        file.path
                    ));
                }
            }
        }
        if total > MAX_OVERLAY_BYTES {
            return Err(EngineError::new(
                ErrorCode::PayloadTooLarge,
                format!("the overlay exceeds {MAX_OVERLAY_BYTES} bytes"),
            ));
        }
    }
    Ok(())
}

/// Run `request` against a project folder the caller already prepared: a
/// private copy the run may write to.
pub fn run_in(request: &RunRequest, work_dir: &Path) -> Result<RunResponse, EngineError> {
    validate(request)?;
    let started = Instant::now();
    let deadline = Duration::from_millis(request.deadline_ms);
    // Two runs can overlap on one instance, and a font registered for one
    // project reaches the text of every project the process has open.
    let (project, text) = HeadlessProject::open_with_private_fonts(work_dir).map_err(|error| {
        let code = if fanta_headless::saved_by_newer_fanta(&error) {
            ErrorCode::SchemaTooNew
        } else {
            ErrorCode::ProjectLoadFailed
        };
        EngineError::new(code, caller_message(&error, work_dir))
    })?;
    text.with(|| run_steps(request, work_dir, project, started, deadline))
}

/// The rest of [`run_in`], inside the run's text context, so that the text
/// each step measures, draws and saves is set in the project's own fonts.
fn run_steps(
    request: &RunRequest,
    work_dir: &Path,
    mut project: HeadlessProject,
    started: Instant,
    deadline: Duration,
) -> Result<RunResponse, EngineError> {
    if started.elapsed() >= deadline {
        return Err(EngineError::new(
            ErrorCode::DeadlineExceeded,
            "the deadline passed before the project loaded",
        ));
    }
    // The checkout is someone else's files and is thrown away after the run:
    // a snapshot would only run git on them.
    project.set_snapshots(false);
    let mut session = DesignSession::from_project(project);
    // Template images come from data: URIs or this checkout's own files,
    // never from the network.
    session.set_image_fetcher(DirectoryFetcher::new(work_dir).map_err(|error| {
        EngineError::new(ErrorCode::Internal, caller_message(&error, work_dir))
    })?);
    let mut results = Vec::with_capacity(request.steps.len());
    for step in &request.steps {
        if started.elapsed() >= deadline {
            results.push(StepResult {
                step: step.name().into(),
                ok: false,
                result: None,
                error: Some(ErrorBody {
                    code: ErrorCode::DeadlineExceeded,
                    message: "the run's deadline passed before this step started".into(),
                }),
            });
            break;
        }
        match run_step(&mut session, step, work_dir) {
            Ok(result) => results.push(StepResult {
                step: step.name().into(),
                ok: true,
                result: Some(result),
                error: None,
            }),
            Err(error) => {
                results.push(StepResult {
                    step: step.name().into(),
                    ok: false,
                    result: None,
                    error: Some(ErrorBody {
                        code: ErrorCode::StepFailed,
                        message: caller_message(&error, work_dir),
                    }),
                });
                break;
            }
        }
    }
    let project = session.project();
    Ok(RunResponse {
        request_id: request.request_id.clone(),
        engine: EngineInfo::current(),
        source: SourceInfo {
            sha: None,
            project_id: project.map(|project| project.doc().id.to_string()),
            warnings: project
                // The cloud contract is frozen (ADR 0021): one sentence per finding.
                .map(|project| {
                    project
                        .warnings()
                        .iter()
                        .map(|warning| project_relative(&warning.to_string(), work_dir))
                        .collect()
                })
                .unwrap_or_default(),
            fonts: project.map(font_report).unwrap_or_default(),
        },
        results,
    })
}

/// An error's text with the checkout's location taken out, so that a file is
/// named by its path in the project and the answer says nothing about the
/// engine's own disk.
fn caller_message(error: &anyhow::Error, work_dir: &Path) -> String {
    project_relative(&format!("{error:#}"), work_dir)
}

fn project_relative(message: &str, work_dir: &Path) -> String {
    // The project is opened by its resolved path, so text can carry either.
    let message = match work_dir.canonicalize() {
        Ok(resolved) => without_root(message, &resolved),
        Err(_) => message.to_owned(),
    };
    without_root(&message, work_dir)
}

/// `message` with `root/` removed from the front of every path under it, and
/// `root` on its own replaced by "the project folder". A longer name that
/// merely contains `root` (`/data<root>`, `<root>-old`) is left alone.
fn without_root(message: &str, root: &Path) -> String {
    let root = root.to_string_lossy();
    let root = root.trim_end_matches('/');
    // Replacing a relative root, such as `.`, would eat ordinary text.
    if !root.starts_with('/') {
        return message.to_owned();
    }
    let in_name = |character: char| character.is_alphanumeric() || "-_~+@%".contains(character);
    let mut cleaned = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(start) = rest.find(root) {
        let before = rest[..start].chars().next_back();
        let mut after = rest[start + root.len()..].chars();
        let next = after.next();
        let then = after.next();
        let part_of_longer_path = before.is_some_and(|character| in_name(character) || "/.".contains(character))
            || next.is_some_and(in_name)
            // A dot continues a name (`project.bak`) unless it ends a sentence.
            || (next == Some('.') && then.is_some_and(|character| in_name(character) || character == '.'));
        cleaned.push_str(&rest[..start]);
        rest = &rest[start + root.len()..];
        if part_of_longer_path {
            cleaned.push_str(root);
        } else if next == Some('/')
            && then.is_some_and(|character| in_name(character) || character == '.')
        {
            rest = &rest[1..];
        } else {
            cleaned.push_str("the project folder");
            rest = rest.strip_prefix('/').unwrap_or(rest);
        }
    }
    cleaned.push_str(rest);
    cleaned
}

fn font_report(project: &HeadlessProject) -> FontReport {
    let missing = project.missing_fonts();
    FontReport {
        substituted: missing
            .iter()
            .filter_map(|(family, used)| {
                Some(FontSubstitution {
                    family: family.clone(),
                    used: used.clone()?,
                })
            })
            .collect(),
        missing: missing.into_iter().map(|(family, _)| family).collect(),
    }
}

fn run_step(
    session: &mut DesignSession,
    step: &Step,
    work_dir: &Path,
) -> anyhow::Result<serde_json::Value> {
    match step {
        Step::Inspect {} => session_project(session)?.inspect(),
        Step::CreatePage { name } => {
            let root = session_project(session)?.create_page(name)?;
            Ok(json!({ "page": { "id": root.to_string() } }))
        }
        Step::Apply {
            page,
            label,
            ops,
            commit,
        } => {
            let project = session_project(session)?;
            let page = page
                .as_ref()
                .map(|page| project.resolve_page(page))
                .transpose()?;
            project.apply(page, label, ops, *commit)
        }
        Step::AddComments { label, comments } => {
            let outcomes = session_project(session)?.add_comments(label, comments)?;
            Ok(json!({
                "comments": outcomes
                    .into_iter()
                    .map(|outcome| match outcome {
                        Ok(id) => json!({ "ok": true, "id": id }),
                        Err(error) => json!({ "ok": false, "error": format!("{error:#}") }),
                    })
                    .collect::<Vec<_>>(),
            }))
        }
        Step::Project { page, depth, limit } => {
            let project = session_project(session)?;
            let root = project.resolve_page(page)?;
            Ok(json!({ "nodes": project.project_page(root, *depth, *limit)? }))
        }
        Step::Render { targets } => {
            let project = session_project(session)?;
            let mut images = Vec::with_capacity(targets.len());
            for target in targets {
                let image = project.render(target)?;
                images.push(json!({
                    "target_id": image.target_id,
                    "png_b64": base64::engine::general_purpose::STANDARD.encode(&image.png),
                    "width": image.width,
                    "height": image.height,
                    "bounds": image.bounds,
                }));
            }
            Ok(json!({ "images": images }))
        }
        Step::FillTemplate { label, row } => {
            session.fill_template(row)?;
            session.add_undo_step(label)?;
            Ok(json!({ "filled": row.len() }))
        }
        Step::ExportBatch {
            page,
            node,
            rows,
            max_dimension,
        } => {
            let (page, node) = session_project(session)?.resolve_region(page, node.as_deref())?;
            let sizing =
                ExportSizing::MaxDimension(f64::from((*max_dimension).min(MAX_RENDER_DIMENSION)));
            let images: Vec<_> = session
                .batch_export(rows, node.unwrap_or(page), ExportEncoding::Png, sizing)
                .into_iter()
                .enumerate()
                .map(|(row, image)| match image {
                    Ok(image) => json!({
                        "row": row,
                        "ok": true,
                        "png_b64": base64::engine::general_purpose::STANDARD.encode(&image.bytes),
                        "width": image.width,
                        "height": image.height,
                        "bounds": [
                            image.bounds.min_x,
                            image.bounds.min_y,
                            image.bounds.width(),
                            image.bounds.height(),
                        ],
                    }),
                    Err(error) => json!({
                        "row": row,
                        "ok": false,
                        "error": project_relative(&format!("{error:#}"), work_dir),
                    }),
                })
                .collect();
            Ok(json!({ "images": images }))
        }
        Step::Changeset { contents, ops } => {
            let project = session_project(session)?;
            project.save()?;
            let files = fanta_headless::changeset(project.loaded_hashes(), project.root())?;
            let mut listed = Vec::with_capacity(files.len());
            for file in files {
                let mut entry = serde_json::to_value(&file)?;
                if *contents && file.sha256.is_some() {
                    let bytes = std::fs::read(project.root().join(&file.path))?;
                    entry["content_b64"] =
                        json!(base64::engine::general_purpose::STANDARD.encode(bytes));
                }
                listed.push(entry);
            }
            let mut result = json!({ "files": listed });
            if *ops {
                result["ops"] = serde_json::to_value(project.journal())?;
            }
            Ok(result)
        }
    }
}

fn session_project(session: &mut DesignSession) -> anyhow::Result<&mut HeadlessProject> {
    session
        .project_mut()
        .context("the run's session holds no project")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(value: serde_json::Value) -> RunRequest {
        serde_json::from_value(value).expect("the request parses")
    }

    #[test]
    fn a_review_run_parses_every_step_of_the_contract() {
        let parsed = request(json!({
            "request_id": "rev_1",
            "deadline_ms": 120000,
            "source": {
                "kind": "github",
                "repo": "acme/site",
                "sha": "0123456789abcdef0123456789abcdef01234567",
                "path": "design",
                "token": "ghs_secret",
                "overlay": {"files": [
                    {"path": "pages/home/page.fnx", "content_b64": "PFBhZ2UvPg=="},
                    {"path": "pages/old/page.fnx", "deleted": true}
                ]}
            },
            "steps": [
                {"step": "inspect"},
                {"step": "create_page", "name": "Review"},
                {"step": "apply", "page": {"created": 0}, "label": "Add a frame", "ops": [
                    {"op": "create_node", "node_type": "frame", "x": 0, "y": 0, "width": 10, "height": 10}
                ]},
                {"step": "add_comments", "label": "AI Review", "comments": [
                    {"page": 0, "node": "n_01J0000000000000000000000A", "text": "**Contrast**\n\nToo low.",
                     "author": "Fanta Review", "severity": "major", "category": "accessibility"}
                ]},
                {"step": "project", "page": {"index": 0}},
                {"step": "render", "targets": [{"id": "home", "page": {"index": 0}}]},
                {"step": "fill_template", "label": "Fill in", "row": {"name": "Ada", "photo": "assets/ada.png"}},
                {"step": "export_batch", "page": {"index": 0}, "rows": [{"name": "Ada"}, {"name": "Grace"}]},
                {"step": "changeset", "contents": true, "ops": true}
            ]
        }));
        let names: Vec<_> = parsed.steps.iter().map(Step::name).collect();
        assert_eq!(
            names,
            [
                "inspect",
                "create_page",
                "apply",
                "add_comments",
                "project",
                "render",
                "fill_template",
                "export_batch",
                "changeset"
            ]
        );
        assert!(matches!(parsed.steps[2], Step::Apply { commit: true, .. }));
        assert!(matches!(
            parsed.steps[7],
            Step::ExportBatch {
                max_dimension: MAX_RENDER_DIMENSION,
                node: None,
                ..
            }
        ));
        assert!(matches!(
            parsed.steps[4],
            Step::Project {
                depth: 8,
                limit: 50,
                ..
            }
        ));
        validate(&parsed).expect("the request is valid");
        assert!(!format!("{parsed:?}").contains("ghs_secret"));
    }

    #[test]
    fn unknown_steps_and_fields_are_refused() {
        for value in [
            json!({"step": "publish"}),
            json!({"step": "inspect", "page": 0}),
            json!({"step": "render", "targets": [], "format": "jpeg"}),
        ] {
            assert!(
                serde_json::from_value::<Step>(value.clone()).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn validation_bounds_deadlines_renders_and_overlays() {
        let base = json!({
            "request_id": "r",
            "deadline_ms": 1000,
            "source": {"kind": "dir", "dir": "/tmp/project"},
            "steps": [{"step": "inspect"}]
        });
        let code =
            |value: serde_json::Value| validate(&request(value)).map_err(|error| error.error.code);
        assert_eq!(code(base.clone()), Ok(()));

        let mut late = base.clone();
        late["deadline_ms"] = json!(MAX_DEADLINE_MS + 1);
        assert_eq!(code(late), Err(ErrorCode::BadRequest));

        let mut wide = base.clone();
        wide["steps"] = json!([{"step": "render", "targets": (0..9)
            .map(|index| json!({"id": index.to_string(), "page": {"index": 0}}))
            .collect::<Vec<_>>()}]);
        assert_eq!(code(wide), Err(ErrorCode::BadRequest));

        let mut ambiguous = base.clone();
        ambiguous["source"] = json!({"kind": "github", "repo": "a/b", "sha": "0123456789abcdef0123456789abcdef01234567", "token": "t",
            "overlay": {"files": [{"path": "fanta.json", "content_b64": "e30=", "deleted": true}]}});
        assert_eq!(code(ambiguous), Err(ErrorCode::BadRequest));

        let mut large = base.clone();
        large["source"] = json!({"kind": "github", "repo": "a/b", "sha": "0123456789abcdef0123456789abcdef01234567", "token": "t",
            "overlay": {"files": [{"path": "big.bin",
                "content_b64": "A".repeat(MAX_OVERLAY_BYTES / 3 * 4 + 8)}]}});
        assert_eq!(code(large), Err(ErrorCode::PayloadTooLarge));

        let mut long = base.clone();
        long["steps"] = json!(vec![json!({"step": "inspect"}); MAX_STEPS + 1]);
        assert_eq!(code(long), Err(ErrorCode::BadRequest));

        let github = |repo: &str, sha: &str, path: &str, overlay_path: &str| {
            let mut value = base.clone();
            value["source"] = json!({"kind": "github", "repo": repo, "sha": sha, "path": path,
                "token": "t", "overlay": {"files": [{"path": overlay_path, "content_b64": "e30="}]}});
            code(value)
        };
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(github("acme/site", sha, "design", "pages/a.fnx"), Ok(()));
        for (repo, sha, path, overlay_path) in [
            ("acme", sha, "", "a.fnx"),
            ("acme/site/extra", sha, "", "a.fnx"),
            ("../site", sha, "", "a.fnx"),
            ("acme/site", "0123456", "", "a.fnx"),
            ("acme/site", &"g".repeat(40), "", "a.fnx"),
            ("acme/site", sha, "../other", "a.fnx"),
            ("acme/site", sha, "/abs", "a.fnx"),
            ("acme/site", sha, "", "../../app/x"),
            ("acme/site", sha, "", "/etc/x"),
            ("acme/site", sha, "", ""),
        ] {
            assert_eq!(
                github(repo, sha, path, overlay_path),
                Err(ErrorCode::BadRequest),
                "{repo} {sha} {path} {overlay_path}"
            );
        }
    }

    #[test]
    fn a_review_run_answers_every_step_on_a_real_project() {
        use fanta_doc::{
            CanvasNode, Doc, GroupNode, NodeData, Operation, Transform2D, VectorNode, color::Color,
        };
        let mut doc = Doc::new();
        let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page.name = "Home".into();
        let page_id = page.id;
        doc.apply(Operation::create_node(page)).expect("page");
        doc.add_page(page_id);
        let mut card = CanvasNode::new(NodeData::Vector(VectorNode::rect_solid(
            0.0,
            0.0,
            120.0,
            80.0,
            Color::WHITE,
        )));
        card.name = "Card".into();
        card.parent = Some(page_id);
        card.transform = Transform2D::translation(10.0, 10.0);
        let card_id = card.id;
        doc.apply(Operation::create_node(card)).expect("card");
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &Default::default())
            .expect("write the project");

        let response = run_in(
            &request(json!({
                "request_id": "rev_2",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory.path()},
                "steps": [
                    {"step": "inspect"},
                    {"step": "add_comments", "label": "AI Review", "comments": [
                        {"page": 0, "node": card_id.to_string(), "text": "Too faint",
                         "author": "Fanta Review", "severity": "minor", "category": "color"}
                    ]},
                    {"step": "project", "page": {"index": 0}},
                    {"step": "render", "targets": [
                        {"id": "home", "page": {"index": 0}, "max_dimension": 200}
                    ]},
                    {"step": "changeset", "contents": true, "ops": true}
                ]
            })),
            directory.path(),
        )
        .expect("the run answers");
        assert!(
            response.results.iter().all(|result| result.ok),
            "{:?}",
            response.results
        );
        assert_eq!(response.source.project_id, Some(doc.id.to_string()));
        let result = |index: usize| {
            response.results[index]
                .result
                .clone()
                .expect("a successful step has a result")
        };
        assert_eq!(result(0)["pages"][0]["name"], "Home");
        assert_eq!(result(1)["comments"][0]["ok"], true);
        assert_eq!(result(2)["nodes"][0]["id"], card_id.to_string());
        let image = &result(3)["images"][0];
        assert_eq!(image["target_id"], "home");
        let png = base64::engine::general_purpose::STANDARD
            .decode(image["png_b64"].as_str().expect("png_b64"))
            .expect("base64");
        assert!(png.starts_with(b"\x89PNG"));
        let changeset = result(4);
        let page_file = changeset["files"]
            .as_array()
            .expect("files")
            .iter()
            .find(|file| file["path"] == "pages/home/page.fnx")
            .expect("the commented page changed");
        assert_eq!(page_file["status"], "modified");
        let source = base64::engine::general_purpose::STANDARD
            .decode(page_file["content_b64"].as_str().expect("content_b64"))
            .expect("base64");
        assert!(String::from_utf8_lossy(&source).contains("Too faint"));
        assert_eq!(changeset["ops"][0]["op"], "set_meta");
    }

    #[test]
    fn a_generation_run_applies_ops_and_returns_the_changeset() {
        use fanta_doc::{CanvasNode, Doc, GroupNode, NodeData, Operation};
        let mut doc = Doc::new();
        let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page.name = "Home".into();
        let page_id = page.id;
        doc.apply(Operation::create_node(page)).expect("page");
        doc.add_page(page_id);
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &Default::default())
            .expect("write the project");

        let response = run_in(
            &request(json!({
                "request_id": "gen_1",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory.path()},
                "steps": [
                    {"step": "create_page", "name": "Landing"},
                    {"step": "apply", "page": {"created": 0}, "label": "Draft the hero", "ops": [
                        {"op": "create_node", "node_type": "frame", "name": "Hero",
                         "x": 0, "y": 0, "width": 1440, "height": 640},
                        {"op": "create_node", "node_type": "text", "text": "Ship faster",
                         "x": 80, "y": 80, "width": 600, "height": 80}
                    ]},
                    {"step": "apply", "label": "Checked only", "commit": false, "ops": [
                        {"op": "create_node", "node_type": "rectangle",
                         "x": 0, "y": 0, "width": 10, "height": 10}
                    ]},
                    {"step": "changeset", "contents": true, "ops": true}
                ]
            })),
            directory.path(),
        )
        .expect("the run answers");
        assert!(
            response.results.iter().all(|result| result.ok),
            "{:?}",
            response.results
        );
        let result = |index: usize| {
            response.results[index]
                .result
                .clone()
                .expect("a successful step has a result")
        };
        let created_page = result(0)["page"]["id"].clone();
        let applied = result(1);
        assert_eq!(applied["applied"], true, "{applied}");
        assert_eq!(applied["created"].as_array().map(Vec::len), Some(2));
        assert_eq!(result(2)["applied"], true);
        let changeset = result(3);
        let files = changeset["files"].as_array().expect("files");
        let landing = files
            .iter()
            .find(|file| {
                file["status"] == "added"
                    && file["path"]
                        .as_str()
                        .is_some_and(|path| path.ends_with("/page.fnx"))
            })
            .expect("the created page is a new source");
        let source = base64::engine::general_purpose::STANDARD
            .decode(landing["content_b64"].as_str().expect("content_b64"))
            .expect("base64");
        let source = String::from_utf8_lossy(&source);
        assert!(
            source.contains("Hero") && source.contains("Ship faster"),
            "{source}"
        );
        let operations = changeset["ops"].as_array().expect("ops");
        assert!(
            operations
                .iter()
                .any(|operation| operation["op"] == "create_node"),
            "the journal carries the applied ops"
        );
        assert!(created_page.is_string());
    }

    #[test]
    fn engine_info_advertises_apply_and_the_design_op_capabilities() {
        let info = EngineInfo::current();
        assert!(
            info.capabilities
                .iter()
                .any(|capability| capability == "step:apply")
        );
        for capability in fanta_design_ops::DESIGN_OP_CAPABILITIES {
            assert!(
                info.capabilities.iter().any(|listed| listed == capability),
                "{capability}"
            );
        }
    }

    #[test]
    fn a_template_run_fills_a_row_and_exports_one_image_per_row() {
        use fanta_doc::{CanvasNode, Doc, GroupNode, NodeData, Operation};
        let mut doc = Doc::new();
        let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page.name = "Card".into();
        let page_id = page.id;
        doc.apply(Operation::create_node(page)).expect("page");
        doc.add_page(page_id);
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &Default::default())
            .expect("write the project");

        let response = run_in(
            &request(json!({
                "request_id": "tpl_1",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory.path()},
                "steps": [
                    {"step": "apply", "label": "Greeting", "ops": [
                        {"op": "create_node", "node_type": "text", "text": "Hi {{name}}",
                         "x": 0, "y": 0, "width": 200, "height": 40}
                    ]},
                    {"step": "export_batch", "page": {"index": 0}, "max_dimension": 256,
                     "rows": [{"name": "Ada"}, {"name": "Grace Hopper"}, {"": "no key"}]},
                    {"step": "fill_template", "label": "Fill in", "row": {"name": "Ada"}},
                    {"step": "changeset", "contents": true, "ops": true}
                ]
            })),
            directory.path(),
        )
        .expect("the run answers");
        assert!(
            response.results.iter().all(|result| result.ok),
            "{:?}",
            response.results
        );
        let result = |index: usize| {
            response.results[index]
                .result
                .clone()
                .expect("a successful step has a result")
        };
        let batch = result(1);
        let images = batch["images"].as_array().expect("images");
        assert_eq!(images.len(), 3);
        assert_eq!(images[0]["ok"], true, "{}", images[0]);
        assert_eq!(images[1]["ok"], true, "{}", images[1]);
        assert_eq!(images[2]["ok"], false, "an empty key fails only its row");
        assert_ne!(images[0]["png_b64"], images[1]["png_b64"]);
        assert!(
            images[0]["width"]
                .as_u64()
                .is_some_and(|width| width <= 256)
        );

        assert_eq!(result(2)["filled"], 1);
        let changeset = result(3);
        let operations = changeset["ops"].as_array().expect("ops");
        assert!(
            operations
                .iter()
                .any(|operation| operation["op"] == "create_variable"),
            "the filled row is in the journal the app replays"
        );
        let page_source = changeset["files"]
            .as_array()
            .expect("files")
            .iter()
            .find(|file| {
                file["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with("/page.fnx"))
            })
            .and_then(|file| file["content_b64"].as_str())
            .map(|content| {
                base64::engine::general_purpose::STANDARD
                    .decode(content)
                    .expect("base64")
            })
            .expect("the page source");
        assert!(
            String::from_utf8_lossy(&page_source).contains("{{name}}"),
            "the source keeps its token"
        );
        let capabilities = EngineInfo::current().capabilities;
        for step in ["step:fill_template", "step:export_batch"] {
            assert!(capabilities.iter().any(|listed| listed == step), "{step}");
        }
    }

    #[test]
    fn an_export_batch_takes_one_to_eight_rows() {
        let batch = |rows: usize| {
            request(json!({
                "request_id": "tpl_2",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": "/tmp/project"},
                "steps": [{"step": "export_batch", "page": {"index": 0},
                           "rows": vec![json!({"name": "Ada"}); rows]}]
            }))
        };
        assert!(validate(&batch(1)).is_ok());
        assert!(validate(&batch(MAX_BATCH_ROWS)).is_ok());
        for rows in [0, MAX_BATCH_ROWS + 1] {
            let error = validate(&batch(rows)).expect_err("out of range");
            assert_eq!(error.error.code, ErrorCode::BadRequest);
        }
    }

    #[test]
    fn errors_serialize_with_their_contract_codes() {
        let error = EngineError::new(ErrorCode::SchemaTooNew, "saved by a newer Fanta");
        assert_eq!(
            serde_json::to_value(&error).expect("errors serialize"),
            json!({"error": {"code": "schema_too_new", "message": "saved by a newer Fanta"}})
        );
        assert_eq!(error.error.code.status(), 409);
    }

    /// A page holding one text layer set in `font_family`, written as a project.
    fn text_project(font_family: &str) -> tempfile::TempDir {
        use fanta_doc::{CanvasNode, Doc, GroupNode, NodeData, Operation, TextNode};
        let mut doc = Doc::new();
        let mut page = CanvasNode::new(NodeData::Group(GroupNode::default()));
        page.name = "Home".into();
        let page_id = page.id;
        doc.apply(Operation::create_node(page)).expect("page");
        doc.add_page(page_id);
        let mut text = TextNode::new("Hello", 120.0, 24.0);
        text.style.font_family = font_family.into();
        let mut label = CanvasNode::new(NodeData::Text(text));
        label.parent = Some(page_id);
        doc.apply(Operation::create_node(label)).expect("text");
        let directory = tempfile::tempdir().expect("project directory");
        fanta_format::write_project_tree(directory.path(), &doc, &Default::default())
            .expect("write the project");
        directory
    }

    fn inspect(directory: &Path) -> Result<RunResponse, EngineError> {
        run_in(
            &request(json!({
                "request_id": "r",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory},
                "steps": [{"step": "inspect"}]
            })),
            directory,
        )
    }

    #[test]
    fn a_project_saved_by_a_newer_fanta_answers_schema_too_new() {
        let directory = text_project("Inter");
        let manifest_path = directory.path().join("fanta.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).expect("read")).expect("json");
        manifest["schema_version"] = json!(fanta_doc::SCHEMA_VERSION + 1);
        std::fs::write(&manifest_path, manifest.to_string()).expect("write");
        let error = inspect(directory.path()).expect_err("refused");
        assert_eq!(error.error.code, ErrorCode::SchemaTooNew, "{error}");
    }

    #[test]
    fn the_response_names_the_fonts_renders_substitute() {
        // Adobe Clean is Adobe's own UI face, never installed on a build
        // machine; it renders with the bundled Source substitute.
        let directory = text_project("Adobe Clean");
        let fonts = inspect(directory.path()).expect("run").source.fonts;
        assert_eq!(fonts.missing, ["Adobe Clean"]);
        let [substitution] = fonts.substituted.as_slice() else {
            panic!("one substitution: {fonts:?}");
        };
        assert_eq!(substitution.family, "Adobe Clean");
        assert!(substitution.used.starts_with("Source"), "{substitution:?}");
    }

    /// Spec 0015 Q3: two runs can overlap on one instance, so a run keeps the
    /// project's fonts to its own text instead of registering them for the
    /// process, where they would reach the other run's text. The run measures,
    /// draws and saves its text in them as the editor does, and the fonts
    /// another open project registered reach none of its text.
    #[test]
    fn a_run_sets_text_in_the_project_fonts_without_registering_them() {
        const FAMILY: &str = "Fanta Project Fixture";
        let with_fonts = || {
            let directory = text_project(FAMILY);
            let fonts = directory.path().join("fonts");
            std::fs::create_dir(&fonts).expect("fonts folder");
            std::fs::write(
                fonts.join("Fixture.ttf"),
                include_bytes!("../../fanta-text/tests/fixtures/FantaProjectFixture.ttf"),
            )
            .expect("the font file");
            directory
        };
        // The id and saved size of the project's text layer.
        let label = |directory: &Path| {
            let (doc, _) = fanta_format::read_project_tree(directory).expect("read the project");
            doc.scene
                .roots()
                .iter()
                .flat_map(|root| doc.scene.descendants_of(*root))
                .find_map(|id| match &doc.scene.get(id)?.data {
                    fanta_doc::NodeData::Text(text) => Some((id.to_string(), text.local_size)),
                    _ => None,
                })
                .expect("the text layer")
        };
        let hug = |id: &str| json!([{"op": "set_text_style", "id": id, "sizing": "auto_width"}]);
        let run = |directory: &Path| {
            let (id, _) = label(directory);
            let response = run_in(
                &request(json!({
                    "request_id": "r",
                    "deadline_ms": 60000,
                    "source": {"kind": "dir", "dir": directory},
                    "steps": [
                        {"step": "apply", "label": "Hug the text", "ops": hug(&id)},
                        {"step": "render", "targets": [{"id": "home", "page": {"index": 0}}]},
                        {"step": "changeset"}
                    ]
                })),
                directory,
            )
            .expect("the run answers");
            let [apply, render, _] = response.results.as_slice() else {
                panic!("three steps: {:?}", response.results);
            };
            assert!(
                response.results.iter().all(|result| result.ok),
                "{:?}",
                response.results
            );
            assert_eq!(apply.result.as_ref().expect("applied")["applied"], true);
            let image = &render.result.as_ref().expect("a rendered image")["images"][0];
            let png = base64::engine::general_purpose::STANDARD
                .decode(image["png_b64"].as_str().expect("png_b64"))
                .expect("base64");
            assert!(png.starts_with(b"\x89PNG"));
            response
        };
        // An unused resolver's epoch moves only with the project font registry.
        let registry = fanta_text::FontResolver::new();
        let before = registry.generation();

        let project = with_fonts();
        let response = run(project.path());
        assert_eq!(
            registry.generation(),
            before,
            "the run registered project fonts"
        );
        assert!(
            response.source.fonts.missing.is_empty(),
            "{:?}",
            response.source.fonts
        );
        assert!(
            response.source.warnings.is_empty(),
            "{:?}",
            response.source.warnings
        );

        // The editor registers the fonts of the project it opens.
        let edited = with_fonts();
        let mut editor = HeadlessProject::open(edited.path()).expect("open");
        let ops: Vec<fanta_design_ops::DesignOp> =
            serde_json::from_value(hug(&label(edited.path()).0)).expect("ops");
        assert_eq!(
            editor
                .apply(None, "Hug the text", &ops, true)
                .expect("apply")["applied"],
            true
        );
        editor.save().expect("save");
        let without_fonts = text_project(FAMILY);
        let substituted = run(without_fonts.path());
        assert_eq!(
            substituted.source.fonts.missing,
            [FAMILY],
            "a run takes no font another open project registered"
        );
        drop(editor);

        let saved = label(project.path()).1;
        assert_eq!(
            saved,
            label(edited.path()).1,
            "the run saves the size the editor gives the text"
        );
        assert_ne!(
            saved,
            label(without_fonts.path()).1,
            "the text's size depends on its font"
        );
    }

    #[test]
    fn validation_refuses_an_overlay_inside_the_snapshot_store() {
        for path in [".fanta/history.git/config", "pages/.git/config"] {
            let error = validate(&request(json!({
                "request_id": "r",
                "deadline_ms": 1000,
                "source": {
                    "kind": "github",
                    "repo": "acme/site",
                    "sha": "0123456789abcdef0123456789abcdef01234567",
                    "token": "t",
                    "overlay": {"files": [{"path": path, "content_b64": "eA=="}]}
                },
                "steps": [{"step": "inspect"}]
            })))
            .expect_err("refused");
            assert_eq!(error.error.code, ErrorCode::BadRequest, "{path}: {error}");
        }
    }

    #[test]
    fn a_run_that_saves_takes_no_snapshot() {
        let directory = text_project("Inter");
        let response = run_in(
            &request(json!({
                "request_id": "r",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory.path()},
                "steps": [
                    {"step": "create_page", "name": "Landing"},
                    {"step": "changeset"}
                ]
            })),
            directory.path(),
        )
        .expect("the run answers");
        assert!(
            response.results.iter().all(|result| result.ok),
            "{:?}",
            response.results
        );
        assert!(
            !directory.path().join(".fanta").exists(),
            "the engine is stateless: a save must not create a snapshot store"
        );
    }

    // The worker runs on Linux only, and the stripping reads Unix paths.
    #[cfg(unix)]
    #[test]
    fn errors_do_not_name_the_private_checkout() {
        let directory = tempfile::tempdir().expect("project directory");
        let location = directory.path().to_string_lossy().into_owned();
        let resolved = directory
            .path()
            .canonicalize()
            .expect("resolve")
            .to_string_lossy()
            .into_owned();

        let error = inspect(directory.path()).expect_err("an empty folder is no project");
        assert_eq!(error.error.code, ErrorCode::ProjectLoadFailed, "{error}");
        let message = &error.error.message;
        assert!(
            !message.contains(&location) && !message.contains(&resolved),
            "{message}"
        );
    }

    // The worker runs on Linux only, and the stripping reads Unix paths.
    #[cfg(unix)]
    #[test]
    fn caller_messages_drop_the_checkout_root_and_nothing_else() {
        let message =
            |text: &str, root: &str| caller_message(&anyhow::anyhow!("{text}"), Path::new(root));
        let root = "/tmp/x/project";
        for (text, expected) in [
            (
                "reading /tmp/x/project/pages/a.svg: denied",
                "reading pages/a.svg: denied",
            ),
            (
                "at path \"/tmp/x/project/.fanta-transaction\"",
                "at path \".fanta-transaction\"",
            ),
            (
                "project at /tmp/x/project: not found",
                "project at the project folder: not found",
            ),
            (
                "in /tmp/x/project/: not found",
                "in the project folder: not found",
            ),
            (
                "`a` is outside /tmp/x/project",
                "`a` is outside the project folder",
            ),
            (
                "not a project: /tmp/x/project.",
                "not a project: the project folder.",
            ),
            // Another folder whose name starts or ends the same way is not the checkout.
            ("reading /tmp/x/project-x/a", "reading /tmp/x/project-x/a"),
            (
                "reading /tmp/x/project.bak/a",
                "reading /tmp/x/project.bak/a",
            ),
            (
                "reading /data/tmp/x/project/a",
                "reading /data/tmp/x/project/a",
            ),
        ] {
            assert_eq!(message(text, root), expected);
            assert_eq!(message(text, "/tmp/x/project/"), expected, "trailing slash");
        }
        // A root that is not absolute names nothing worth hiding, and
        // replacing it would eat ordinary text.
        for root in [".", "", "project", "/"] {
            assert_eq!(
                message("reading ./a.b/project: no", root),
                "reading ./a.b/project: no"
            );
        }
    }

    // The worker runs on Linux only, and the stripping reads Unix paths.
    #[cfg(unix)]
    #[test]
    fn row_errors_do_not_name_the_private_checkout() {
        use fanta_api::{NodeKind, Placeholder};
        let directory = text_project("Inter");
        let pixel = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
            .expect("a one-pixel png");
        {
            let mut session = DesignSession::open_project(directory.path()).expect("open");
            let page = session.active_page().expect("page");
            let photo = session
                .create_node(page, NodeKind::Image(pixel.clone()))
                .expect("photo");
            session.set_name(photo, "photo").expect("name");
            session
                .set_placeholder(photo, Some(Placeholder::default()))
                .expect("placeholder");
            session.add_undo_step("Template").expect("commit");
            session.save().expect("save");
        }
        // An image that exists, but outside the checkout.
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("photo.png"), &pixel).expect("outside image");
        let escaping = pathdiff(outside.path(), directory.path()).join("photo.png");

        let response = run_in(
            &request(json!({
                "request_id": "r",
                "deadline_ms": 60000,
                "source": {"kind": "dir", "dir": directory.path()},
                "steps": [{"step": "export_batch", "page": {"index": 0}, "max_dimension": 64,
                           "rows": [{"photo": escaping}]}]
            })),
            directory.path(),
        )
        .expect("the run answers");
        let text = serde_json::to_string(&response).expect("serialize");
        assert!(text.contains("is outside the project folder"), "{text}");
        let location = directory.path().canonicalize().expect("resolve");
        assert!(!text.contains(&*location.to_string_lossy()), "{text}");
        assert!(
            !text.contains(&*directory.path().to_string_lossy()),
            "{text}"
        );
    }

    /// `../<name>` from one temporary directory to its sibling.
    fn pathdiff(target: &Path, from: &Path) -> PathBuf {
        assert_eq!(target.parent(), from.parent(), "siblings");
        Path::new("..").join(target.file_name().expect("name"))
    }
}
