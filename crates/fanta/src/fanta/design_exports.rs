//! Design › Export Website and Export Code (specs 0016 and 0017): the design
//! on the active canvas, unsaved edits included, written into the project's
//! git-ignored `exports/`. They live in the app crate because the editor
//! layer may not depend on the exporters in the hosts layer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use anyhow::Context as _;
use fanta_actions::fanta::{ExportCode, ExportWebsite};
use fanta_doc::{AssetId, Doc};
use fanta_site::{EmbeddedFace, FontSource, SiteOptions};
use fig_viewer::FigView;
use gpui::{App, AppContext as _, Context, TaskExt as _};
use workspace::{Toast, Workspace, notifications::NotificationId};

/// Until spec 0016 Q1 decides how the app ships the runtime, Export Website
/// reads a built fanta-runtime package from this folder.
const RUNTIME_DIRECTORY_VARIABLE: &str = "FANTA_RUNTIME_DIR";
const EXPORTS_DIRECTORY: &str = "exports";

/// Output folders an export is writing. A second export into one would read
/// and remove files the first is still writing.
static EXPORTS_IN_FLIGHT: LazyLock<Mutex<BTreeSet<PathBuf>>> = LazyLock::new(Default::default);

/// One export's claim on its output folder, released when the export ends,
/// however it ends.
struct ExportInFlight(PathBuf);

impl ExportInFlight {
    fn claim(output: &Path) -> Option<Self> {
        let mut running = EXPORTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        running
            .insert(output.to_path_buf())
            .then(|| Self(output.to_path_buf()))
    }
}

impl Drop for ExportInFlight {
    fn drop(&mut self) {
        EXPORTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

pub(crate) fn register(workspace: &mut Workspace) {
    workspace
        .register_action(|workspace, _: &ExportWebsite, _, cx| export_website(workspace, cx))
        .register_action(|workspace, _: &ExportCode, _, cx| export_code(workspace, cx));
}

fn export_website(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let notice = NotificationId::unique::<ExportWebsite>();
    let prepared = current_design(workspace, cx).and_then(|design| {
        let runtime = std::env::var_os(RUNTIME_DIRECTORY_VARIABLE).with_context(|| {
            format!("set {RUNTIME_DIRECTORY_VARIABLE} to a built fanta-runtime package")
        })?;
        Ok((design, PathBuf::from(runtime)))
    });
    let ((doc, assets, project), runtime) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            workspace.show_toast(
                Toast::new(notice, format!("Could not export the website: {error:#}")),
                cx,
            );
            return;
        }
    };
    let folder = Path::new(EXPORTS_DIRECTORY).join("website");
    let output = project.join(&folder);
    let Some(in_flight) = ExportInFlight::claim(&output) else {
        workspace.show_toast(
            Toast::new(
                notice,
                format!(
                    "Could not export the website: an export into {} is still running",
                    output.display()
                ),
            ),
            cx,
        );
        return;
    };
    workspace.show_toast(
        Toast::new(
            notice.clone(),
            format!("Exporting the website to {}…", output.display()),
        ),
        cx,
    );
    let export = cx.background_spawn({
        let output = output.clone();
        async move {
            let _in_flight = in_flight;
            // A project from someone else can link exports/ out of the project.
            fanta_site::refuse_links(&project, &folder)?;
            let runtime_assets = fanta_site::RuntimeAssets::read(&runtime).with_context(|| {
                format!(
                    "{RUNTIME_DIRECTORY_VARIABLE} must point at a built fanta-runtime package (looked in {})",
                    runtime.display()
                )
            })?;
            let site = fanta_site::hosting::site_directory(&output)?;
            let report = fanta_site::export_document(
                doc,
                Arc::unwrap_or_clone(assets),
                &project,
                &site,
                &runtime_assets,
                &site_options(),
            )?;
            fanta_site::hosting::write_hosting_files(&output)?;
            anyhow::Ok(report)
        }
    });
    cx.spawn(async move |workspace, cx| {
        let exported = export.await;
        workspace.update(cx, |workspace, cx| {
            let message = match exported {
                Ok(report) => {
                    reveal(&output, cx);
                    format!(
                        "Exported the website to {}. Visitors need a password: set \
                         FANTA_SITE_PASSWORD on your host before you deploy, as README.md there \
                         explains. To preview it, run FANTA_SITE_PASSWORD='a long passphrase' \
                         node serve.mjs in that folder.{}",
                        output.display(),
                        substituted_fonts(&report.fonts)
                    )
                }
                Err(error) => format!("Could not export the website: {error:#}"),
            };
            workspace.show_toast(Toast::new(notice, message), cx);
        })
    })
    // silent: only a closed workspace fails here, and it has no one left to tell.
    .detach_and_log_err(cx);
}

