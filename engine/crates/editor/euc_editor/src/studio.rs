//! The studio's state, its settings, and the commands every surface can run.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Context, Key, KeyboardShortcut, Modifiers};
use euc_agents::{Harness, Launch};
use serde::{Deserialize, Serialize};

use crate::pages;
use crate::project::{Project, Watch};
use crate::theme::{self, FontReport, Palette};

/// The places in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Tasks,
    Review,
    Changes,
    Agents,
    Engine,
    World,
    Story,
    Content,
    /// Material, animation and script graphs (graph tools).
    Graphs,
    Reports,
    /// Golden proposals beside the goldens they would replace, approved by a person.
    Goldens,
    Builds,
    Live,
    Settings,
    /// The new-game questions. Not in the sidebar: the game switcher, Home and the finder
    /// open it.
    NewGame,
}

impl Page {
    /// In sidebar order. Settings sits in the sidebar footer. `Ctrl 1` to `Ctrl 9` reach the
    /// first nine.
    pub const MAIN: [Page; 14] = [
        Page::Home,
        Page::Tasks,
        Page::Review,
        Page::Changes,
        Page::Agents,
        Page::Engine,
        Page::World,
        Page::Story,
        Page::Content,
        Page::Graphs,
        Page::Reports,
        Page::Goldens,
        Page::Builds,
        Page::Live,
    ];

    /// The sidebar's groups: a heading (empty for the first) and its pages, in `MAIN` order.
    pub const SECTIONS: [(&'static str, &'static [Page]); 3] = [
        (
            "",
            &[
                Page::Home,
                Page::Tasks,
                Page::Review,
                Page::Changes,
                Page::Agents,
                Page::Engine,
            ],
        ),
        (
            "GAME",
            &[Page::World, Page::Story, Page::Content, Page::Graphs],
        ),
        (
            "SHIP",
            &[Page::Reports, Page::Goldens, Page::Builds, Page::Live],
        ),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Tasks => "Tasks",
            Page::Review => "Review",
            Page::Changes => "Changes",
            Page::Agents => "Agents",
            Page::Engine => "Engine",
            Page::World => "World",
            Page::Story => "Story",
            Page::Content => "Content",
            Page::Graphs => "Graphs",
            Page::Reports => "Reports",
            Page::Goldens => "Goldens",
            Page::Builds => "Builds",
            Page::Live => "Live",
            Page::Settings => "Settings",
            Page::NewGame => "New game",
        }
    }

    /// The roadmap phase a page mostly waits for, shown beside it in the sidebar. `None` when
    /// most of the page works today.
    pub fn arrives(self) -> Option<&'static str> {
        match self {
            Page::Story => Some("P5"),
            Page::Live => Some("P6"),
            _ => None,
        }
    }

    /// The `Ctrl` digit that opens the page.
    pub fn shortcut(self) -> Option<usize> {
        Page::MAIN
            .iter()
            .position(|page| *page == self)
            .filter(|index| *index < 9)
            .map(|index| index + 1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

/// A person's preferences, the same in every project: `studio.json` in their user settings
/// folder (see [`Settings::path`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Interface zoom: 1.0 is 100%.
    pub scale: f32,
    pub sidebar_open: bool,
    /// The person at the studio. Tasks they file and approvals they give carry this name, and
    /// `agents/people.ron` gives it roles.
    pub name: String,
    /// `editor.tx_merge_window_ms`: edits closer together than this are one undo step.
    pub merge_window_ms: u64,
    /// `editor.undo_budget_mb`: memory kept for undo history.
    pub undo_budget_mb: u64,
    /// `editor.keymap`: the shortcut preset.
    pub keymap: String,
    /// `editor.agent.serve`: agents connected to this project get this studio's editor tools.
    pub serve_agents: bool,
    /// Docked page layouts the person arranged, by page.
    pub layouts: crate::editing::Layouts,
    /// Other modules' Studio-scope settings by key, such as `world_editor.snap.grid_m` or
    /// `graph.lod_zoom_threshold`.
    pub values: std::collections::BTreeMap<String, euc_reflect::settings::SettingValue>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            scale: 1.0,
            sidebar_open: true,
            name: String::new(),
            merge_window_ms: euc_editor_core::DEFAULT_MERGE_WINDOW_MS,
            undo_budget_mb: euc_editor_core::DEFAULT_UNDO_BUDGET_MB,
            keymap: "default".into(),
            serve_agents: false,
            layouts: Default::default(),
            values: Default::default(),
        }
    }
}

