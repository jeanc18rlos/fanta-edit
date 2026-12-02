use std::rc::Rc;

use gpui::{App, Context, EventEmitter, IntoElement, RenderOnce, Window};
use ui::prelude::*;

use crate::inspector_components::{CollapsibleIconTab, CollapsibleIconTabBar};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EditorMode {
    #[default]
    Design,
    Prototype,
    Motion,
    Draw,
    Dev,
    Code,
    Comments,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EditorWorkspace {
    #[default]
    Canvas,
    Variables,
    Code,
}

impl EditorWorkspace {
    pub const ALL: [Self; 3] = [Self::Canvas, Self::Variables, Self::Code];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Canvas => "Canvas",
            Self::Variables => "Variables",
            Self::Code => "Code",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Canvas => IconName::ToolFrame,
            Self::Variables => IconName::DatabaseZap,
            Self::Code => IconName::FileCode,
        }
    }
}

impl EditorMode {
    pub const ALL: [Self; 7] = [
        Self::Design,
        Self::Motion,
        Self::Draw,
        Self::Dev,
        Self::Code,
        Self::Prototype,
        Self::Comments,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Design => "Design",
            Self::Prototype => "Prototype",
            Self::Motion => "Motion",
            Self::Draw => "Draw",
            Self::Dev => "Dev",
            Self::Code => "Code",
            Self::Comments => "Comments",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Design => IconName::Sliders,
            Self::Prototype => IconName::PlayOutlined,
            Self::Motion => IconName::FastForward,
            Self::Draw => IconName::ToolPencil,
            Self::Dev => IconName::FileCode,
            Self::Code => IconName::FileCode,
            Self::Comments => IconName::Chat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorSessionEvent {
    ModeChanged(EditorMode),
    WorkspaceChanged(EditorWorkspace),
}

pub struct EditorSession {
    mode: EditorMode,
    workspace: EditorWorkspace,
}

impl EditorSession {
    pub fn new() -> Self {
        Self::with_mode(EditorMode::Design)
    }

    pub fn with_mode(mode: EditorMode) -> Self {
        Self::with_state(mode, EditorWorkspace::Canvas)
    }

    pub fn with_state(mode: EditorMode, workspace: EditorWorkspace) -> Self {
        Self { mode, workspace }
    }

    pub fn mode(&self) -> EditorMode {
        self.mode
    }

    pub fn workspace(&self) -> EditorWorkspace {
        self.workspace
    }

    pub fn set_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        telemetry::event!(
            "Fanta Action Invoked",
            action = match mode {
                EditorMode::Design => "editor.mode.Design",
                EditorMode::Prototype => "editor.mode.Prototype",
                EditorMode::Motion => "editor.mode.Motion",
                EditorMode::Draw => "editor.mode.Draw",
                EditorMode::Dev => "editor.mode.Dev",
                EditorMode::Code => "editor.mode.Code",
                EditorMode::Comments => "editor.mode.Comments",
            }
        );
        cx.emit(EditorSessionEvent::ModeChanged(mode));
        cx.notify();
    }

    pub fn set_workspace(&mut self, workspace: EditorWorkspace, cx: &mut Context<Self>) {
        if self.workspace == workspace {
            return;
        }
        self.workspace = workspace;
        telemetry::event!(
            "Fanta Action Invoked",
            action = match workspace {
                EditorWorkspace::Canvas => "editor.workspace.Canvas",
                EditorWorkspace::Variables => "editor.workspace.Variables",
                EditorWorkspace::Code => "editor.workspace.Code",
            }
        );
        cx.emit(EditorSessionEvent::WorkspaceChanged(workspace));
        cx.notify();
    }
}

impl Default for EditorSession {
    fn default() -> Self {
        Self::new()
    }
}

impl EventEmitter<EditorSessionEvent> for EditorSession {}

type ModeHandler = Rc<dyn Fn(EditorMode, &mut Window, &mut App)>;
type WorkspaceHandler = Rc<dyn Fn(EditorWorkspace, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct EditorModeTabs {
    selected: EditorMode,
    on_select: ModeHandler,
}

impl EditorModeTabs {
    pub fn new(
        selected: EditorMode,
        on_select: impl Fn(EditorMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            selected,
            on_select: Rc::new(on_select),
        }
    }
}

impl RenderOnce for EditorModeTabs {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut tabs = CollapsibleIconTabBar::new("fanta-editor-mode-tabs").embedded();
        for (index, mode) in EditorMode::ALL.into_iter().enumerate() {
            let on_select = self.on_select.clone();
            tabs = tabs.tab(
                CollapsibleIconTab::new(
                    "fanta-editor-mode",
                    index,
                    mode.icon(),
                    mode.label(),
                    mode == self.selected,
                    move |window, cx| on_select(mode, window, cx),
                )
                .preserve_focus(),
            );
        }
        tabs
    }
}

#[derive(IntoElement)]
pub struct EditorWorkspaceTabs {
    selected: EditorWorkspace,
    code_source: Option<SharedString>,
    variables_visible: bool,
    on_select: WorkspaceHandler,
}

impl EditorWorkspaceTabs {
    pub fn new(
        selected: EditorWorkspace,
        on_select: impl Fn(EditorWorkspace, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            selected,
            code_source: None,
            variables_visible: true,
            on_select: Rc::new(on_select),
        }
    }

