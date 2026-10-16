//! Everything the studio shows, read from the project folder: the task board, agent activity,
//! module specs and their settings, assets and git changes. Agents write the same files, so
//! [`Project::poll`] picks up their work while the studio is open.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime};

use mer_agent_surface::{AuditEntry, AuditLog, CallContext, Grants, Registry, ToolDesc};
use mer_agents::{
    Harness, Task, TaskChange, TaskKind, TaskState, TaskStore, HARNESSES, SERVER_NAME,
};
use mer_asset_pipeline::{find_assets, AssetKind};
use mer_knowledge::settings::{config_dir, load_catalogue, load_values};
use mer_knowledge::{load_modules, ModuleSpec};
use mer_reflect::settings::{Catalogue, Problem, Scope, SettingValue, Values};

use crate::git::{self, Changes};

/// How many audit lines the activity views keep.
const ACTIVITY: usize = 300;

/// Starts the message of a problem with a saved values file, so a reload can replace them.
const VALUE_PROBLEM: &str = "Saved values:";

/// One asset file.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    /// Relative to the project root, with `/` separators.
    pub path: String,
    pub kind: AssetKind,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
}

impl Asset {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// A harness and whether this machine and project are ready for it.
#[derive(Clone, Debug)]
pub struct HarnessStatus {
    pub harness: &'static Harness,
    /// Where its command line is, when it has one on `PATH`.
    pub installed: Option<PathBuf>,
    /// True when its config file names the Eucalyptus server.
    pub configured: bool,
}

impl HarnessStatus {
    /// True when the studio can open a terminal with this harness connected to the engine.
    pub fn ready_to_launch(&self) -> bool {
        self.harness.program.is_some() && self.installed.is_some() && self.configured
    }
}

/// What [`Project::poll`] should keep fresh, from what is on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    pub assets: bool,
    pub changes: bool,
}

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    /// Game plugin crates under `engine/games/`.
    pub games: Vec<String>,
    pub tasks: Vec<Task>,
    /// Newest last.
    pub activity: Vec<AuditEntry>,
    pub modules: Vec<ModuleSpec>,
    /// Every module's declared settings, from the `.settings.ron` files beside the specs.
    pub settings: Catalogue,
    /// Settings files that would not read, and saved values that would not load.
    pub settings_problems: Vec<Problem>,
    /// Saved values for the whole project, from `config/`.
    pub project_values: Values,
    /// Saved values for each game, from `engine/games/<game>/config/`.
    pub game_values: BTreeMap<String, Values>,
    pub assets: Vec<Asset>,
    pub changes: Changes,
    pub tools: Vec<ToolDesc>,
    pub harnesses: Vec<HarnessStatus>,
    /// True once `eucalyptus-mcp` has been built, so harnesses start it quickly.
    pub server_built: bool,
    /// Bumped whenever any data reloads, so views can cache what they derive.
    pub generation: u64,
    store: TaskStore,
    audit: AuditLog,
    registry: Option<Registry>,
    tasks_stamp: Option<SystemTime>,
    values_stamp: Vec<(PathBuf, SystemTime)>,
    audit_stamp: Option<(u64, SystemTime)>,
    pending_assets: Option<Receiver<Vec<Asset>>>,
    pending_changes: Option<Receiver<Changes>>,
    last_poll: Instant,
    last_assets: Instant,
    last_changes: Instant,
}

