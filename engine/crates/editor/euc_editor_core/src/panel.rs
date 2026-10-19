//! Panels and plugins: how a module adds its own panels, commands, inspector widgets and
//! workspaces to the editor without depending on the studio or a UI toolkit.
//!
//! A [`Panel`] draws through a [`PanelCtx`]. The ctx carries the toolkit's drawing surface as
//! `dyn Any`: the studio puts an `egui::Ui` there, and a panel that draws with egui takes it
//! back with [`PanelCtx::toolkit`]. Nothing in this crate's API names egui, so the move to
//! `euc_ui_core` can go panel by panel (EDSHELL-D3). Panels never change the world themselves:
//! they ask for commands with [`PanelCtx::invoke`], which the host runs after drawing.

use std::any::Any;

use euc_reflect::{Patch, Value};
use serde_json::Value as Json;

use crate::command::{CommandInfo, CommandSpec, EditorCommand};
use crate::error::{CommandError, EditorError};
use crate::inspect::FieldSchema;
use crate::layout::{Layout, PanelId};
use crate::selection::Selection;
use crate::transaction::TransactionSummary;

/// Where a panel opens when a layout does not place it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockArea {
    Left,
    Right,
    Bottom,
    Center,
    /// Floating windows are not in v1; such panels open beside the centre.
    Floating,
}

/// What the editor knows about a panel before it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelDesc {
    pub id: PanelId,
    pub title: String,
    /// A short generic icon name, such as `log` or `inspector`; the host maps it to its icons.
    pub icon: String,
    pub default_area: DockArea,
    /// Only one may be open.
    pub singleton: bool,
    /// Drawing it should take at most this long; the performance HUD flags slower panels.
    pub frame_budget_us: u32,
}

impl PanelDesc {
    pub fn new(id: &str, title: &str, default_area: DockArea) -> Self {
        Self {
            id: PanelId::new(id),
            title: title.into(),
            icon: String::new(),
            default_area,
            singleton: true,
            frame_budget_us: 500,
        }
    }

    pub fn icon(mut self, icon: &str) -> Self {
        self.icon = icon.into();
        self
    }
}

/// What a panel shows when it has nothing to show: what it is for and the next step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyState {
    pub title: String,
    pub body: String,
    /// A command that gets the person started, and its button text.
    pub action: Option<(String, String)>,
}

/// The theme's colours as linear RGBA, for panels that draw their own shapes.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub text: [f32; 4],
    pub text_muted: [f32; 4],
    pub surface: [f32; 4],
    pub accent: [f32; 4],
    pub danger: [f32; 4],
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            dark: true,
            text: [0.9, 0.9, 0.9, 1.0],
            text_muted: [0.55, 0.55, 0.55, 1.0],
            surface: [0.08, 0.08, 0.08, 1.0],
            accent: [0.3, 0.6, 0.4, 1.0],
            danger: [0.8, 0.25, 0.2, 1.0],
        }
    }
}

/// A command a panel asked for while drawing.
pub enum Requested {
    Command(Box<dyn EditorCommand>),
    ById { id: String, args: Json },
}

/// What a panel draws with and reads.
pub struct PanelCtx<'a> {
    toolkit: &'a mut dyn Any,
    selection: &'a Selection,
    theme: &'a Theme,
    requested: Vec<Requested>,
}

impl<'a> PanelCtx<'a> {
    pub fn new(toolkit: &'a mut dyn Any, selection: &'a Selection, theme: &'a Theme) -> Self {
        Self {
            toolkit,
            selection,
            theme,
            requested: Vec::new(),
        }
    }

    /// The host's drawing surface, when it is a `T`. The studio passes `egui::Ui`.
    pub fn toolkit<T: Any>(&mut self) -> Option<&mut T> {
        self.toolkit.downcast_mut::<T>()
    }

    pub fn selection(&self) -> &Selection {
        self.selection
    }

    pub fn theme(&self) -> &Theme {
        self.theme
    }

    /// Asks for a command; the host runs it after drawing, as the person.
    pub fn invoke(&mut self, command: impl EditorCommand) {
        self.requested.push(Requested::Command(Box::new(command)));
    }

    pub fn invoke_by_id(&mut self, id: &str, args: Json) {
        self.requested.push(Requested::ById {
            id: id.into(),
            args,
        });
    }

    /// The commands asked for, for the host to run.
    pub fn take_requested(&mut self) -> Vec<Requested> {
        std::mem::take(&mut self.requested)
    }
}

/// A dockable panel.
pub trait Panel: Send + 'static {
    /// Called once per frame while visible. Must not change the world or assets directly.
    fn ui(&mut self, ctx: &mut PanelCtx<'_>);
    /// Kept with the layout: scroll position, filters, sub-tab.
    fn save_state(&self) -> Option<Value> {
        None
    }
    fn load_state(&mut self, _state: &Value) {}
    fn on_selection_changed(&mut self, _selection: &Selection) {}
    fn on_transaction(&mut self, _tx: &TransactionSummary) {}
    fn empty_state(&self) -> Option<EmptyState> {
        None
    }
}

