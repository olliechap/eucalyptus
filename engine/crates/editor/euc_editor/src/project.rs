//! Everything the studio shows, read from the project folder: the task board, agent activity,
//! module specs and their settings, assets and git changes. Agents write the same files, so
//! [`Project::poll`] picks up their work while the studio is open.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use euc_agent_surface::{AuditEntry, AuditLog, CallContext, Grants, Registry, ToolDesc};
use euc_agents::{
    Harness, Task, TaskChange, TaskKind, TaskMeta, TaskRun, TaskState, TaskStore, HARNESSES,
    SERVER_NAME,
};
use euc_asset_pipeline::{scan_assets as scan_files, AssetFormat, AssetKind};
use euc_collab::{CollabPolicy, SourceState, SourceStates, VcsProvider};
use euc_collab_vcs::GitBackend;
use euc_knowledge::settings::{config_dir, load_catalogue, load_values};
use euc_knowledge::{load_modules, ModuleSpec};
use euc_reflect::settings::{Catalogue, Problem, Scope, SettingValue, Values};

use crate::git::{self, Changes};
use crate::goldens::Goldens;
use crate::people::People;

/// How many audit lines the activity views keep at first; [`Project::load_older_activity`]
/// reads further back.
pub const ACTIVITY: usize = 300;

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

    /// The file format, from the extension. Every scanned asset has one.
    pub fn format(&self) -> Option<AssetFormat> {
        AssetFormat::of(Path::new(&self.path))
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
    /// By id.
    pub tasks: Vec<Task>,
    /// Newest last.
    pub activity: Vec<AuditEntry>,
    /// Lines in the whole audit history, across its rolled segments.
    pub activity_total: usize,
    /// The person at the studio; empty until they give a name in Settings.
    pub person: String,
    /// Roles and protected areas from `agents/`.
    pub people: People,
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
    /// True when the asset scan stopped at [`euc_asset_pipeline::MAX_WALK`] entries, so
    /// `assets` is only the first part of the project.
    pub assets_truncated: bool,
    pub changes: Changes,
    /// Approved goldens and golden proposals, from `goldens/` and `verify/golden-proposals/`.
    pub goldens: Goldens,
    /// The repository, once it opened. Calls that change it run on a job (`crate::collab`).
    pub vcs: Option<Arc<GitBackend>>,
    /// Hard-lock patterns, submit checks and the agent changelist limit, from the settings.
    pub policy: CollabPolicy,
    /// Each changed or locked file's state, for badges, by path from the repository root.
    pub sources: SourceStates,
    /// The project folder's path inside the repository, `/`-terminated, empty at the top.
    pub repo_prefix: String,
    pub tools: Vec<ToolDesc>,
    pub harnesses: Vec<HarnessStatus>,
    /// True once `eucalyptus-mcp` has been built, so harnesses start it quickly.
    pub server_built: bool,
    /// Bumped whenever any data reloads, so views can cache what they derive.
    pub generation: u64,
    store: TaskStore,
    audit: AuditLog,
    registry: Option<Registry>,
    /// Each task file's time, to reread only the files that changed.
    task_stamps: BTreeMap<u64, SystemTime>,
    pending_tasks: Option<Receiver<TaskScan>>,
    values_stamp: Vec<(PathBuf, SystemTime)>,
    audit_stamp: Option<(u64, SystemTime)>,
    /// How many audit lines the activity views hold now.
    activity_keep: usize,
    pending_activity: Option<Receiver<(Vec<AuditEntry>, usize)>>,
    people_stamp: Vec<Option<SystemTime>>,
    pending_assets: Option<Receiver<(Vec<Asset>, bool)>>,
    pending_changes: Option<Receiver<Changes>>,
    pending_goldens: Option<Receiver<Goldens>>,
    last_poll: Instant,
    last_assets: Instant,
    last_changes: Instant,
    last_goldens: Instant,
}

