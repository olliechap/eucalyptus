//! The studio's state, its settings, and the commands every surface can run.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Context, Key, KeyboardShortcut, Modifiers};
use mer_agents::{Harness, Launch};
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
    Reports,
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
    pub const MAIN: [Page; 12] = [
        Page::Home,
        Page::Tasks,
        Page::Review,
        Page::Changes,
        Page::Agents,
        Page::Engine,
        Page::World,
        Page::Story,
        Page::Content,
        Page::Reports,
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
        ("GAME", &[Page::World, Page::Story, Page::Content]),
        ("SHIP", &[Page::Reports, Page::Builds, Page::Live]),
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
            Page::Reports => "Reports",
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            scale: 1.0,
            sidebar_open: true,
            name: String::new(),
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
}

impl ProjectPrefs {
    pub const FILE: &'static str = ".eucalyptus/studio-project.json";

    fn load(root: &Path) -> Self {
        std::fs::read(root.join(Self::FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, root: &Path) {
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
    OpenAsset(String),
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
    pub changes: pages::changes::State,
    pub agents: pages::agents::State,
    pub engine: pages::engine::State,
    pub reports: pages::reports::State,
    pub builds: pages::builds::State,
    pub live: pages::live::State,
    pub settings_page: pages::settings::State,
    pub new_game: pages::new_game::State,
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
            changes: Default::default(),
            agents: Default::default(),
            engine: Default::default(),
            reports: Default::default(),
            builds: Default::default(),
            live: Default::default(),
            settings_page: Default::default(),
            new_game: Default::default(),
            commands: Vec::new(),
            launches: Vec::new(),
        };
        studio.apply_settings(ctx);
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
            self.settings.save();
            self.project.person = self.settings.name.trim().to_string();
            self.apply_settings(ctx);
        }
    }

    /// One frame: poll the project, read shortcuts, draw, then run queued commands.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.project.poll(Watch {
            assets: matches!(self.page, Page::Content | Page::World),
            changes: self.page == Page::Changes,
        });
        crate::collab::poll(ui.ctx(), self);
        self.shortcuts(ui.ctx());
        crate::shell::show(ui, self);
        let ctx = ui.ctx().clone();
        for command in std::mem::take(&mut self.commands) {
            self.execute(&ctx, command);
        }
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
        if pressed(KeyboardShortcut::new(Modifiers::NONE, Key::F5)) {
            self.run(Command::Refresh);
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
        if !self.finder.open && pressed(KeyboardShortcut::new(Modifiers::NONE, Key::Escape)) {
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
            task.state == mer_agents::TaskState::Cancelled && !self.tasks.show_cancelled;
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
            Command::OpenAsset(path) => {
                self.page = Page::Content;
                self.content.selected = Some(path);
            }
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
                self.toast("Refreshed");
            }
            Command::Copy(text, what) => {
                ctx.copy_text(text);
                self.toast(format!("Copied {what}"));
            }
            Command::Launch(harness, task) => {
                match mer_agents::open_terminal(&self.project.root, harness, task) {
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
