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
    World,
    Content,
    Changes,
    Agents,
    Engine,
    Settings,
}

impl Page {
    /// In sidebar order. Settings sits in the sidebar footer.
    pub const MAIN: [Page; 7] = [
        Page::Home,
        Page::Tasks,
        Page::World,
        Page::Content,
        Page::Changes,
        Page::Agents,
        Page::Engine,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::Tasks => "Tasks",
            Page::World => "World",
            Page::Content => "Content",
            Page::Changes => "Changes",
            Page::Agents => "Agents",
            Page::Engine => "Engine",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
}

/// Preferences, kept in `<project>/.eucalyptus/studio.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Interface zoom: 1.0 is 100%.
    pub scale: f32,
    pub sidebar_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::Dark,
            scale: 1.0,
            sidebar_open: true,
        }
    }
}

impl Settings {
    pub const FILE: &'static str = ".eucalyptus/studio.json";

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
}

pub struct Studio {
    pub project: Project,
    pub page: Page,
    pub settings: Settings,
    pub fonts: FontReport,
    pub palette: Palette,
    pub finder: Finder,
    pub toasts: Vec<Toast>,
    pub home: pages::home::State,
    pub tasks: pages::tasks::State,
    pub world: pages::world::State,
    pub content: pages::content::State,
    pub changes: pages::changes::State,
    pub agents: pages::agents::State,
    pub engine: pages::engine::State,
    pub settings_page: pages::settings::State,
    commands: Vec<Command>,
    /// Terminals Run and Launch opened, until their program exits.
    launches: Vec<Launch>,
}

impl Studio {
    /// Opens the project at `root` and styles `ctx`.
    pub fn new(ctx: &Context, root: &Path) -> Self {
        let fonts = theme::install_fonts(ctx);
        let project = Project::open(root);
        let settings = Settings::load(&project.root);
        let mut studio = Self {
            project,
            page: Page::Home,
            palette: Palette::dark(),
            settings,
            fonts,
            finder: Finder::default(),
            toasts: Vec::new(),
            home: Default::default(),
            tasks: Default::default(),
            world: Default::default(),
            content: Default::default(),
            changes: Default::default(),
            agents: Default::default(),
            engine: Default::default(),
            settings_page: Default::default(),
            commands: Vec::new(),
            launches: Vec::new(),
        };
        studio.apply_settings(ctx);
        studio
    }

    pub fn root(&self) -> &PathBuf {
        &self.project.root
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
            self.settings.save(&self.project.root);
            self.apply_settings(ctx);
        }
    }

    /// One frame: poll the project, read shortcuts, draw, then run queued commands.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.project.poll(Watch {
            assets: matches!(self.page, Page::Content | Page::World),
            changes: self.page == Page::Changes,
        });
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
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    }
}