impl Project {
    pub fn open(root: &Path) -> Self {
        let root = root
            .canonicalize()
            .map(|path| plain_path(&path))
            .unwrap_or_else(|_| root.to_path_buf());
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Project".into());
        let registry = euc_engine_mcp::engine_registry(&root, Grants::all()).ok();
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
            activity_total: 0,
            person: String::new(),
            people: People::load(&root),
            modules: Vec::new(),
            settings: Catalogue::default(),
            settings_problems: Vec::new(),
            project_values: Values::new(),
            game_values: BTreeMap::new(),
            assets: Vec::new(),
            assets_truncated: false,
            changes: Changes::default(),
            goldens: Goldens::default(),
            vcs: None,
            policy: CollabPolicy::default(),
            sources: SourceStates::default(),
            repo_prefix: String::new(),
            tools,
            harnesses: Vec::new(),
            server_built: false,
            generation: 0,
            registry,
            task_stamps: BTreeMap::new(),
            pending_tasks: None,
            values_stamp: Vec::new(),
            audit_stamp: None,
            activity_keep: ACTIVITY,
            pending_activity: None,
            people_stamp: Vec::new(),
            pending_assets: None,
            pending_changes: None,
            pending_goldens: None,
            last_poll: long_ago,
            last_assets: long_ago,
            last_changes: long_ago,
            last_goldens: long_ago,
            root,
        };
        project.reload_modules();
        project.reload_harnesses();
        project.reload_tasks_now();
        project.refresh_goldens_now();
        project.people_stamp = project.people_files_stamp();
        project.poll(Watch {
            assets: true,
            changes: true,
        });
        project
    }

    /// Reloads what changed on disk. Cheap to call every frame: it checks file stamps once a
    /// second, and scans assets and git in the background.
    pub fn poll(&mut self, watch: Watch) {
        if let Some((assets, truncated)) = take(&mut self.pending_assets) {
            self.assets = assets;
            self.assets_truncated = truncated;
            self.generation += 1;
        }
        if let Some(changes) = take(&mut self.pending_changes) {
            if changes != self.changes {
                self.changes = changes;
                self.reread_sources();
                self.generation += 1;
            }
        }
        if let Some(goldens) = take(&mut self.pending_goldens) {
            if goldens != self.goldens {
                self.goldens = goldens;
                self.generation += 1;
            }
        }
        if let Some(scan) = take(&mut self.pending_tasks) {
            self.merge_tasks(scan);
        }
        if let Some((activity, total)) = take(&mut self.pending_activity) {
            self.activity = activity;
            self.activity_total = total;
            self.generation += 1;
        }
        if self.last_poll.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_poll = Instant::now();

        // Task files and the audit log are read on background threads: with thousands of
        // tasks, or a long history, reading them would hold up the frame.
        if self.pending_tasks.is_none() {
            let dir = self.store.dir().to_path_buf();
            let known = self.task_stamps.clone();
            self.pending_tasks = Some(spawn(move || scan_tasks(&dir, &known)));
        }
        let audit_stamp = std::fs::metadata(self.audit.path())
            .ok()
            .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
        if audit_stamp != self.audit_stamp && self.pending_activity.is_none() {
            self.audit_stamp = audit_stamp;
            self.read_activity();
        }
        let people = self.people_files_stamp();
        if people != self.people_stamp {
            self.people_stamp = people;
            self.reload_people();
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
        // Agents propose goldens while the studio is open; the folders are small.
        if self.pending_goldens.is_none() && self.last_goldens.elapsed() >= Duration::from_secs(2) {
            self.last_goldens = Instant::now();
            let root = self.root.clone();
            self.pending_goldens = Some(spawn(move || Goldens::scan(&root)));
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

    /// Rereads the goldens now, after the studio approved or rejected some.
    pub fn refresh_goldens_now(&mut self) {
        self.pending_goldens = None;
        self.last_goldens = Instant::now();
        let goldens = Goldens::scan(&self.root);
        if goldens != self.goldens {
            self.goldens = goldens;
            self.generation += 1;
        }
    }

    /// Re-runs `git status` in the background. Opens the repository first when it is not open,
    /// or reopens it when the person's name changed, so locks carry their name.
    pub fn refresh_changes(&mut self) {
        self.last_changes = Instant::now();
        let opened = self.open_vcs();
        self.pending_changes = Some(spawn(move || match &opened {
            Ok(vcs) => git::status(Ok(vcs)),
            Err(error) => git::status(Err(error)),
        }));
    }

    /// The repository, opened on first use.
    pub fn open_vcs(&mut self) -> Result<Arc<GitBackend>, String> {
        let person = self.person.trim().to_string();
        if let Some(vcs) = &self.vcs {
            if person.is_empty() || vcs.person() == person {
                return Ok(vcs.clone());
            }
        }
        let vcs = git::open(&self.root, &person)?;
        self.repo_prefix = self
            .root
            .strip_prefix(vcs.root())
            .ok()
            .map(git::slash)
            .filter(|prefix| !prefix.is_empty())
            .map(|prefix| format!("{prefix}/"))
            .unwrap_or_default();
        self.vcs = Some(vcs.clone());
        Ok(vcs)
    }

    /// The source-control state of a file, by its path from the project folder.
    pub fn source_state(&self, path: &str) -> SourceState {
        self.sources.get(&format!("{}{path}", self.repo_prefix))
    }

    fn reread_sources(&mut self) {
        self.sources =
            SourceStates::new(&self.changes.statuses(), &self.changes.locks, &self.policy);
    }

    /// Writes a project file, unless it needs a hard lock that someone else holds: then it
    /// refuses and says who. Every studio save over a project file goes through here.
    pub fn write_file(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let (root, path) = match &self.vcs {
            Some(vcs) => (
                vcs.root().to_path_buf(),
                format!("{}{path}", self.repo_prefix),
            ),
            None => (self.root.clone(), path.to_string()),
        };
        euc_collab::write_guarded(
            &root,
            Path::new(&path),
            bytes,
            &self.policy,
            &self.changes.locks,
        )
        .map_err(|err| err.to_string())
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
        self.policy = CollabPolicy::from_values(&self.project_values);
        self.reread_sources();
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

    /// Rereads every task file now, on this thread. Polling does it in the background.
    pub fn reload_tasks_now(&mut self) {
        let scan = scan_tasks(self.store.dir(), &BTreeMap::new());
        self.tasks.clear();
        self.task_stamps.clear();
        self.merge_tasks(scan);
        self.generation += 1;
    }

    fn merge_tasks(&mut self, scan: TaskScan) {
        if scan.changed.is_empty() && scan.gone.is_empty() {
            return;
        }
        for id in &scan.gone {
            self.task_stamps.remove(id);
        }
        self.tasks.retain(|task| !scan.gone.contains(&task.id));
        for (task, stamp) in scan.changed {
            self.task_stamps.insert(task.id, stamp);
            match self.tasks.binary_search_by_key(&task.id, |known| known.id) {
                Ok(index) => self.tasks[index] = task,
                Err(index) => self.tasks.insert(index, task),
            }
        }
        self.generation += 1;
    }

    /// Takes one task's file back in after the studio wrote it.
    fn reload_task(&mut self, id: u64) {
        let path = self.store.dir().join(format!("{id}.json"));
        if let (Ok(Some(task)), Some(stamp)) = (self.store.get(id), modified(&path)) {
            self.merge_tasks(TaskScan {
                changed: vec![(task, stamp)],
                gone: Vec::new(),
            });
        }
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.tasks
            .binary_search_by_key(&id, |task| task.id)
            .ok()
            .map(|index| &self.tasks[index])
    }

    /// The name the studio writes on tasks and notes: the person's, or `studio`.
    pub fn author(&self) -> &str {
        if self.person.trim().is_empty() {
            "studio"
        } else {
            self.person.trim()
        }
    }

    /// Files a task as the person at the studio.
    pub fn create_task(
        &mut self,
        title: &str,
        intent: &str,
        kind: TaskKind,
    ) -> Result<u64, String> {
        self.create_task_with(title, intent, kind, TaskMeta::default())
    }

    /// Files a task with its plan fields, as the person at the studio.
    pub fn create_task_with(
        &mut self,
        title: &str,
        intent: &str,
        kind: TaskKind,
        meta: TaskMeta,
    ) -> Result<u64, String> {
        let author = self.author().to_string();
        let task = self
            .store
            .create_with(title, intent, kind, &author, meta)
            .map_err(|err| err.to_string())?;
        self.reload_task(task.id);
        Ok(task.id)
    }

    /// Changes a task as the person at the studio.
    pub fn update_task(&mut self, id: u64, change: TaskChange) -> Result<(), String> {
        let author = self.author().to_string();
        self.store
            .apply(id, &author, change)
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("task {id} is gone"))?;
        self.reload_task(id);
        Ok(())
    }

    /// Records that Run opened `harness` on task `id`.
    pub fn record_run(&mut self, id: u64, harness: &str) {
        let run = TaskRun {
            harness: harness.to_string(),
            started_ms: now_ms(),
            ..TaskRun::default()
        };
        let _ = self.update_task(
            id,
            TaskChange {
                run: Some(run),
                ..TaskChange::default()
            },
        );
    }

    /// Whether the person at the studio may approve task `id`, and if not, why. Counts the
    /// task's own files and its protected areas.
    pub fn may_approve(&self, id: u64) -> Result<(), String> {
        let task = self.task(id).ok_or_else(|| format!("task {id} is gone"))?;
        self.people.may_approve(task, &[], self.person.trim())
    }

    /// Whether the person at the studio may approve goldens proposed on task `id`, and if not,
    /// why: a named person who may approve the task and the `goldens/` protected area. The
    /// golden store also checks that a person marked the task done.
    pub fn may_approve_goldens(&self, id: u64) -> Result<(), String> {
        let task = self.task(id).ok_or_else(|| format!("task {id} is gone"))?;
        let person = self.person.trim();
        if !euc_agents::is_person(person) {
            return Err(
                "Approving a golden records who did it. Add your name in Settings, under Studio."
                    .into(),
            );
        }
        self.people
            .may_approve(task, &[euc_verify::golden::GOLDENS_DIR.to_string()], person)
    }

    /// Rereads `agents/people.ron` and `agents/protected-areas.ron`.
    pub fn reload_people(&mut self) {
        self.people = People::load(&self.root);
        self.generation += 1;
    }

    fn people_files_stamp(&self) -> Vec<Option<SystemTime>> {
        [People::ROLES, People::AREAS]
            .iter()
            .map(|file| modified(&self.root.join(file)))
            .collect()
    }

    /// Reads further back in the audit history: another [`ACTIVITY`] lines.
    pub fn load_older_activity(&mut self) {
        if self.activity.len() < self.activity_keep {
            return;
        }
        self.activity_keep += ACTIVITY;
        self.read_activity();
    }

    /// True while older activity is being read.
    pub fn activity_loading(&self) -> bool {
        self.pending_activity.is_some()
    }

    fn read_activity(&mut self) {
        let audit = self.audit.clone();
        let keep = self.activity_keep;
        self.pending_activity = Some(spawn(move || (audit.tail(keep), audit.count())));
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
    ) -> Result<euc_agent_surface::ToolOutput, String> {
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

/// Task files that changed since the last look, and ids whose file is gone.
struct TaskScan {
    changed: Vec<(Task, SystemTime)>,
    gone: Vec<u64>,
}

/// Looks at every task file's time and rereads the ones that changed since `known`.
fn scan_tasks(dir: &Path, known: &BTreeMap<u64, SystemTime>) -> TaskScan {
    let store = TaskStore::at(dir);
    let mut seen = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<u64>().ok())
            else {
                continue;
            };
            if let Some(time) = entry.metadata().ok().and_then(|meta| meta.modified().ok()) {
                seen.insert(id, time);
            }
        }
    }
    let changed = seen
        .iter()
        .filter(|(id, time)| known.get(id) != Some(time))
        .filter_map(|(id, time)| Some((store.get(*id).ok()??, *time)))
        .collect();
    let gone = known
        .keys()
        .filter(|id| !seen.contains_key(id))
        .copied()
        .collect();
    TaskScan { changed, gone }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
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

/// Every asset file and whether the scan stopped at its cap.
fn scan_assets(root: &Path) -> (Vec<Asset>, bool) {
    let scan = scan_files(root);
    let assets = scan
        .files
        .into_iter()
        .filter_map(|path| {
            let kind = AssetFormat::of(&path)?.kind();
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
        .collect();
    (assets, scan.truncated)
}

/// Drops the `\\?\` prefix Windows gives canonical paths. With it, the project folder shows
/// as `\\?\C:\...`, never matches paths git and cargo report, and some build tools Play runs
/// from it cannot start in it.
pub fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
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
        // Every game folder is listed, so a new game does not break this test.
        assert!(
            project.games.iter().any(|game| game == "pokered"),
            "{:?}",
            project.games
        );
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

    /// The studio refuses to save over a hard-locked file someone else holds, and says who.
    #[test]
    fn saving_over_a_file_locked_by_someone_else_is_refused() {
        let dir = std::env::temp_dir().join(format!("euc-editor-locks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("art")).unwrap();
        let init = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "--quiet"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status();
        if !init.is_ok_and(|status| status.success()) {
            eprintln!("skipped: git is not installed");
            return;
        }
        std::fs::write(dir.join("art/rock.mtex"), b"rock").unwrap();
        let sam = euc_collab_vcs::GitBackend::open_with(
            &dir,
            euc_collab_vcs::GitOptions {
                person: Some("Sam".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(matches!(
            sam.lock(Path::new("art/rock.mtex")).unwrap(),
            euc_collab::LockOutcome::Granted(_)
        ));
        let mut project = Project::open(&dir);
        project.person = "Ollie".into();
        project.refresh_changes();
        let deadline = Instant::now() + Duration::from_secs(20);
        while project.changes.locks.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            project.poll(Watch::default());
        }
        let refused = project.write_file("art/rock.mtex", b"mine").unwrap_err();
        assert!(refused.contains("locked by Sam"), "{refused}");
        assert_eq!(std::fs::read(dir.join("art/rock.mtex")).unwrap(), b"rock");
        let badges = crate::collab::badges(
            &crate::theme::Palette::dark(),
            &project.source_state("art/rock.mtex"),
        );
        assert_eq!(badges[1].0, "Locked by Sam");
        project.write_file("notes.txt", b"fine").unwrap();
        assert_eq!(std::fs::read(dir.join("notes.txt")).unwrap(), b"fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_root_from_inside_the_engine() {
        let root = repo().canonicalize().unwrap();
        assert_eq!(find_project_root(&root.join("engine/crates")), root);
    }

    #[test]
    fn the_project_folder_has_no_verbatim_prefix() {
        assert_eq!(
            plain_path(Path::new(r"\\?\C:\Users\me\game")),
            PathBuf::from(r"C:\Users\me\game")
        );
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\server\share")
        );
        assert_eq!(plain_path(Path::new("/home/me")), PathBuf::from("/home/me"));
        let project = Project::open(&repo());
        assert!(!project.root.to_string_lossy().starts_with(r"\\?\"));
    }
}
