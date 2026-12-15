//! Fanta's Figma canvas: a workspace item that renders `.fig` files and
//! editable Fanta projects, plus the design (layers) and properties dock
//! panels and the floating canvas toolbar.

use fanta_headless::style as agent_style;
use fanta_headless::{component_properties, structure, variant_sets};
mod agent_surface;
mod annotations;
mod canvas;
mod clipboard;
mod code_workspace;
mod color_picker;
mod comments;
mod comments_panel;
mod comments_ui;
mod component_actions;
mod design_panel;
mod dev_history;
mod document;
mod draw_wand;
mod editor_session;
mod export;
mod generation_journal;
mod generation_media;
mod generation_workspace;
mod gesture_perf;
#[cfg(feature = "fanta-gpui-ui")]
mod gpui_adapters;
mod inspector_components;
mod inspector_widgets;
mod instance_text;
#[cfg(feature = "fanta-gpui-ui")]
mod layer_context_ops;
mod live_mcp;
mod measurements;
mod mode_overrides;
mod motion_edit;
mod motion_export;
mod motion_panel;
mod motion_stage;
mod motion_video;
mod new_design;
mod panel_settings;
mod properties_ops;
mod properties_panel;
mod properties_render;
mod properties_snapshot;
mod prototype_panel;
mod prototype_player;
mod review;
mod text_edit;
#[cfg(feature = "fanta-gpui-ui")]
mod theme_bridge;
mod timeline;
mod tools;
mod variable_binding;
mod variables_workspace;
#[cfg(target_os = "macos")]
mod video_playback;
mod view;
mod view_context_menu;
mod view_text;
mod workspace_hooks;

use gpui::{AnyElement, App, AsyncWindowContext, Entity, SharedString, WeakEntity};
use ui::{CommonAnimationExt as _, prelude::*};
use workspace::{Panel, Workspace};

pub use code_workspace::{CodeWorkspaceFile, FantaCodeWorkspace};
pub use design_panel::FantaDesignPanel;
pub use document::{DocChange, FigDocument, FigItem, FigItemEvent, FigPage, ScopeRequester};
pub use editor_session::{
    EditorMode, EditorModeTabs, EditorSession, EditorSessionEvent, EditorWorkspace,
    EditorWorkspaceTabs,
};
pub use inspector_components::{InspectorMessage, InspectorPropertyRow, InspectorSectionHeader};
pub use motion_panel::FantaMotionPanel;
pub use panel_settings::{FantaDesignPanelSettings, FantaPropertiesPanelSettings};
pub use properties_panel::FantaPropertiesPanel;
pub use prototype_panel::FantaPrototypePanel;
pub use timeline::{
    TimelineEditPhase, TimelineEvent, TimelineKeyframeSelection, TimelineKeyframeViewModel,
    TimelineProperty, TimelineShell, TimelineTrackViewModel, TimelineViewModel,
};
pub use tools::ToolKind;
pub use variables_workspace::FantaVariablesWorkspace;
pub use view::{
    ExportFigmaMotionJson, ExportMotionFrames, ExportMotionGif, ExportMotionJson,
    ExportMotionStage, ExportMotionVideo, FigView, FigViewEvent, FitToView, ResetZoom, SelectAll,
    SubmitComment, ToggleInspectorSidebar, ToggleLayersSidebar, ZoomIn, ZoomOut, ZoomToSelection,
};

pub(crate) struct ProductWorkflow {
    workflow: &'static str,
    source: &'static str,
    started: std::time::Instant,
    properties: std::collections::HashMap<String, serde_json::Value>,
    finished: bool,
}

impl ProductWorkflow {
    pub(crate) fn start(workflow: &'static str, source: &'static str) -> Self {
        let workflow = Self {
            workflow,
            source,
            started: std::time::Instant::now(),
            properties: std::collections::HashMap::new(),
            finished: false,
        };
        workflow.record("started");
        workflow
    }

    pub(crate) fn count(mut self, property: &'static str, count: usize) -> Self {
        self.properties.insert(property.to_owned(), count.into());
        self
    }