impl Settings {
    /// Where older studios kept these, inside the project. Read once when the user file is
    /// missing.
    pub const OLD_FILE: &'static str = ".eucalyptus/studio.json";

    /// `$EUCALYPTUS_CONFIG_DIR/studio.json`, else the platform's user settings folder:
    /// `~/.config/eucalyptus` (or `$XDG_CONFIG_HOME`), `%APPDATA%\Eucalyptus` on Windows.
    pub fn path() -> Option<PathBuf> {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let dir = env("EUCALYPTUS_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| env("XDG_CONFIG_HOME").map(|dir| PathBuf::from(dir).join("eucalyptus")))
            .or_else(|| env("APPDATA").map(|dir| PathBuf::from(dir).join("Eucalyptus")))
            .or_else(|| env("HOME").map(|dir| PathBuf::from(dir).join(".config/eucalyptus")))?;
        Some(dir.join("studio.json"))
    }

    /// Where the preferences live, for people to read.
    pub fn location() -> String {
        let path = Self::path().map_or_else(
            || "studio.json in your user settings folder".to_string(),
            |path| path.display().to_string().replace('\\', "/"),
        );
        match std::env::var_os("HOME") {
            Some(home) => path.replacen(&home.to_string_lossy().replace('\\', "/"), "~", 1),
            None => path,
        }
    }

    fn load(root: &Path) -> Self {
        // Tests start from the defaults: the person's own file (a layout with a panel closed,
        // a theme) must not change what a test sees, as it never does on a clean CI machine.
        if cfg!(test) {
            return Self::default();
        }
        let read = |path: PathBuf| {
            std::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        };
        Self::path()
            .and_then(read)
            .or_else(|| read(root.join(Self::OLD_FILE)))
            .unwrap_or_default()
    }

    fn save(&self) {
        // Tests change settings in memory only; they never write the person's file.
        if cfg!(test) {
            return;
        }
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// What the studio remembers about one project: `<project>/.eucalyptus/studio-project.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectPrefs {
    /// The game the studio shows, when the project has several.
    pub game: Option<String>,
    /// Play's launch options for this machine, by game folder name.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub play: std::collections::BTreeMap<String, GameLaunchPrefs>,
}

/// What one person gives Play for one game on their machine: the values its `game.ron` asks
/// for (a data pack outside the repository) and arguments of their own. Kept out of git,
/// because the paths are this machine's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameLaunchPrefs {
    /// By the input's id in `game.ron`.
    pub values: std::collections::BTreeMap<String, String>,
    /// More arguments, after the game's own, as typed: quotes keep spaces.
    pub args: String,
}

impl GameLaunchPrefs {
    pub fn is_empty(&self) -> bool {
        self.values.values().all(|value| value.trim().is_empty()) && self.args.trim().is_empty()
    }
}

impl ProjectPrefs {
    pub const FILE: &'static str = ".eucalyptus/studio-project.json";

