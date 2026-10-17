//! Edits as commands: the studio's [`EditorCore`] and the store its commands change.
//!
//! Every change the studio makes to project data or to the person's settings is an
//! `EditorCommand` run through the dispatcher, so it lands in one transaction with its inverse,
//! shows in the edit history, and comes back with `Ctrl Z` (EDSHELL-D1). The [`StudioStore`]
//! is where those commands read and write: setting values and open graph documents. Studio
//! settings live in the person's `studio.json`; game and project settings are saved through
//! the `settings_set` tool.

use std::collections::BTreeMap;

use egui::Context;
use mer_agent_surface::Grants;
use mer_editor_core::inspect::{
    setting_blocked, setting_to_value, value_from_json, value_to_setting,
};
use mer_editor_core::{
    Author, CommandCtx, CommandError, CommandInfo, CommandSpec, Disabled, DocumentId,
    EditorCommand, EditorCore, EditorError, Invoked, Layout, TxStore, TxTarget, Undo,
    KEYMAP_SETTING, MERGE_WINDOW_SETTING, UNDO_BUDGET_SETTING,
};
use mer_reflect::settings::{Scope, Setting, SettingValue, Values};
use mer_reflect::Value;
use serde_json::{json, Value as Json};

use crate::project::Project;
use crate::serve::SERVE_SETTING;
use crate::studio::{Settings, Studio, ThemeChoice};

/// The studio settings kept in `studio.json`. editor-shell declares them.
pub const THEME: &str = "editor.theme";
pub const UI_SCALE: &str = "editor.ui_scale";

/// The document settings edits belong to. It is the only document with edits so far.
pub fn settings_document() -> DocumentId {
    DocumentId::new("settings")
}

/// The studio's editor core.
pub struct Editing {
    pub core: EditorCore,
    /// The document `Ctrl Z` acts on.
    pub focus: DocumentId,
    /// Commands plugin panels asked for while drawing, run after the frame.
    pub queued: Vec<Box<dyn EditorCommand>>,
}

impl Default for Editing {
    fn default() -> Self {
        let mut core = EditorCore::new();
        for result in [
            core.dispatcher.register::<SetSetting>(),
            core.dispatcher.register::<ResetSetting>(),
            core.dispatcher.register::<ResetLayout>(),
            core.dispatcher.register::<mer_editor_world::WorldEdit>(),
            // The world editor's agent tools, for agents that drive the studio once it serves them.
            mer_editor_world::agent::register(&mut core.dispatcher),
        ] {
            if let Err(error) = result {
                tracing::error!(target: "mer.editor", %error, "A studio command did not register");
            }
        }
        // Graph tools: the graph.* commands the Graphs page and agents run.
        if let Err(error) = core.add_plugin(&mer_editor_graph::GraphPlugin) {
            tracing::error!(target: "mer.editor", %error, "The graph commands did not register");
        }
        mer_editor_graph_domains::register();
        Self {
            core,
            focus: settings_document(),
            queued: Vec::new(),
        }
    }
}

/// The studio settings as setting values, as `studio.json` holds them.
pub fn studio_values(prefs: &Settings) -> Values {
    let mut values = Values::new();
    for key in [
        THEME,
        UI_SCALE,
        MERGE_WINDOW_SETTING,
        UNDO_BUDGET_SETTING,
        KEYMAP_SETTING,
        SERVE_SETTING,
    ] {
        if let Some(value) = studio_value(prefs, key) {
            values.set(key, value);
        }
    }
    for (key, value) in &prefs.values {
        values.set(key.as_str(), value.clone());
    }
    values
}

/// One studio setting's value, or `None` for a key `studio.json` does not hold.
pub fn studio_value(prefs: &Settings, key: &str) -> Option<SettingValue> {
    Some(match key {
        THEME => SettingValue::Text(
            match prefs.theme {
                ThemeChoice::Dark => "dark",
                ThemeChoice::Light => "light",
            }
            .into(),
        ),
        UI_SCALE => SettingValue::Float(f64::from(prefs.scale)),
        MERGE_WINDOW_SETTING => SettingValue::Int(prefs.merge_window_ms as i64),
        UNDO_BUDGET_SETTING => SettingValue::Int(prefs.undo_budget_mb as i64),
        KEYMAP_SETTING => SettingValue::Text(prefs.keymap.clone()),
        SERVE_SETTING => SettingValue::Bool(prefs.serve_agents),
        other if kept_by_key(other) => return prefs.values.get(other).cloned(),
        _ => return None,
    })
}