    pub(crate) fn format(mut self, format: &'static str) -> Self {
        self.properties.insert("format".into(), format.into());
        self
    }

    pub(crate) fn finish<T>(mut self, result: anyhow::Result<T>) -> anyhow::Result<T> {
        self.finished = true;
        self.record(if result.is_ok() {
            "completed"
        } else {
            "failed"
        });
        result
    }

    fn record(&self, phase: &'static str) {
        let mut properties = self.properties.clone();
        properties.insert("workflow".into(), self.workflow.into());
        properties.insert("source".into(), self.source.into());
        properties.insert("phase".into(), phase.into());
        if phase != "started" {
            properties.insert(
                "duration_ms".into(),
                (self.started.elapsed().as_millis().min(u64::MAX as u128) as u64).into(),
            );
        }
        telemetry::send_event(telemetry::Event {
            event_type: "Fanta Workflow".into(),
            event_properties: properties,
        });
    }
}

impl Drop for ProductWorkflow {
    fn drop(&mut self) {
        if !self.finished {
            self.record("canceled");
        }
    }
}

pub fn init(cx: &mut App) {
    #[cfg(feature = "fanta-gpui-ui")]
    {
        gpui_component::init(cx);
        fanta_gpui::init(cx);
        theme_bridge::init(cx);
    }
    agent_surface::init(cx);
    live_mcp::init(cx);
    workspace::register_project_item::<FigView>(cx);
    workspace::register_serializable_item::<FigView>(cx);
    workspace_hooks::init(cx);
}

pub async fn add_workspace_panels(
    workspace: WeakEntity<Workspace>,
    cx: AsyncWindowContext,
) -> anyhow::Result<()> {
    add_panel_when_ready(
        "Fanta design panel",
        FantaDesignPanel::load(workspace.clone(), cx.clone()),
        workspace.clone(),
        cx.clone(),
    )
    .await;
    add_panel_when_ready(
        "Fanta properties panel",
        FantaPropertiesPanel::load(workspace.clone(), cx.clone()),
        workspace,
        cx,
    )
    .await;

    Ok(())
}

pub(crate) fn loading_indicator(
    message: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> AnyElement {
    v_flex()
        .id("fanta-document-loader")
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            Icon::new(IconName::LoadCircle)
                .color(Color::Accent)
                .size(IconSize::XLarge)
                .with_rotate_animation(2),
        )
        .child(Label::new(message).size(LabelSize::Large))
        .child(Label::new(detail).color(Color::Muted))
        .into_any_element()
}

async fn add_panel_when_ready<P: Panel>(
    label: &'static str,
    panel_task: impl std::future::Future<Output = anyhow::Result<Entity<P>>> + 'static,
    workspace: WeakEntity<Workspace>,
    mut cx: AsyncWindowContext,
) {
    match panel_task.await {
        Ok(panel) => {
            if let Err(error) = workspace.update_in(&mut cx, |workspace, window, cx| {
                workspace.add_panel(panel, window, cx);
            }) {
                log::error!("adding {label} failed: {error:#}");
            }
        }
        Err(error) => {
            log::error!("loading {label} failed: {error:#}");
        }
    }
}

/// Whether `FANTA_PERF=1` diagnostics are enabled for this process.
pub(crate) fn perf_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FANTA_PERF").is_some())
}

#[must_use]
pub(crate) struct PerfSpan {
    label: &'static str,
    started: Option<std::time::Instant>,
}

pub(crate) fn perf_span(label: &'static str) -> PerfSpan {
    PerfSpan {
        label,
        started: crate::gesture_perf::optional_timer(perf_enabled()),
    }
}

impl Drop for PerfSpan {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            report_slow(self.label, started);
        }
    }
}

/// Log a hot-path duration when perf diagnostics are on and the cost is
/// non-trivial. Run the app with `FANTA_PERF=1` to see where frames go.
pub(crate) fn report_slow(label: &str, started: std::time::Instant) {
    if perf_enabled() {
        let elapsed = started.elapsed();
        if elapsed.as_micros() >= 1_000 {
            log::warn!("fanta perf: {label} took {elapsed:?}");
        }
    }
}