    pub fn variables_visible(mut self, visible: bool) -> Self {
        self.variables_visible = visible;
        self
    }

    /// Name the file the Code tab opens on its own pill — "the design is
    /// text" is more convincing when the tab says which text. `None` keeps
    /// the plain "Code" label, which is also what a document with no
    /// materialized source must show.
    pub fn code_source(mut self, source: Option<SharedString>) -> Self {
        self.code_source = source;
        self
    }
}

impl RenderOnce for EditorWorkspaceTabs {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut tabs = CollapsibleIconTabBar::new("fanta-editor-workspace-tabs");
        for (index, workspace) in EditorWorkspace::ALL.into_iter().enumerate() {
            if workspace == EditorWorkspace::Variables && !self.variables_visible {
                continue;
            }
            let on_select = self.on_select.clone();
            let label: SharedString = match (workspace, self.code_source.as_ref()) {
                (EditorWorkspace::Code, Some(source)) => {
                    format!("{} · {source}", workspace.label()).into()
                }
                _ => workspace.label().into(),
            };
            tabs = tabs.tab(CollapsibleIconTab::new(
                "fanta-editor-workspace",
                index,
                workspace.icon(),
                label,
                workspace == self.selected,
                move |window, cx| on_select(workspace, window, cx),
            ));
        }
        tabs
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::TestAppContext;

    use super::*;

    #[test]
    fn mode_order_and_labels_are_stable() {
        assert_eq!(
            EditorMode::ALL.map(EditorMode::label),
            [
                "Design",
                "Motion",
                "Draw",
                "Dev",
                "Code",
                "Prototype",
                "Comments"
            ]
        );
        assert_eq!(EditorMode::default(), EditorMode::Design);
        assert_eq!(
            EditorWorkspace::ALL.map(EditorWorkspace::label),
            ["Canvas", "Variables", "Code"]
        );
    }

    #[gpui::test]
    fn session_emits_only_real_mode_changes(cx: &mut TestAppContext) {
        let session = cx.new(|_| EditorSession::new());
        let events = Rc::new(RefCell::new(Vec::new()));
        let _subscription = cx.update(|cx| {
            let events = events.clone();
            cx.subscribe(&session, move |_, event, _| {
                events.borrow_mut().push(*event);
            })
        });

        session.update(cx, |session, cx| {
            session.set_mode(EditorMode::Prototype, cx);
            session.set_mode(EditorMode::Prototype, cx);
            session.set_mode(EditorMode::Motion, cx);
        });

        assert_eq!(
            events.borrow().as_slice(),
            [
                EditorSessionEvent::ModeChanged(EditorMode::Prototype),
                EditorSessionEvent::ModeChanged(EditorMode::Motion),
            ]
        );
    }

    #[gpui::test]
    fn workspace_switches_without_changing_the_canvas_mode(cx: &mut TestAppContext) {
        let session = cx.new(|_| EditorSession::with_mode(EditorMode::Motion));
        let events = Rc::new(RefCell::new(Vec::new()));
        let _subscription = cx.update(|cx| {
            let events = events.clone();
            cx.subscribe(&session, move |_, event, _| {
                events.borrow_mut().push(*event);
            })
        });

        session.update(cx, |session, cx| {
            session.set_workspace(EditorWorkspace::Variables, cx);
            session.set_workspace(EditorWorkspace::Variables, cx);
            session.set_workspace(EditorWorkspace::Canvas, cx);
        });

        assert_eq!(
            session.read_with(cx, |session, _| session.mode()),
            EditorMode::Motion
        );
        assert_eq!(
            events.borrow().as_slice(),
            [
                EditorSessionEvent::WorkspaceChanged(EditorWorkspace::Variables),
                EditorSessionEvent::WorkspaceChanged(EditorWorkspace::Canvas),
            ]
        );
    }
}