/// Sets one studio setting. False for a key `studio.json` does not hold.
pub fn set_studio_value(prefs: &mut Settings, key: &str, value: &SettingValue) -> bool {
    match key {
        THEME => {
            prefs.theme = match value.as_str() {
                Some("light") => ThemeChoice::Light,
                _ => ThemeChoice::Dark,
            }
        }
        UI_SCALE => match value.as_f64() {
            Some(scale) => prefs.scale = scale as f32,
            None => return false,
        },
        MERGE_WINDOW_SETTING => match value.as_f64() {
            Some(ms) => prefs.merge_window_ms = ms as u64,
            None => return false,
        },
        UNDO_BUDGET_SETTING => match value.as_f64() {
            Some(mb) => prefs.undo_budget_mb = mb as u64,
            None => return false,
        },
        KEYMAP_SETTING => match value.as_str() {
            Some(name) => prefs.keymap = name.to_string(),
            None => return false,
        },
        SERVE_SETTING => match value.as_bool() {
            Some(on) => prefs.serve_agents = on,
            None => return false,
        },
        // Other modules' Studio settings, such as the world editor's snapping and graph tools'
        // canvas preferences, and Play's.
        other if kept_by_key(other) => {
            prefs.values.insert(other.to_string(), value.clone());
        }
        _ => return false,
    }
    true
}

/// Studio settings `studio.json` keeps by key in `values`: other modules' and Play's
/// (`editor.pie.*`). The shell's own have fields of their own.
fn kept_by_key(key: &str) -> bool {
    !key.starts_with("editor.") || key.starts_with("editor.pie.")
}

/// Where studio commands read and write.
pub struct StudioStore<'a> {
    pub settings: &'a mut Settings,
    pub project: &'a mut Project,
    /// Open graph documents (graph tools): graph assets' targets.
    pub graphs: &'a mut mer_editor_graph::GraphDocs,
    /// The person's studio settings changed, so `studio.json` needs saving.
    pub prefs_changed: bool,
    /// The level open in World: entity edits and prefab files go to it.
    pub level: Option<&'a mut mer_editor_world::WorldDocument>,
}

impl StudioStore<'_> {
    fn level(&self) -> Result<&mer_editor_world::WorldDocument, EditorError> {
        self.level
            .as_deref()
            .ok_or_else(|| EditorError::Store("open a level in World first".into()))
    }

    fn level_mut(&mut self) -> Result<&mut mer_editor_world::WorldDocument, EditorError> {
        self.level
            .as_deref_mut()
            .ok_or_else(|| EditorError::Store("open a level in World first".into()))
    }
}

fn setting<'p>(project: &'p Project, key: &str) -> Result<&'p Setting, EditorError> {
    project
        .settings
        .setting(key)
        .ok_or_else(|| EditorError::Store(format!("there is no setting {key}")))
}

impl TxStore for StudioStore<'_> {
    fn read(&self, target: &TxTarget) -> Result<Value, EditorError> {
        if mer_editor_graph::GraphDocs::handles(target) {
            return self.graphs.read(target);
        }
        let TxTarget::Setting { key, game } = target else {
            return self.level()?.read(target);
        };
        let setting = setting(self.project, key)?;
        if setting.scope == Scope::Studio {
            return Ok(studio_value(self.settings, key)
                .map_or(Value::Unit, |value| setting_to_value(&value)));
        }
        let saved = self.project.saved_values(game.as_deref());
        Ok(saved.get(key).map_or(Value::Unit, setting_to_value))
    }

    fn write(&mut self, target: &TxTarget, value: Value) -> Result<(), EditorError> {
        if mer_editor_graph::GraphDocs::handles(target) {
            return self.graphs.write(target, value);
        }
        let TxTarget::Setting { key, game } = target else {
            return self.level_mut()?.write(target, value);
        };
        let setting = setting(self.project, key)?.clone();
        if let Some(why) = setting_blocked(&setting) {
            return Err(EditorError::Store(why));
        }
        // `Unit` means not saved: back to the default.
        let accepted = match value {
            Value::Unit => None,
            other => {
                let value = value_to_setting(&other).ok_or_else(|| {
                    EditorError::Store(format!(
                        "{} takes {}, not {}",
                        setting.name,
                        setting.kind.summary(),
                        other.kind_name()
                    ))
                })?;
                let value = setting
                    .kind
                    .accept(&value)
                    .map_err(|why| EditorError::Store(format!("{}: {why}", setting.name)))?;
                if let Some(option) = value.as_str().and_then(|v| setting.kind.choice(v)) {
                    if !setting.option_live(option) {
                        return Err(EditorError::Store(format!(
                            "{} arrives in phase {}",
                            option.name,
                            setting.phase_of(&value)
                        )));
                    }
                }
                Some(value)
            }
        };
        match setting.scope {
            Scope::Studio => {
                let value = accepted.unwrap_or_else(|| setting.default.clone());
                if !set_studio_value(self.settings, key, &value) {
                    return Err(EditorError::Store(format!(
                        "{} is not kept in the studio's settings",
                        setting.name
                    )));
                }
                self.prefs_changed = true;
                Ok(())
            }
            Scope::Session => Err(EditorError::Store(
                "Session settings are set while playing and never saved.".into(),
            )),
            Scope::Game if game.is_none() => Err(EditorError::Store(
                "Add a game under engine/games to save game settings.".into(),
            )),
            _ => {
                let game = if setting.scope == Scope::Game {
                    game.as_deref()
                } else {
                    None
                };
                self.project
                    .save_setting(game, key, accepted)
                    .map_err(EditorError::Store)
            }
        }
    }

    fn snapshot(&self, entities: &[u64]) -> Result<Value, EditorError> {
        mer_editor_core::TxStore::snapshot(self.level()?, entities)
    }

    fn spawn(&mut self, entities: &[u64], snapshot: &Value) -> Result<(), EditorError> {
        self.level_mut()?.spawn(entities, snapshot)
    }

    fn despawn(&mut self, entities: &[u64]) -> Result<(), EditorError> {
        self.level_mut()?.despawn(entities)
    }

    fn create_asset(&mut self, id: &str, content: &Value) -> Result<(), EditorError> {
        self.level_mut()?.create_asset(id, content)
    }

    fn delete_asset(&mut self, id: &str) -> Result<(), EditorError> {
        self.level_mut()?.delete_asset(id)
    }
}