/// A custom inspector widget for one type.
pub trait InspectorWidget: Send + Sync + 'static {
    /// Draws the value; returns a patch when the person edited it.
    fn ui(&self, value: &Value, schema: &FieldSchema, ctx: &mut PanelCtx<'_>) -> Option<Patch>;
    /// Height hint in rows, for virtualised layout.
    fn rows(&self, _value: &Value) -> u32 {
        1
    }
}

/// A role layout a project can open in.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspacePreset {
    pub id: String,
    pub name: String,
    pub layout: Layout,
}

/// A module's editor additions. Wraps `EnginePlugin` for editor-only registration (EDSHELL-D8).
pub trait EditorPlugin: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn build(&self, registry: &mut EditorRegistry);
}

type PanelFactory = Box<dyn Fn() -> Box<dyn Panel> + Send + Sync>;
type CommandFactory =
    Box<dyn Fn(&Json) -> Result<Box<dyn EditorCommand>, CommandError> + Send + Sync>;

/// What plugins register. The editor collects it into its dispatcher and dock.
#[derive(Default)]
pub struct EditorRegistry {
    pub(crate) panels: Vec<(PanelDesc, PanelFactory)>,
    pub(crate) commands: Vec<(CommandInfo, CommandFactory)>,
    pub(crate) widgets: Vec<(String, Box<dyn InspectorWidget>)>,
    pub(crate) workspaces: Vec<WorkspacePreset>,
}

impl EditorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn panel<P: Panel + Default>(&mut self, desc: PanelDesc) -> &mut Self {
        self.panels
            .push((desc, Box::new(|| Box::new(P::default()) as Box<dyn Panel>)));
        self
    }

    pub fn command<C: CommandSpec>(&mut self) -> &mut Self {
        self.commands.push((
            C::info(),
            Box::new(|args| Ok(Box::new(C::from_args(args)?) as Box<dyn EditorCommand>)),
        ));
        self
    }

    /// A widget for values of the named type, such as `Transform`.
    pub fn inspector_widget(&mut self, type_name: &str, widget: impl InspectorWidget) -> &mut Self {
        self.widgets.push((type_name.into(), Box::new(widget)));
        self
    }

    pub fn workspace(&mut self, preset: WorkspacePreset) -> &mut Self {
        self.workspaces.push(preset);
        self
    }

    pub fn panel_descs(&self) -> impl Iterator<Item = &PanelDesc> {
        self.panels.iter().map(|(desc, _)| desc)
    }
}

/// The panels, widgets and workspaces plugins added, by id.
#[derive(Default)]
pub struct Panels {
    factories: Vec<(PanelDesc, PanelFactory)>,
    widgets: Vec<(String, Box<dyn InspectorWidget>)>,
    workspaces: Vec<WorkspacePreset>,
    plugins: Vec<&'static str>,
}

impl Panels {
    pub fn descs(&self) -> impl Iterator<Item = &PanelDesc> {
        self.factories.iter().map(|(desc, _)| desc)
    }

    pub fn desc(&self, id: &str) -> Option<&PanelDesc> {
        self.descs().find(|desc| desc.id.as_str() == id)
    }

    /// A new instance of a registered panel.
    pub fn open(&self, id: &str) -> Option<Box<dyn Panel>> {
        self.factories
            .iter()
            .find(|(desc, _)| desc.id.as_str() == id)
            .map(|(_, factory)| factory())
    }

    pub fn widget(&self, type_name: &str) -> Option<&dyn InspectorWidget> {
        self.widgets
            .iter()
            .find(|(name, _)| name == type_name)
            .map(|(_, widget)| widget.as_ref())
    }

    pub fn workspaces(&self) -> &[WorkspacePreset] {
        &self.workspaces
    }

    pub fn plugins(&self) -> &[&'static str] {
        &self.plugins
    }

    /// Takes a plugin's panels, widgets and workspaces, and hands back its commands.
    pub(crate) fn add(
        &mut self,
        name: &'static str,
        registry: EditorRegistry,
    ) -> Result<Vec<(CommandInfo, CommandFactory)>, EditorError> {
        if self.plugins.contains(&name) {
            return Err(EditorError::DuplicatePlugin(name.into()));
        }
        if let Some((desc, _)) = registry
            .panels
            .iter()
            .find(|(desc, _)| self.desc(desc.id.as_str()).is_some())
        {
            return Err(EditorError::Layout(format!(
                "panel {} is registered twice",
                desc.id
            )));
        }
        self.plugins.push(name);
        self.factories.extend(registry.panels);
        self.widgets.extend(registry.widgets);
        self.workspaces.extend(registry.workspaces);
        Ok(registry.commands)
    }
}