fn export_code(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let notice = NotificationId::unique::<ExportCode>();
    let (doc, assets, project) = match current_design(workspace, cx) {
        Ok(design) => design,
        Err(error) => {
            workspace.show_toast(
                Toast::new(notice, format!("Could not export code: {error:#}")),
                cx,
            );
            return;
        }
    };
    let folder = Path::new(EXPORTS_DIRECTORY).join("code");
    let output = project.join(&folder);
    let Some(in_flight) = ExportInFlight::claim(&output) else {
        workspace.show_toast(
            Toast::new(
                notice,
                format!(
                    "Could not export code: an export into {} is still running",
                    output.display()
                ),
            ),
            cx,
        );
        return;
    };
    workspace.show_toast(
        Toast::new(
            notice.clone(),
            format!("Exporting code to {}…", output.display()),
        ),
        cx,
    );
    let export = cx.background_spawn({
        let output = output.clone();
        async move {
            let _in_flight = in_flight;
            // A project from someone else can link exports/ out of the project.
            fanta_site::refuse_links(&project, &folder)?;
            let document =
                fanta_headless::HeadlessDocument::new(doc, Arc::unwrap_or_clone(assets));
            fanta_site::code::export_code(
                &document,
                &project,
                &output,
                &BTreeSet::from([fanta_codegen::Target::Web, fanta_codegen::Target::Native]),
                &site_options(),
            )
        }
    });
    cx.spawn(async move |workspace, cx| {
        let exported = export.await;
        workspace.update(cx, |workspace, cx| match exported {
            Ok(report) => {
                reveal(&output, cx);
                let toast = Toast::new(notice, code_summary(&output, &report));
                #[cfg(not(feature = "mac_app_store"))]
                let toast = toast.on_click("Open in Terminal", open_in_terminal(output));
                workspace.show_toast(toast, cx);
            }
            Err(error) => workspace.show_toast(
                Toast::new(notice, format!("Could not export code: {error:#}")),
                cx,
            ),
        })
    })
    // silent: only a closed workspace fails here, and it has no one left to tell.
    .detach_and_log_err(cx);
}

/// The design on the active canvas as it is now, and its project folder.
fn current_design(
    workspace: &Workspace,
    cx: &App,
) -> anyhow::Result<(Doc, Arc<BTreeMap<AssetId, Vec<u8>>>, PathBuf)> {
    let view = workspace
        .active_item_as::<FigView>(cx)
        .context("open the design's canvas first")?;
    let item = view.read(cx).item().read(cx);
    let project = item
        .project_root()
        .context("save the design as a Fanta project first")?
        .to_path_buf();
    let document = item.document().context("the design is still loading")?;
    Ok((
        document.doc.clone_for_persist(),
        document.raw_assets.clone(),
        project,
    ))
}

/// Fonts as the canvas has them: the editor downloads the open-licensed
/// families a design uses when it opens it, as the exporters' CLIs do.
fn site_options() -> SiteOptions {
    SiteOptions {
        download_fonts: true,
        ..SiteOptions::default()
    }
}

fn reveal(folder: &Path, cx: &App) {
    // The test platform cannot reveal paths.
    if !cfg!(test) {
        cx.reveal_path(folder);
    }
}

fn code_summary(output: &Path, report: &fanta_site::code::CodeReport) -> String {
    let changes = |changes: &fanta_site::code::Changes| {
        format!(
            "{} added, {} changed, {} removed",
            changes.added.len(),
            changes.changed.len(),
            changes.removed.len()
        )
    };
    let mut message = format!(
        "Exported code to {}. Components: {}. Screens: {}.",
        output.display(),
        changes(&report.components),
        changes(&report.screens)
    );
    if !report.kept.is_empty() {
        message.push_str(&format!(
            " Kept the files you edited since the last export: {}.",
            report.kept.join(", ")
        ));
    }
    message.push_str(&format!(
        " Findings: {}, listed in {}.",
        report.findings.len(),
        fanta_codegen::MANIFEST_FILE
    ));
    for warning in &report.warnings {
        message.push(' ');
        message.push_str(warning);
    }
    message.push_str(&substituted_fonts(&report.fonts));
    message
}