fn key_schema(with_value: bool) -> Json {
    let mut properties = json!({
        "key": {"type": "string", "description": "The setting's key, such as editor.max_fps."},
        "game": {"type": "string", "description": "The game, for game settings."}
    });
    let mut required = vec!["key"];
    if with_value {
        properties["value"] =
            json!({"description": "The new value: true or false, a number, or text."});
        required.push("value");
    }
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn target_of(args: &Json) -> Result<TxTarget, CommandError> {
    let key = args
        .get("key")
        .and_then(Json::as_str)
        .ok_or_else(|| CommandError::new("key is required"))?;
    let game = args.get("game").and_then(Json::as_str).map(str::to_string);
    Ok(TxTarget::setting(key, game))
}

/// `settings.set`: saves one setting's value.
pub struct SetSetting {
    pub target: TxTarget,
    pub value: Json,
    pub label: Option<String>,
}

impl EditorCommand for SetSetting {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| format!("Set {}", key_of(&self.target)))
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let value = value_from_json(&self.value, None).map_err(CommandError::new)?;
        ctx.set_document(settings_document());
        ctx.set(&self.target, value)?;
        Ok(Undo::Tracked)
    }
}

fn key_of(target: &TxTarget) -> &str {
    match target {
        TxTarget::Setting { key, .. } => key,
        _ => "a value",
    }
}

impl CommandSpec for SetSetting {
    const ID: &'static str = "settings.set";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Set a setting",
            "Saves one setting's value: the person's studio settings in studio.json, game and project settings through settings_set.",
        )
        .args({
            let mut schema = key_schema(true);
            schema["properties"]["label"] = json!({"type": "string"});
            schema
        })
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            target: target_of(args)?,
            value: args.get("value").cloned().unwrap_or(Json::Null),
            label: args.get("label").and_then(Json::as_str).map(str::to_string),
        })
    }
}

/// `settings.reset`: puts one setting back to its default.
pub struct ResetSetting {
    pub target: TxTarget,
    pub label: Option<String>,
}

impl EditorCommand for ResetSetting {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| format!("Reset {}", key_of(&self.target)))
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        ctx.set_document(settings_document());
        ctx.set(&self.target, Value::Unit)?;
        Ok(Undo::Tracked)
    }
}

impl CommandSpec for ResetSetting {
    const ID: &'static str = "settings.reset";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Reset a setting",
            "Puts one setting back to its default.",
        )
        .args({
            let mut schema = key_schema(false);
            schema["properties"]["label"] = json!({"type": "string"});
            schema
        })
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            target: target_of(args)?,
            label: args.get("label").and_then(Json::as_str).map(str::to_string),
        })
    }
}

/// `layout.reset`: puts a page's docked panels back where they started.
pub struct ResetLayout {
    pub page: String,
}

impl EditorCommand for ResetLayout {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Reset layout".into()
    }
    fn can_execute(&self, _ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        if crate::dock::default_layout(&self.page).is_some() {
            Ok(())
        } else {
            Err(Disabled::new(format!(
                "The {} page has no docked panels.",
                self.page
            )))
        }
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        ctx.request("layout.reset", json!({"page": self.page}));
        Ok(Undo::NotUndoable)
    }
}