    fn load(root: &Path) -> Self {
        // As with `Settings`: tests on the repository never see or change the person's picks.
        if cfg!(test) {
            return Self::default();
        }
        std::fs::read(root.join(Self::FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, root: &Path) {
        if cfg!(test) {
            return;
        }
        let path = root.join(Self::FILE);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Something a button, shortcut or the command palette can ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Go(Page),
    NewTask,
    OpenTask(u64),
    /// Show the golden proposals, of one task when there is one.
    OpenGoldens(Option<u64>),
    OpenAsset(String),
    /// Open a material, animation or script graph on the Graphs page, by project path.
    OpenGraph(String),
    OpenModule(String),
    OpenChange(String),
    /// Show a setting, by key, on the Settings page.
    OpenSetting(String),
    /// Open a page with its filter set to this text: the finder's "Show all".
    Search(Page, String),
    /// Show this game across the studio.
    SetGame(String),
    /// Ask the new-game questions.
    NewGame,
    ToggleSidebar,
    ToggleTheme,
    Refresh,
    Copy(String, &'static str),
    /// Open a terminal at the project with this harness in it, on a task when there is one.
    Launch(&'static Harness, Option<u64>),
    /// Run an editor command by id with JSON arguments, as the person (`euc_editor_core`).
    Edit(String, serde_json::Value),
    /// Undo or redo the person's last step in the focused document.
    Undo,
    Redo,
    /// Show the edit history on the World page.
    ShowHistory,
}

/// A short message at the bottom of the window.
pub struct Toast {
    pub text: String,
    pub at: Instant,
    /// True when something went wrong. It stays up longer.
    pub failed: bool,
}

impl Toast {
    pub fn life(&self) -> Duration {
        Duration::from_millis(if self.failed { 6000 } else { 2600 })
    }
}

/// The command palette's state.
#[derive(Default)]
pub struct Finder {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    /// What it searches, rebuilt only when the project's data changes.
    pub cache: crate::shell::FinderCache,
}

pub struct Studio {
    pub project: Project,
    pub page: Page,
    pub settings: Settings,
    pub prefs: ProjectPrefs,
    pub fonts: FontReport,
    pub palette: Palette,
    pub finder: Finder,
    pub toasts: Vec<Toast>,
    pub home: pages::home::State,
    pub tasks: pages::tasks::State,
    pub review: pages::review::State,
    pub world: pages::world::State,
    pub story: pages::story::State,
    pub content: pages::content::State,
    pub graphs: pages::graphs::State,
    pub changes: pages::changes::State,
    pub agents: pages::agents::State,
    pub engine: pages::engine::State,
    pub reports: pages::reports::State,
    pub goldens: pages::goldens::State,
    pub builds: pages::builds::State,
    pub live: pages::live::State,
    pub settings_page: pages::settings::State,
    pub new_game: pages::new_game::State,
    /// Commands, transactions and undo, the selection and plugin panels.
    pub editing: crate::editing::Editing,
    /// Docked page layouts and plugin panels.
    pub docks: crate::dock::Docks,
    /// Docked panels' own state.
    pub panels: crate::panels::State,
    /// This studio's editor tools, served to agents while the person lets them drive it.
    pub serve: crate::serve::State,
    /// Play: the launcher the studio set and whether a game ran last frame.
    pub play: crate::play::State,
    commands: Vec<Command>,
    /// Terminals Run and Launch opened, until their program exits.
    launches: Vec<Launch>,
}

impl Studio {
    /// Opens the project at `root` and styles `ctx`.
    pub fn new(ctx: &Context, root: &Path) -> Self {
        let fonts = theme::install_fonts(ctx);
        let mut project = Project::open(root);
        let settings = Settings::load(&project.root);
        let prefs = ProjectPrefs::load(&project.root);
        project.person = settings.name.clone();
        let mut studio = Self {
            project,
            page: Page::Home,
            palette: Palette::dark(),
            settings,
            prefs,
            fonts,
            finder: Finder::default(),
            toasts: Vec::new(),
            home: Default::default(),
            tasks: Default::default(),
            review: Default::default(),
            world: Default::default(),
            story: Default::default(),
            content: Default::default(),
            graphs: Default::default(),
            changes: Default::default(),
            agents: Default::default(),
            engine: Default::default(),
            reports: Default::default(),
            goldens: Default::default(),
            builds: Default::default(),
            live: Default::default(),
            settings_page: Default::default(),
            new_game: Default::default(),
            editing: Default::default(),
            docks: Default::default(),
            panels: Default::default(),
            serve: Default::default(),
            play: Default::default(),
            commands: Vec::new(),
            launches: Vec::new(),
        };
        let graph_root = studio.project.root.clone();
        studio.graphs.docs.set_root(Some(graph_root));
        studio.apply_settings(ctx);
        studio.apply_core_settings();
        studio.open_journal();
        tracing::info!(target: "euc.editor", root = %studio.project.root.display(), "Opened the project");
        studio
    }

    pub fn root(&self) -> &PathBuf {
        &self.project.root
    }

    /// The game the studio shows: the one picked in the sidebar, else the first.
    pub fn game(&self) -> Option<&str> {
        let games = &self.project.games;
        self.prefs
            .game
            .as_deref()
            .filter(|game| games.iter().any(|known| known == game))
            .or(games.first().map(String::as_str))
    }

    /// The person at the studio, as their tasks and approvals record them: their name, or
    /// `studio` until they give one.
    pub fn person(&self) -> &str {
        self.project.author()
    }

    /// Queues a command for the end of the frame.
    pub fn run(&mut self, command: Command) {
        self.commands.push(command);
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast {
            text: text.into(),
            at: Instant::now(),
            failed: false,
        });
    }

    pub fn toast_failure(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast {
            text: text.into(),
            at: Instant::now(),
            failed: true,
        });
    }

    fn apply_settings(&mut self, ctx: &Context) {
        self.palette = match self.settings.theme {
            ThemeChoice::Dark => Palette::dark(),
            ThemeChoice::Light => Palette::light(),
        };
        theme::apply(ctx, self.palette);
        ctx.set_zoom_factor(self.settings.scale.clamp(0.75, 2.0));
    }

    pub fn change_settings(&mut self, ctx: &Context, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        change(&mut self.settings);
        if self.settings != before {
            self.settings_changed(Some(ctx));
        }
    }

    /// Saves `studio.json` after a change and applies it: to the window when there is one.
    pub(crate) fn settings_changed(&mut self, ctx: Option<&Context>) {
        self.settings.save();
        self.project.person = self.settings.name.trim().to_string();
        if let Some(ctx) = ctx {
            self.apply_settings(ctx);
        }
        self.apply_core_settings();
    }

    /// One frame: poll the project, read shortcuts, draw, then run queued commands.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.project.poll(Watch {
            assets: matches!(self.page, Page::Content | Page::World | Page::Graphs),
            changes: self.page == Page::Changes,
        });
        crate::collab::poll(ui.ctx(), self);
        crate::play::sync(self, Some(ui.ctx()));
        // Ctrl Z acts on the open level while World shows it.
        self.editing.focus =
            crate::pages::world::edit_focus(self).unwrap_or_else(crate::editing::settings_document);
        self.shortcuts(ui.ctx());
        crate::shell::show(ui, self);
        let ctx = ui.ctx().clone();
        for command in std::mem::take(&mut self.commands) {
            self.execute(&ctx, command);
        }
        for command in std::mem::take(&mut self.editing.queued) {
            if let Err(error) = self.edit_command(Some(&ctx), command.as_ref()) {
                self.toast_failure(error.to_string());
            }
        }
        crate::serve::poll(self, &ctx);
        let mut failures = Vec::new();
        self.launches.retain_mut(|launch| match launch.poll() {
            None => true,
            Some(Ok(())) => false,
            Some(Err(error)) => {
                failures.push(error);
                false
            }
        });
        for error in failures {
            self.toast_failure(format!("The terminal did not open. {error}"));
        }
        self.toasts
            .retain(|toast| toast.at.elapsed() < toast.life());
        // Agents change files while the studio is open; look again soon.
        ctx.request_repaint_after(Duration::from_millis(1000));
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let command = |key| KeyboardShortcut::new(Modifiers::COMMAND, key);
        let pressed = |shortcut: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&shortcut));
        if pressed(command(Key::K)) {
            self.finder.open = !self.finder.open;
            self.finder.query.clear();
            self.finder.selected = 0;
        }
        // The finder has the keyboard while it is open.
        if self.finder.open {
            return;
        }
        if pressed(command(Key::B)) {
            self.run(Command::ToggleSidebar);
        }
        if pressed(command(Key::N)) {
            self.run(Command::NewTask);
        }
        if pressed(command(Key::Comma)) {
            self.run(Command::Go(Page::Settings));
        }
        // Play, through the keymap: Alt P plays, Shift F5 stops, F10 steps. Shift F5 is read
        // before F5, which would take it too.
        if !ctx.egui_wants_keyboard_input() {
            let chords = [
                (Modifiers::ALT, Key::P, "Alt+P"),
                (Modifiers::SHIFT, Key::F5, "Shift+F5"),
                (Modifiers::NONE, Key::F10, "F10"),
            ];
            for (modifiers, key, chord) in chords {
                if pressed(KeyboardShortcut::new(modifiers, key)) {
                    if let Some(id) = self.editing.core.keymap.command_for(chord, None) {
                        self.run(Command::Edit(id.to_string(), serde_json::json!({})));
                    }
                }
            }
        }
        if pressed(KeyboardShortcut::new(Modifiers::NONE, Key::F5)) {
            self.run(Command::Refresh);
        }
        // Undo and redo, through the keymap. A text field keeps its own undo.
        if !ctx.egui_wants_keyboard_input() {
            let chords = [
                (
                    Modifiers::COMMAND | Modifiers::SHIFT,
                    Key::Z,
                    "Ctrl+Shift+Z",
                ),
                (Modifiers::COMMAND, Key::Z, "Ctrl+Z"),
                (Modifiers::COMMAND, Key::Y, "Ctrl+Y"),
            ];
            for (modifiers, key, chord) in chords {
                if pressed(KeyboardShortcut::new(modifiers, key)) {
                    if let Some(id) = self.editing.core.keymap.command_for(chord, None) {
                        self.run(Command::Edit(id.to_string(), serde_json::json!({})));
                    }
                }
            }
        }
        let digits = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ];
        for (key, page) in digits.into_iter().zip(Page::MAIN) {
            if pressed(command(key)) {
                self.run(Command::Go(page));
            }
        }
        // World keeps Escape for its own selection and tools.
        if !self.finder.open
            && self.page != Page::World
            && pressed(KeyboardShortcut::new(Modifiers::NONE, Key::Escape))
        {
            pages::close_detail(self);
        }
    }

    /// Makes sure the board shows task `id`: clears a filter that hides it, and shows cancelled
    /// tasks when it is one. Says so when it clears the filter.
    fn reveal_task(&mut self, id: u64) {
        use crate::pages::tasks::model::{haystack, Filter, GameFilter, Query};
        let Some(task) = self.project.task(id) else {
            return;
        };
        let filter = &self.tasks.filter;
        let hidden_by_filter = !filter.keeps(
            task,
            &haystack(task),
            &Query::parse(&filter.text),
            self.game(),
        );
        let other_game = !task.meta.game.is_empty() && Some(task.meta.game.as_str()) != self.game();
        let cancelled =
            task.state == euc_agents::TaskState::Cancelled && !self.tasks.show_cancelled;
        if hidden_by_filter {
            self.tasks.filter = Filter {
                game: if other_game {
                    GameFilter::All
                } else {
                    GameFilter::Active
                },
                ..Filter::default()
            };
            self.toast(format!("Cleared the Tasks filter to show #{id}"));
        }
        if cancelled {
            self.tasks.show_cancelled = true;
        }
    }

    fn execute(&mut self, ctx: &Context, command: Command) {
        match command {
            Command::Go(page) => self.page = page,
            Command::NewTask => {
                self.page = Page::Home;
                self.home.focus = true;
            }
            Command::OpenTask(id) => {
                self.page = Page::Tasks;
                self.tasks.selected = Some(id);
                self.reveal_task(id);
            }
            Command::OpenGoldens(task) => {
                self.page = Page::Goldens;
                self.goldens.view = pages::goldens::View::Waiting;
                self.goldens.task = task;
            }
            Command::OpenAsset(path) => {
                self.page = Page::Content;
                self.content.selected = Some(path);
            }
            Command::OpenGraph(path) => pages::graphs::open(self, &path),
            Command::OpenModule(name) => {
                self.page = Page::Engine;
                self.engine.selected = Some(name);
            }
            Command::OpenChange(path) => {
                self.page = Page::Changes;
                self.changes.select(path);
            }
            Command::OpenSetting(key) => {
                if let Some(module) = self.project.settings.owner(&key) {
                    let group = module.group.clone();
                    self.page = Page::Settings;
                    self.settings_page.open(&group, key);
                }
            }
            Command::Search(page, text) => {
                self.page = page;
                match page {
                    Page::Tasks => {
                        self.tasks.filter.text = text;
                        self.tasks.selected = None;
                    }
                    Page::Content => {
                        self.content.filter = text;
                        self.content.shelf = None;
                        self.content.folder = None;
                        self.content.only_in_folder = false;
                    }
                    Page::Changes => self.changes.filter = text,
                    // Settings and Engine keep their filters to themselves for now, so those
                    // pages open unfiltered.
                    _ => {}
                }
            }
            Command::SetGame(game) => {
                if self.prefs.game.as_deref() != Some(game.as_str()) {
                    self.prefs.game = Some(game);
                    self.prefs.save(&self.project.root);
                }
            }
            Command::NewGame => {
                self.new_game.start(&self.project.root, self.page);
                self.page = Page::NewGame;
            }
            Command::ToggleSidebar => self.change_settings(ctx, |settings| {
                settings.sidebar_open = !settings.sidebar_open
            }),
            Command::ToggleTheme => self.change_settings(ctx, |settings| {
                settings.theme = match settings.theme {
                    ThemeChoice::Dark => ThemeChoice::Light,
                    ThemeChoice::Light => ThemeChoice::Dark,
                }
            }),
            Command::Refresh => {
                self.project.reload_tasks_now();
                self.project.reload_people();
                self.project.reload_modules();
                self.project.reload_harnesses();
                self.project.refresh_assets();
                self.project.refresh_changes();
                self.project.refresh_goldens_now();
                self.toast("Refreshed");
            }
            Command::Copy(text, what) => {
                ctx.copy_text(text);
                self.toast(format!("Copied {what}"));
            }
            Command::Edit(id, args) => self.edit_or_toast(Some(ctx), &id, args),
            Command::Undo => self.edit_or_toast(Some(ctx), "edit.undo", serde_json::json!({})),
            Command::Redo => self.edit_or_toast(Some(ctx), "edit.redo", serde_json::json!({})),
            Command::ShowHistory => {
                self.page = Page::World;
                crate::dock::focus(self, "world", "core.history");
            }
            Command::Launch(harness, task) => {
                match euc_agents::open_terminal(&self.project.root, harness, task) {
                    Ok(launch) => {
                        self.launches.push(launch);
                        if let Some(id) = task {
                            self.project.record_run(id, harness.id);
                        }
                        self.toast(match task {
                            Some(id) => format!("Opening {} on task #{id}", harness.name),
                            None => format!("Opening {}", harness.name),
                        });
                    }
                    Err(error) => self.toast_failure(error),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_fill_in_missing_fields() {
        let settings: Settings = serde_json::from_str(r#"{"theme": "light"}"#).unwrap();
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.scale, 1.0);
        assert!(settings.sidebar_open);
        assert_eq!(settings.name, "");
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    }

    #[test]
    fn the_first_nine_pages_have_digits_and_sections_cover_the_sidebar() {
        assert_eq!(Page::Home.shortcut(), Some(1));
        assert_eq!(Page::Content.shortcut(), Some(9));
        assert_eq!(Page::Live.shortcut(), None);
        let listed: Vec<Page> = Page::SECTIONS
            .iter()
            .flat_map(|(_, pages)| pages.iter().copied())
            .collect();
        assert_eq!(listed, Page::MAIN);
    }
}