fn substituted_fonts(fonts: &[EmbeddedFace]) -> String {
    fonts
        .iter()
        .filter_map(|face| match &face.source {
            FontSource::Substituted { family } => Some(format!(
                " {} {} renders with {family}.",
                face.family, face.weight
            )),
            _ => None,
        })
        .collect()
}

#[cfg(not(feature = "mac_app_store"))]
fn open_in_terminal(directory: PathBuf) -> impl Fn(&mut gpui::Window, &mut App) + 'static {
    move |window, cx| {
        window.dispatch_action(
            Box::new(workspace::OpenTerminal {
                working_directory: directory.clone(),
                local: false,
            }),
            cx,
        )
    }
}

#[cfg(all(test, not(feature = "mac_app_store")))]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::Duration;

    use fanta_actions::fanta::{ExportCode, ExportWebsite};
    use fanta_doc::{
        CanvasNode, Color, ComponentDef, ComponentId, Doc, Fill, GroupNode, NodeData, NodeId,
        Operation,
    };
    use fig_viewer::FigView;
    use gpui::{Entity, Focusable as _, MenuItem, TestAppContext, VisualTestContext};
    use project::Project;
    use settings::SettingsStore;
    use terminal_view::{TerminalView, terminal_panel::TerminalPanel};
    use workspace::{
        AppState, MultiWorkspace, Panel as _, Workspace, notifications::NotificationId,
    };

    use super::{ExportInFlight, RUNTIME_DIRECTORY_VARIABLE, open_in_terminal, register};
    use crate::fanta::{app_menus, initialize_panels};

    #[test]
    fn a_folder_takes_one_export_at_a_time() {
        let folder = Path::new("/nonexistent/exports/a_folder_takes_one_export_at_a_time");
        let first = ExportInFlight::claim(folder).expect("the first export claims the folder");
        assert!(
            ExportInFlight::claim(folder).is_none(),
            "a second export into the same folder is refused while the first runs"
        );
        let other = Path::new("/nonexistent/exports/another_folder");
        assert!(ExportInFlight::claim(other).is_some(), "another folder is free");
        drop(first);
        assert!(
            ExportInFlight::claim(folder).is_some(),
            "the folder is free again once the first export ends"
        );
    }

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

    fn create(doc: &mut Doc, parent: Option<NodeId>, name: &str, group: GroupNode) -> NodeId {
        let mut node = CanvasNode::new(NodeData::Group(group));
        node.name = name.to_owned();
        node.parent = parent;
        node.index = doc.scene.next_child_index(parent);
        let id = node.id;
        doc.apply(Operation::create_node(node))
            .expect("create a layer");
        id
    }

    /// A saved project whose "Components" page, returned, holds an
    /// `Atoms/Chip` component.
    fn write_project(root: &Path) -> NodeId {
        let mut doc = Doc::new();
        doc.metadata.title = "Export Fixture".into();
        let page = create(&mut doc, None, "Components", GroupNode::default());
        doc.add_page(page);
        let chip = create(
            &mut doc,
            Some(page),
            "Atoms/Chip",
            GroupNode {
                clip_size: Some([96.0, 32.0]),
                background: Some(Fill::solid(Color::WHITE)),
                ..GroupNode::default()
            },
        );
        doc.apply(Operation::DefineComponent {
            def: Box::new(ComponentDef::new(ComponentId::new(), chip, "Atoms/Chip")),
        })
        .expect("define the component");
        fanta_format::write_project_tree(root, &doc, &BTreeMap::new())
            .expect("write the project");
        page
    }

    /// The three files `RuntimeAssets::read` takes from a built fanta-runtime
    /// package; the export copies them without running them.
    fn write_runtime(root: &Path) {
        for (name, contents) in [
            ("dist/fanta-runtime.mjs", "export default async () => ({});"),
            ("dist/fanta_runtime_wasm.wasm", "\0asm"),
            ("src/index.js", "export const createRuntime = () => {};"),
        ] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().expect("runtime file parent"))
                .expect("runtime folder");
            std::fs::write(path, contents).expect("runtime file");
        }
    }

    async fn wait_for(
        what: &str,
        cx: &mut VisualTestContext,
        mut done: impl FnMut(&mut VisualTestContext) -> bool,
    ) {
        for _ in 0..400 {
            if done(cx) {
                return;
            }
            cx.executor().timer(Duration::from_millis(50)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn shows(
        workspace: &Entity<Workspace>,
        notice: &NotificationId,
        cx: &VisualTestContext,
    ) -> bool {
        workspace.read_with(cx, |workspace, _| {
            workspace.notification_ids().contains(notice)
        })
    }

    /// A project from someone else can carry links in its exports/ folder;
    /// neither export may follow one out of the project.
    #[cfg(unix)]
    async fn refuses_links_out_of_the_project(
        workspace: &Entity<Workspace>,
        scratch: &Path,
        root: &Path,
        cx: &mut VisualTestContext,
    ) {
        let website_notice = NotificationId::unique::<ExportWebsite>();
        let code_notice = NotificationId::unique::<ExportCode>();
        let exports = root.join("exports");
        let elsewhere = scratch.join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("a folder outside the project");
        // A saved project has an empty exports/; a shared one can ship a link instead.
        std::fs::remove_dir(&exports).expect("the saved project's exports/");
        std::os::unix::fs::symlink(&elsewhere, &exports).expect("link exports/ out of the project");
        cx.dispatch_action(ExportWebsite);
        wait_for("the website export to refuse exports/", cx, |cx| {
            shows(workspace, &website_notice, cx)
        })
        .await;
        cx.dispatch_action(ExportCode);
        wait_for("the code export to refuse exports/", cx, |cx| {
            shows(workspace, &code_notice, cx)
        })
        .await;
        assert_eq!(
            std::fs::read_dir(&elsewhere)
                .expect("the folder outside the project")
                .count(),
            0,
            "nothing is written through a linked exports/"
        );
        std::fs::remove_file(&exports).expect("remove the link");

        // A folder that passes for an earlier website export, with a link
        // where the export writes its index.
        let website = exports.join("website");
        let victim = scratch.join("victim.txt");
        std::fs::write(&victim, "mine").expect("a file outside the project");
        std::fs::create_dir_all(website.join("public/fanta")).expect("the planted site");
        std::fs::write(website.join("site-auth.mjs"), "").expect("the planted check");
        std::fs::write(
            website.join("public/fanta/manifest.json"),
            r#"{"format":"fanta-site","pages":[]}"#,
        )
        .expect("the planted manifest");
        std::os::unix::fs::symlink(&victim, website.join("public/index.html"))
            .expect("the planted link");
        workspace.update(cx, |workspace, cx| {
            workspace.dismiss_toast(&website_notice, cx)
        });
        cx.dispatch_action(ExportWebsite);
        wait_for("the website export to refuse the planted link", cx, |cx| {
            shows(workspace, &website_notice, cx)
        })
        .await;
        assert_eq!(
            std::fs::read_to_string(&victim).expect("the file outside the project"),
            "mine"
        );
        for written in ["public/fanta/program.fanta", "serve.mjs"] {
            assert!(
                !website.join(written).exists(),
                "{written}: nothing is written before the refusal"
            );
        }

        for notice in [&website_notice, &code_notice] {
            workspace.update(cx, |workspace, cx| workspace.dismiss_toast(notice, cx));
        }
        std::fs::remove_dir_all(&exports).expect("remove the planted export");
    }

    #[gpui::test]
    async fn exports_write_the_website_and_code_into_the_project_and_open_a_terminal_there(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        // The exporters, the canvas and the shell all use the real file system.
        let scratch =
            std::env::temp_dir().join(format!("fanta-design-exports-{}", std::process::id()));
        std::fs::remove_dir_all(&scratch).ok();
        let root = scratch.join("Design");
        let runtime = scratch.join("runtime");
        let page = write_project(&root);
        write_runtime(&runtime);

        let app_state = cx.update(AppState::test);
        // The live MCP server would advertise itself in the real data folder.
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |content| {
                content.fanta_live_mcp.get_or_insert_default().enabled = Some(false);
            });
        });
        cx.update(|cx| {
            release_channel::init(semver::Version::new(0, 0, 0), cx);
            language_model::init(cx);
            editor::init(cx);
            workspace::init(app_state.clone(), cx);
            project_panel::init(cx);
            git_ui::init(cx);
            terminal_view::init(cx);
            fig_viewer::init(cx);
        });
        app_state
            .fs
            .as_fake()
            .insert_tree_from_real_fs(&root, &root)
            .await;
        let project = Project::test(app_state.fs.clone(), [root.as_path()], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("workspace window");
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        workspace
            .update_in(cx, |workspace, window, cx| {
                register(workspace);
                initialize_panels(window, cx)
            })
            .await
            .expect("the workspace panels load");
        wait_for("the saved design to open", cx, |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .active_item_as::<FigView>(cx)
                    .is_some_and(|view| view.read(cx).item().read(cx).document().is_some())
            })
        })
        .await;
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.focus_handle(cx).focus(window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear());

        let website = root.join("exports").join("website");
        let website_notice = NotificationId::unique::<ExportWebsite>();
        // SAFETY: nothing else in this test binary reads or writes the variable.
        unsafe { std::env::remove_var(RUNTIME_DIRECTORY_VARIABLE) };
        cx.dispatch_action(ExportWebsite);
        assert!(
            shows(&workspace, &website_notice, cx),
            "a missing runtime folder is explained"
        );
        assert!(!website.exists(), "nothing is written without a runtime");
        workspace.update(cx, |workspace, cx| {
            workspace.dismiss_toast(&website_notice, cx)
        });
        // SAFETY: as above.
        unsafe { std::env::set_var(RUNTIME_DIRECTORY_VARIABLE, &runtime) };
        #[cfg(unix)]
        refuses_links_out_of_the_project(&workspace, &scratch, &root, cx).await;

        let item = workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_item_as::<FigView>(cx)
                .expect("the design's canvas")
                .read(cx)
                .item()
                .clone()
        });
        item.update(cx, |item, cx| {
            item.apply(
                Operation::SetName {
                    id: page,
                    old: "Components".into(),
                    new: "Unsaved Page".into(),
                },
                cx,
            )
        })
        .expect("rename the page");
        // The handler copies the design before anything else runs, autosave included.
        assert!(item.read_with(cx, |item, _| item.is_dirty()));
        cx.dispatch_action(ExportWebsite);
        wait_for("the website export", cx, |cx| {
            shows(&workspace, &website_notice, cx)
        })
        .await;
        assert!(website.join("public").join("index.html").is_file());
        assert!(
            website
                .join("public")
                .join("unsaved-page")
                .join("index.html")
                .is_file(),
            "the export has the page under its unsaved name"
        );
        for file in HOSTING_FILES {
            assert!(website.join(file).is_file(), "{file} is beside public/");
        }

        let code = root.join("exports").join("code");
        let code_notice = NotificationId::unique::<ExportCode>();
        cx.dispatch_action(ExportCode);
        wait_for("the code export", cx, |cx| {
            shows(&workspace, &code_notice, cx)
        })
        .await;
        assert!(code.join("fanta-codegen.json").is_file());
        for package in ["web", "native"] {
            let component = code
                .join(package)
                .join("src/components/atoms/Chip/Chip.tsx");
            assert!(component.is_file(), "{} is written", component.display());
        }

        // What the notice's Open in Terminal button runs.
        cx.update(|window, cx| open_in_terminal(code.clone())(window, cx));
        let terminal_pane = workspace
            .read_with(cx, |workspace, cx| workspace.panel::<TerminalPanel>(cx))
            .and_then(|panel| panel.read_with(cx, |panel, _| panel.pane()))
            .expect("the terminal panel is mounted");
        let expected = code.canonicalize().expect("the code export folder");
        wait_for("a shell in the code export folder", cx, |cx| {
            terminal_pane.read_with(cx, |pane, cx| {
                pane.items_of_type::<TerminalView>().any(|view| {
                    view.read(cx)
                        .terminal()
                        .read(cx)
                        .working_directory()
                        .and_then(|directory| directory.canonicalize().ok())
                        .is_some_and(|directory| directory == expected)
                })
            })
        })
        .await;

        let design_menu = app_menus()
            .into_iter()
            .find(|menu| menu.name == "Design")
            .expect("Design menu");
        for (label, action) in [
            ("Export Website…", &ExportWebsite as &dyn gpui::Action),
            ("Export Code…", &ExportCode),
        ] {
            assert!(
                design_menu.items.iter().any(|item| matches!(
                    item,
                    MenuItem::Action { name, action: item_action, .. }
                        if name == label && item_action.partial_eq(action)
                )),
                "the Design menu offers {label}"
            );
        }

        // SAFETY: as above.
        unsafe { std::env::remove_var(RUNTIME_DIRECTORY_VARIABLE) };
        std::fs::remove_dir_all(&scratch).ok();
    }
}