impl CommandSpec for ResetLayout {
    const ID: &'static str = "layout.reset";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Reset layout",
            "Puts a page's docked panels back where they started. Not an undo step.",
        )
        .args(json!({
            "type": "object",
            "properties": {"page": {"type": "string", "description": "The page, such as world. The World page when left out."}},
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            page: args
                .get("page")
                .and_then(Json::as_str)
                .unwrap_or("world")
                .to_string(),
        })
    }
}

impl Studio {
    /// Runs an editor command by id as the person at the studio, then saves and applies what
    /// changed. `ctx` applies a theme or size change to the window; tests pass `None`.
    pub fn edit(
        &mut self,
        ctx: Option<&Context>,
        id: &str,
        args: Json,
    ) -> Result<Invoked, EditorError> {
        self.run_edit(ctx, |core, author, store, focus| {
            core.invoke_by_id(id, &args, author, &Grants::all(), store, focus, false)
        })
    }

    /// Runs a command a panel built, as the person at the studio.
    pub fn edit_command(
        &mut self,
        ctx: Option<&Context>,
        command: &dyn EditorCommand,
    ) -> Result<Invoked, EditorError> {
        self.run_edit(ctx, |core, author, store, focus| {
            core.invoke(command, author, &Grants::all(), store, focus, false)
        })
    }

    fn run_edit(
        &mut self,
        ctx: Option<&Context>,
        run: impl FnOnce(
            &mut EditorCore,
            &Author,
            &mut StudioStore<'_>,
            DocumentId,
        ) -> Result<Invoked, EditorError>,
    ) -> Result<Invoked, EditorError> {
        let author = Author::local(self.person());
        let focus = self.editing.focus.clone();
        let mut store = StudioStore {
            settings: &mut self.settings,
            project: &mut self.project,
            graphs: &mut self.graphs.docs,
            prefs_changed: false,
            level: self.world.level.as_mut().map(|level| &mut level.doc),
        };
        let result = run(&mut self.editing.core, &author, &mut store, focus);
        if store.prefs_changed {
            self.settings_changed(ctx);
        }
        if let Ok(invoked) = &result {
            self.host_requests(&invoked.requests);
        }
        result
    }

    /// Does what a command asked the studio to do after it ran, for the person's commands and
    /// agents' alike.
    pub(crate) fn host_requests(&mut self, requests: &[mer_editor_core::HostRequest]) {
        for request in requests {
            if request.kind == "layout.reset" {
                let page = request.args["page"].as_str().unwrap_or("world").to_string();
                crate::dock::reset(self, &page);
            }
            // Play reads the level from disk: save the open level's changes first. The
            // build has only just begun, so the game finds them.
            if request.kind == mer_editor_core::pie::commands::AUTOSAVE
                && self
                    .world
                    .level
                    .as_ref()
                    .is_some_and(|level| level.doc.is_dirty())
            {
                crate::pages::world::save_level(self);
            }
        }
    }

    /// Runs an edit and says how it went in a toast.
    pub fn edit_or_toast(&mut self, ctx: Option<&Context>, id: &str, args: Json) {
        match self.edit(ctx, id, args) {
            Ok(invoked) => {
                if let Some(outcome) = invoked.undone {
                    let what = self
                        .editing
                        .core
                        .transactions
                        .get(outcome.id())
                        .map(|tx| tx.label.clone())
                        .unwrap_or_default();
                    let verb = if invoked.id == "edit.redo" {
                        "Redid"
                    } else {
                        "Undid"
                    };
                    self.toast(format!("{verb} {}", lower_first(&what)));
                }
            }
            Err(EditorError::Disabled { reason, .. }) => self.toast(reason),
            Err(error) => {
                let text = error.to_string();
                self.toast_failure(upper_first(&text));
            }
        }
    }

    /// Applies the studio settings the editor core reads, after `studio.json` changed.
    /// Starts this session's journal in `.eucalyptus/journal/`, keeping the newest 20. Tests
    /// write none.
    pub(crate) fn open_journal(&mut self) {
        if cfg!(test) {
            return;
        }
        let root = self.project.root.clone();
        mer_editor_core::Journal::prune(&root, 19);
        self.editing
            .core
            .transactions
            .set_journal(mer_editor_core::Journal::for_session(&root));
    }

    pub(crate) fn apply_core_settings(&mut self) {
        let prefs = studio_values(&self.settings);
        for key in [MERGE_WINDOW_SETTING, UNDO_BUDGET_SETTING, KEYMAP_SETTING] {
            if let Some(value) = prefs.get(key) {
                if let Err(why) = self.editing.core.apply_setting(key, value) {
                    tracing::warn!(target: "mer.editor", key, %why, "A saved studio setting was not applied");
                }
            }
        }
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The page layouts the person arranged, by page.
pub type Layouts = BTreeMap<String, Layout>;