impl Project {
    pub fn open(root: &Path) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Project".into());
        let registry = mer_engine_mcp::engine_registry(&root, Grants::all()).ok();
        let tools = registry
            .as_ref()
            .map(|registry| registry.tools().into_iter().cloned().collect())
            .unwrap_or_default();
        let long_ago = Instant::now() - Duration::from_secs(3600);
        let mut project = Self {
            games: games(&root),
            store: TaskStore::for_project(&root),
            audit: AuditLog::for_project(&root),
            name,
            tasks: Vec::new(),
            activity: Vec::new(),
            modules: Vec::new(),
            settings: Catalogue::default(),
            settings_problems: Vec::new(),
            project_values: Values::new(),
            game_values: BTreeMap::new(),
            assets: Vec::new(),
            changes: Changes::default(),
            tools,
            harnesses: Vec::new(),
            server_built: false,
            generation: 0,
            registry,
            tasks_stamp: None,
            values_stamp: Vec::new(),
            audit_stamp: None,
            pending_assets: None,
            pending_changes: None,
            last_poll: long_ago,
            last_assets: long_ago,
            last_changes: long_ago,
            root,
        };
        project.reload_modules();
        project.reload_harnesses();
        project.poll(Watch {
            assets: true,
            changes: true,
        });
        project
    }

    /// Reloads what changed on disk. Cheap to call every frame: it checks file stamps once a
    /// second, and scans assets and git in the background.
    pub fn poll(&mut self, watch: Watch) {
        if let Some(assets) = take(&mut self.pending_assets) {
            self.assets = assets;
            self.generation += 1;
        }
        if let Some(changes) = take(&mut self.pending_changes) {
            if changes != self.changes {
                self.changes = changes;
                self.generation += 1;
            }
        }
        if self.last_poll.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_poll = Instant::now();

        let stamp = modified(self.store.dir());
        if stamp != self.tasks_stamp || self.tasks.is_empty() && stamp.is_some() {
            self.tasks_stamp = stamp;
            self.reload_tasks();
        }
        let audit_stamp = std::fs::metadata(self.audit.path())
            .ok()
            .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
        if audit_stamp != self.audit_stamp {
            self.audit_stamp = audit_stamp;
            self.activity = self.audit.tail(ACTIVITY);
            self.generation += 1;
        }
        if self.config_stamp() != self.values_stamp {
            self.reload_values();
        }
        let asset_every = if watch.assets { 10 } else { 120 };
        if self.pending_assets.is_none()
            && self.last_assets.elapsed() >= Duration::from_secs(asset_every)
        {
            self.refresh_assets();
        }
        let change_every = if watch.changes { 3 } else { 20 };
        if self.pending_changes.is_none()
            && self.last_changes.elapsed() >= Duration::from_secs(change_every)
        {
            self.refresh_changes();
        }
    }

    /// Rescans assets in the background.
    pub fn refresh_assets(&mut self) {
        self.last_assets = Instant::now();
        let root = self.root.clone();
        self.pending_assets = Some(spawn(move || scan_assets(&root)));
    }

    /// Re-runs `git status` in the background.
    pub fn refresh_changes(&mut self) {
        self.last_changes = Instant::now();
        let root = self.root.clone();
        self.pending_changes = Some(spawn(move || git::status(&root)));
    }

    /// Reloads the module specs and their settings.
    pub fn reload_modules(&mut self) {
        self.modules = load_modules(&self.root).unwrap_or_default();
        match load_catalogue(&self.root) {
            Ok(loaded) => {
                self.settings = loaded.catalogue;
                self.settings_problems = loaded.problems;
            }
            Err(err) => {
                self.settings = Catalogue::default();
                self.settings_problems = vec![Problem {
                    module: String::new(),
                    key: None,
                    message: format!("the settings files did not load: {err}"),
                }];
            }
        }
        self.reload_values();
    }

    /// Rereads the saved values in `config/` and each game's `config/`.
    fn reload_values(&mut self) {
        self.values_stamp = self.config_stamp();
        self.settings_problems
            .retain(|problem| !problem.message.starts_with(VALUE_PROBLEM));
        let mut problems = Vec::new();
        let mut load = |dir: Option<PathBuf>| {
            let dir = self.root.join(dir.unwrap_or_default());
            let (values, found) = load_values(&dir, &self.settings);
            problems.extend(found.into_iter().map(|mut problem| {
                problem.message = format!("{VALUE_PROBLEM} {}", problem.message);
                problem
            }));
            values
        };
        self.project_values = load(config_dir(Scope::Project, None));
        self.game_values = self
            .games
            .iter()
            .map(|game| (game.clone(), load(config_dir(Scope::Game, Some(game)))))
            .collect();
        self.settings_problems.extend(problems);
        self.generation += 1;
    }

    /// The saved values a game runs with: the project's and the game's.
    pub fn saved_values(&self, game: Option<&str>) -> Values {
        let mut values = self.project_values.clone();
        if let Some(saved) = game.and_then(|game| self.game_values.get(game)) {
            values.extend(saved.clone());
        }
        values
    }

    /// Saves a game or project setting through the `settings_set` tool, so the studio keeps
    /// the same rules as agents and the change is audited. `None` goes back to the default.
    pub fn save_setting(
        &mut self,
        game: Option<&str>,
        key: &str,
        value: Option<SettingValue>,
    ) -> Result<(), String> {
        let mut args = serde_json::json!({
            "key": key,
            "value": value.as_ref().map_or(serde_json::Value::Null, SettingValue::to_json),
        });
        if let Some(game) = game {
            args["game"] = game.into();
        }
        self.call_tool("settings_set", &args)?;
        self.reload_values();
        Ok(())
    }

    /// Every saved values file's path and time, to notice when an agent changes one.
    fn config_stamp(&self) -> Vec<(PathBuf, SystemTime)> {
        let dirs = std::iter::once(config_dir(Scope::Project, None)).chain(
            self.games
                .iter()
                .map(|game| config_dir(Scope::Game, Some(game))),
        );
        let mut stamp = Vec::new();
        for dir in dirs.flatten() {
            let Ok(entries) = std::fs::read_dir(self.root.join(dir)) else {
                continue;
            };
            for entry in entries.filter_map(Result::ok) {
                if let Some(time) = entry.metadata().ok().and_then(|meta| meta.modified().ok()) {
                    stamp.push((entry.path(), time));
                }
            }
        }
        stamp.sort();
        stamp
    }

    pub fn reload_harnesses(&mut self) {
        self.harnesses = HARNESSES
            .iter()
            .map(|harness| HarnessStatus {
                harness,
                installed: harness.installed(),
                configured: configured(&self.root, harness),
            })
            .collect();
        self.server_built = ["debug", "release"].iter().any(|profile| {
            let bin = self.root.join("engine/target").join(profile);
            bin.join("eucalyptus-mcp").is_file() || bin.join("eucalyptus-mcp.exe").is_file()
        });
    }

    fn reload_tasks(&mut self) {
        if let Ok(tasks) = self.store.list() {
            self.tasks = tasks;
            self.generation += 1;
        }
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == id)
    }

    /// Files a task as the person at the studio.
    pub fn create_task(
        &mut self,
        title: &str,
        intent: &str,
        kind: TaskKind,
    ) -> Result<u64, String> {
        let task = self
            .store
            .create(title, intent, kind, "studio")
            .map_err(|err| err.to_string())?;
        self.reload_tasks();
        Ok(task.id)
    }

    /// Changes a task as the person at the studio.
    pub fn update_task(&mut self, id: u64, change: TaskChange) -> Result<(), String> {
        self.store
            .apply(id, "studio", change)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("task {id} is gone"))?;
        self.reload_tasks();
        Ok(())
    }

    /// Open tasks by state: to do, in progress, in review.
    pub fn open_counts(&self) -> [usize; 3] {
        let count = |state| self.tasks.iter().filter(|task| task.state == state).count();
        [
            count(TaskState::Todo),
            count(TaskState::InProgress),
            count(TaskState::Review),
        ]
    }

    /// Runs a tool the way an agent would. The call is audited with the client `studio`.
    pub fn call_tool(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<mer_agent_surface::ToolOutput, String> {
        let registry = self
            .registry
            .as_mut()
            .ok_or("the engine tools did not load")?;
        registry
            .call(name, args, &CallContext::new("studio"))
            .map_err(|err| err.to_string())
    }

    /// The newest call from each client, newest first.
    pub fn agents_seen(&self) -> Vec<&AuditEntry> {
        let mut seen: Vec<&AuditEntry> = Vec::new();
        for entry in self.activity.iter().rev() {
            if entry.client != "studio" && !seen.iter().any(|known| known.client == entry.client) {
                seen.push(entry);
            }
        }
        seen
    }

    pub fn modules_started(&self) -> usize {
        self.modules.iter().filter(|spec| spec.started()).count()
    }

    /// The harness Run starts: the first one, in catalogue order, that is installed and set up.
    pub fn runner(&self) -> Option<&'static Harness> {
        self.harnesses
            .iter()
            .find(|status| status.ready_to_launch())
            .map(|status| status.harness)
    }
}

/// Walks up from `start` to the folder that holds `engine/Cargo.toml`, the Eucalyptus layout.
/// Falls back to `start`.
pub fn find_project_root(start: &Path) -> PathBuf {
    start
        .ancestors()
        .find(|dir| dir.join("engine/Cargo.toml").is_file())
        .unwrap_or(start)
        .to_path_buf()
}

fn scan_assets(root: &Path) -> Vec<Asset> {
    find_assets(root)
        .into_iter()
        .filter_map(|path| {
            let kind = AssetKind::of(&path)?;
            let meta = std::fs::metadata(&path).ok();
            Some(Asset {
                path: path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
                kind,
                bytes: meta.as_ref().map_or(0, |meta| meta.len()),
                modified: meta.and_then(|meta| meta.modified().ok()),
            })
        })
        .collect()
}

fn games(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join("engine/games")) else {
        return Vec::new();
    };
    let mut games: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    games.sort();
    games
}

fn configured(root: &Path, harness: &Harness) -> bool {
    let path = match harness.config_file.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            Some(home) => PathBuf::from(home).join(rest),
            None => return false,
        },
        None => root.join(harness.config_file),
    };
    std::fs::read_to_string(path).is_ok_and(|text| text.contains(SERVER_NAME))
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    receive
}

/// The value a background job sent, once it has. A job that died is dropped.
fn take<T>(pending: &mut Option<Receiver<T>>) -> Option<T> {
    use std::sync::mpsc::TryRecvError;
    let result = pending.as_ref()?.try_recv();
    match result {
        Ok(value) => {
            *pending = None;
            Some(value)
        }
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            *pending = None;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    #[test]
    fn opens_this_repository() {
        let mut project = Project::open(&repo());
        assert_eq!(project.games, ["two-up"]);
        assert!(project.modules.len() >= 50);
        assert!(project.tools.iter().any(|tool| tool.name == "tasks_create"));
        assert!(project.harnesses[0].configured, "the repo ships .mcp.json");
        let deadline = Instant::now() + Duration::from_secs(20);
        while project.assets.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            project.poll(Watch::default());
        }
        let boxed = project
            .assets
            .iter()
            .find(|asset| asset.path == "engine/content/meshes/box.gltf")
            .expect("the box mesh");
        assert_eq!(
            (boxed.name(), boxed.folder()),
            ("box.gltf", "engine/content/meshes")
        );
    }

    #[test]
    fn finds_the_root_from_inside_the_engine() {
        let root = repo().canonicalize().unwrap();
        assert_eq!(find_project_root(&root.join("engine/crates")), root);
    }
}
