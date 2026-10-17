//! The level document: its actors and prefabs in memory, one file per actor on disk, and the
//! [`TxStore`] the shell's transactions edit it through.
//!
//! A level lives at `<base>/world/<world>/cells/<level>/`, with a folder per cell
//! (`<x>_<y>`, from the actor's position on the world-partition grid, X east and Y the world's
//! Z) holding `cell.ron` (a summary) and `actors/<guid>.ron` (one file per placed actor). The
//! folder name is lower case, as world-partition and the studio's map read it.
//!
//! Saving rewrites only the files of actors that changed (and the summaries of their cells),
//! and only when the text differs, so a save after moving one crate touches one file
//! (invariant 4). [`WorldDocument::snapshot`] hashes every actor the same way on every run, so
//! "save, then load" can be checked bit for bit.
//!
//! Transactions address actors as [`TxTarget::Entity`] by GUID. The component name is a
//! component type (`Transform`), or one of:
//!
//! | Name | Value |
//! |---|---|
//! | `@actor` | `Actor(name, parent, folder)`; parent is a GUID's 16 hex digits or empty |
//! | `@prefab` | `PrefabLink(path)` on an instance root; `()` to break the link |
//! | `@member` | `()` to make a prefab part a plain actor |
//!
//! Prefab files are [`TxTarget::Asset`]s by their project path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mer_editor_core::{DocumentId, EditorError, TxStore, TxTarget};
use mer_reflect::Value;

use crate::actor::{guid_text, parse_guid, read_actor_file, write_actor_file, Actor, PrefabLink};
use crate::component::{structv, ComponentRegistry, Transform, TRANSFORM};
use crate::error::WorldEditorError;
use crate::math::{Vec3d, Xform};
use crate::prefab::{expand, overrides_of, Prefab};

/// The world-partition grid's cell size (`world.leaf_size_m`'s default).
pub const DEFAULT_CELL_SIZE_M: f64 = 128.0;

/// The pseudo-component for name, parent and folder.
pub const ACTOR_META: &str = "@actor";
/// The pseudo-component for an instance root's prefab link.
pub const PREFAB_LINK: &str = "@prefab";
/// The pseudo-component that marks a prefab part.
pub const MEMBER_LINK: &str = "@member";

/// Where a level is: `<base>/world/<world>/cells/<level>/`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LevelPath {
    /// The folder that holds `world/`: the project, a game's folder or `engine/content`.
    pub base: PathBuf,
    pub world: String,
    pub level: String,
}

impl LevelPath {
    pub fn new(base: impl Into<PathBuf>, world: &str, level: &str) -> Self {
        Self {
            base: base.into(),
            world: world.to_string(),
            level: level.to_string(),
        }
    }

    /// The level's folder.
    pub fn dir(&self) -> PathBuf {
        self.base
            .join("world")
            .join(&self.world)
            .join("cells")
            .join(&self.level)
    }

    /// "sample · main".
    pub fn label(&self) -> String {
        format!("{} · {}", self.world, self.level)
    }

    /// The document its edits belong to: `level:<world>/<level>`.
    pub fn document(&self) -> DocumentId {
        DocumentId::new(format!("level:{}/{}", self.world, self.level))
    }
}

/// The levels under a project: in `world/`, `engine/content/world/` and each game's
/// `world/`, sorted.
pub fn find_levels(root: &Path) -> Vec<LevelPath> {
    let mut bases = vec![root.to_path_buf(), root.join("engine/content")];
    if let Ok(games) = std::fs::read_dir(root.join("engine/games")) {
        let mut games: Vec<PathBuf> = games.flatten().map(|e| e.path()).collect();
        games.sort();
        bases.extend(games);
    }
    let dirs = |path: &Path| -> Vec<(String, PathBuf)> {
        let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect();
        out.sort();
        out
    };
    let mut levels = Vec::new();
    for base in bases {
        for (world, world_dir) in dirs(&base.join("world")) {
            for (level, _) in dirs(&world_dir.join("cells")) {
                levels.push(LevelPath::new(base.clone(), &world, &level));
            }
        }
    }
    levels
}

/// What a save wrote and removed, relative to the level folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveReport {
    pub written: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
}

/// Every actor's full value in GUID order, and its hash: the state "save then load" must
/// keep.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldSnapshot {
    pub actors: Vec<(u64, Value)>,
    pub hash: u64,
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
}

/// A cell on the grid: `x` east, `y` along the world's Z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellId {
    pub x: i32,
    pub y: i32,
}

impl CellId {
    pub fn of(position: Vec3d, size: f64) -> Self {
        let size = if size > 0.0 {
            size
        } else {
            DEFAULT_CELL_SIZE_M
        };
        let cell = |v: f64| (v / size).floor().clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        Self {
            x: cell(position.x),
            y: cell(position.z),
        }
    }

    /// `3_-2`.
    pub fn folder(self) -> String {
        format!("{}_{}", self.x, self.y)
    }
}

/// The read-only asset id whose value is the whole level ([`WorldDocument::index_value`]):
/// what the agent tools read to plan their edits.
pub const LEVEL_INDEX: &str = "@level";

/// An open level.
#[derive(Clone, Debug)]
pub struct WorldDocument {
    /// The project root. Prefab paths are relative to it.
    pub root: PathBuf,
    /// Where the level saves; `None` for a new level not saved yet.
    pub path: Option<LevelPath>,
    pub registry: ComponentRegistry,
    pub cell_size: f64,
    actors: BTreeMap<u64, Actor>,
    prefabs: BTreeMap<String, Prefab>,
    dirty_prefabs: BTreeSet<String>,
    deleted_prefabs: BTreeSet<String>,
    /// Actors whose files need writing (or removing, when the actor is gone).
    dirty: BTreeSet<u64>,
    /// Where each saved actor's file is, relative to the level folder.
    files: BTreeMap<u64, PathBuf>,
    generation: u64,
    /// Files that did not load, and other load problems, for the output log and validate.
    pub problems: Vec<String>,
}

impl WorldDocument {
    /// An empty level that is not on disk yet.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            path: None,
            registry: ComponentRegistry::with_builtins(),
            cell_size: DEFAULT_CELL_SIZE_M,
            actors: BTreeMap::new(),
            prefabs: BTreeMap::new(),
            dirty_prefabs: BTreeSet::new(),
            deleted_prefabs: BTreeSet::new(),
            dirty: BTreeSet::new(),
            files: BTreeMap::new(),
            generation: 1,
            problems: Vec::new(),
        }
    }

    /// A new, empty level that will save at `path`.
    pub fn create(root: impl Into<PathBuf>, path: LevelPath) -> Self {
        let mut doc = Self::new(root);
        doc.path = Some(path);
        doc
    }

    /// Loads the level at `path`. Files that do not read are skipped and listed in
    /// [`WorldDocument::problems`]; a missing folder is an error.
    pub fn load(
        root: impl Into<PathBuf>,
        path: LevelPath,
        registry: ComponentRegistry,
    ) -> Result<Self, WorldEditorError> {
        let dir = path.dir();
        if !dir.is_dir() {
            return Err(WorldEditorError::NotFound(format!(
                "level folder {}",
                dir.display()
            )));
        }
        let mut doc = Self::new(root);
        doc.registry = registry;
        doc.path = Some(path);
        let mut cells: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        cells.sort();
        for cell in cells {
            let Ok(entries) = std::fs::read_dir(cell.join("actors")) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "ron"))
                .collect();
            files.sort();
            for file in files {
                let relative = file.strip_prefix(&dir).unwrap_or(&file).to_path_buf();
                let shown = relative.display().to_string();
                let text = match std::fs::read_to_string(&file) {
                    Ok(text) => text,
                    Err(error) => {
                        doc.problems.push(
                            WorldEditorError::ActorFile(shown, error.to_string()).to_string(),
                        );
                        continue;
                    }
                };
                let mut actor = match read_actor_file(&text) {
                    Ok(actor) => actor,
                    Err(error) => {
                        doc.problems.push(
                            WorldEditorError::ActorFile(shown, error.to_string()).to_string(),
                        );
                        continue;
                    }
                };
                let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if parse_guid(stem) != Some(actor.guid) {
                    doc.problems.push(format!(
                        "{shown} holds actor {}, not the one its name says; it loads under its own GUID",
                        guid_text(actor.guid)
                    ));
                }
                if doc.actors.contains_key(&actor.guid) {
                    doc.problems.push(format!(
                        "{shown} repeats actor {}; the first file wins",
                        guid_text(actor.guid)
                    ));
                    continue;
                }
                doc.conform(&mut actor);
                doc.files.insert(actor.guid, relative);
                doc.actors.insert(actor.guid, actor);
            }
        }
        let roots: Vec<(u64, PrefabLink)> = doc
            .actors
            .values()
            .filter_map(|a| a.prefab.clone().map(|link| (a.guid, link)))
            .collect();
        for (root, link) in roots {
            doc.expand_instance(root, &link);
        }
        Ok(doc)
    }

    fn conform(&self, actor: &mut Actor) {
        let names: Vec<String> = actor.components.keys().cloned().collect();
        for name in names {
            if let Some(value) = actor.components.remove(&name) {
                actor
                    .components
                    .insert(name.clone(), self.registry.conform(&name, value));
            }
        }
    }

    /// Adds instance `root`'s parts from its prefab, with the link's overrides.
    fn expand_instance(&mut self, root: u64, link: &PrefabLink) {
        let prefab = match self.prefab(&link.path) {
            Ok(prefab) => prefab,
            Err(error) => {
                self.problems.push(format!(
                    "instance {} places {}, which did not load: {error}",
                    guid_text(root),
                    link.path
                ));
                return;
            }
        };
        let (parts, problems) = expand(&prefab, root, &link.overrides, &self.registry);
        self.problems.extend(problems);
        for part in parts {
            if self.actors.contains_key(&part.guid) {
                self.problems.push(format!(
                    "part {} of instance {} clashes with a saved actor",
                    guid_text(part.guid),
                    guid_text(root)
                ));
                continue;
            }
            self.actors.insert(part.guid, part);
        }
    }

    /// A prefab by its project path: the open copy, else the file.
    pub fn prefab(&mut self, path: &str) -> Result<Prefab, WorldEditorError> {
        if let Some(prefab) = self.prefabs.get(path) {
            return Ok(prefab.clone());
        }
        let prefab = self.read_prefab_file(path)?;
        self.prefabs.insert(path.to_string(), prefab.clone());
        Ok(prefab)
    }

    /// A prefab without loading it into the document: the open copy, else the file.
    pub fn peek_prefab(&self, path: &str) -> Result<Prefab, WorldEditorError> {
        match self.prefabs.get(path) {
            Some(prefab) => Ok(prefab.clone()),
            None => self.read_prefab_file(path),
        }
    }

    fn read_prefab_file(&self, path: &str) -> Result<Prefab, WorldEditorError> {
        if self.deleted_prefabs.contains(path) {
            return Err(WorldEditorError::NotFound(format!("prefab {path}")));
        }
        safe_relative(path)?;
        let text = std::fs::read_to_string(self.root.join(path))
            .map_err(|e| WorldEditorError::NotFound(format!("prefab {path} ({e})")))?;
        Prefab::read(&text)
    }

    /// Goes up by one on every change; caches compare it.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn touch(&mut self) {
        self.generation += 1;
    }

    /// True when something changed since the last load or save.
    pub fn is_dirty(&self) -> bool {
        !self.dirty.is_empty() || !self.dirty_prefabs.is_empty() || !self.deleted_prefabs.is_empty()
    }

    pub fn actors(&self) -> impl Iterator<Item = &Actor> {
        self.actors.values()
    }

    pub fn actor(&self, guid: u64) -> Option<&Actor> {
        self.actors.get(&guid)
    }

    pub fn len(&self) -> usize {
        self.actors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.actors.is_empty()
    }

    /// Adds an actor outside any transaction, for building levels in code and tests.
    pub fn insert(&mut self, mut actor: Actor) {
        self.conform(&mut actor);
        self.dirty.insert(actor.guid);
        self.actors.insert(actor.guid, actor);
        self.touch();
    }

    /// The level as one value: its root, cell size, load problems and every actor.
    pub fn index_value(&self) -> Value {
        crate::component::structv(
            "Level",
            vec![
                ("root", Value::Str(self.root.to_string_lossy().into_owned())),
                ("cell_size", Value::F64(self.cell_size)),
                (
                    "problems",
                    Value::List(self.problems.iter().cloned().map(Value::Str).collect()),
                ),
                (
                    "actors",
                    Value::List(self.actors.values().map(|a| a.to_value(true)).collect()),
                ),
            ],
        )
    }

    /// A level rebuilt from [`WorldDocument::index_value`], not tied to files.
    pub fn from_index(value: &Value) -> Result<WorldDocument, WorldEditorError> {
        let Some(Value::Str(root)) = value.field("root") else {
            return Err(WorldEditorError::Invalid("not a level index".into()));
        };
        let mut doc = WorldDocument::new(PathBuf::from(root));
        if let Some(size) = value.field("cell_size").and_then(Value::as_f64) {
            doc.cell_size = size;
        }
        if let Some(Value::List(problems)) = value.field("problems") {
            doc.problems = problems
                .iter()
                .filter_map(|p| match p {
                    Value::Str(text) => Some(text.clone()),
                    _ => None,
                })
                .collect();
        }
        if let Some(Value::List(actors)) = value.field("actors") {
            for actor in actors {
                doc.insert(Actor::from_value(actor)?);
            }
        }
        Ok(doc)
    }

    /// The world transform: the actor's transform under its parents'.
    pub fn world_xform(&self, guid: u64) -> Xform {
        let mut chain = Vec::new();
        let mut at = Some(guid);
        while let Some(g) = at {
            let Some(actor) = self.actors.get(&g) else {
                break;
            };
            if chain.len() > 256 || chain.iter().any(|(id, _)| *id == g) {
                break;
            }
            chain.push((g, actor.local_xform()));
            at = actor.parent;
        }
        chain
            .iter()
            .rev()
            .fold(Xform::IDENTITY, |world, (_, local)| world.compose(local))
    }

    /// The parent's world transform; identity at the top.
    pub fn parent_xform(&self, guid: u64) -> Xform {
        self.actors
            .get(&guid)
            .and_then(|a| a.parent)
            .filter(|p| self.actors.contains_key(p))
            .map_or(Xform::IDENTITY, |p| self.world_xform(p))
    }

    /// The transform that puts `guid` at `world`, relative to its parent.
    pub fn local_for(&self, guid: u64, world: &Xform) -> Transform {
        let local = self.parent_xform(guid).relative(world);
        let hint = self.actors.get(&guid).map(Actor::transform);
        Transform::from_xform(&local, hint.as_ref())
    }

    /// Children by parent; `None` holds the top-level actors and those whose parent is gone.
    pub fn children_index(&self) -> BTreeMap<Option<u64>, Vec<u64>> {
        let mut index: BTreeMap<Option<u64>, Vec<u64>> = BTreeMap::new();
        for actor in self.actors.values() {
            let parent = actor.parent.filter(|p| self.actors.contains_key(p));
            index.entry(parent).or_default().push(actor.guid);
        }
        index
    }

    /// Every actor under `guid`, nearest first.
    pub fn descendants(&self, guid: u64) -> Vec<u64> {
        let index = self.children_index();
        let mut out = Vec::new();
        let mut queue = vec![guid];
        while let Some(at) = queue.pop() {
            for child in index.get(&Some(at)).into_iter().flatten() {
                if !out.contains(child) && *child != guid {
                    out.push(*child);
                    queue.push(*child);
                }
            }
        }
        out
    }

    /// True when `ancestor` is `guid`'s parent, grandparent, and so on.
    pub fn is_ancestor(&self, ancestor: u64, guid: u64) -> bool {
        let mut at = self.actors.get(&guid).and_then(|a| a.parent);
        let mut steps = 0;
        while let Some(g) = at {
            if g == ancestor {
                return true;
            }
            steps += 1;
            if steps > 256 {
                return false;
            }
            at = self.actors.get(&g).and_then(|a| a.parent);
        }
        false
    }

    /// The parts of instance `root`.
    pub fn parts_of(&self, root: u64) -> Vec<&Actor> {
        self.actors
            .values()
            .filter(|a| a.member.is_some_and(|m| m.root == root))
            .collect()
    }

    /// The actor whose file holds `guid`: the instance root for a prefab part.
    fn owner(&self, guid: u64) -> u64 {
        self.actors
            .get(&guid)
            .and_then(|a| a.member)
            .map_or(guid, |m| m.root)
    }

    fn mark(&mut self, guid: u64, moved: bool) {
        let owner = self.owner(guid);
        self.dirty.insert(owner);
        self.dirty.insert(guid);
        if moved {
            // Children follow their parent, so their cells may change too.
            for child in self.descendants(guid) {
                let owner = self.owner(child);
                self.dirty.insert(owner);
                self.dirty.insert(child);
            }
        }
        self.touch();
    }

    /// Every actor's full value in GUID order, and a hash of them all.
    pub fn snapshot(&self) -> WorldSnapshot {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let actors: Vec<(u64, Value)> = self
            .actors
            .values()
            .map(|actor| {
                let mut actor = actor.clone();
                if let Some(link) = &mut actor.prefab {
                    // The parts hold the truth while the level is open.
                    if self.prefabs.contains_key(&link.path) {
                        link.overrides.clear();
                    }
                }
                let value = actor.to_value(true);
                fnv(&mut hash, &actor.guid.to_le_bytes());
                fnv(&mut hash, &mer_reflect::to_binary(&value));
                (actor.guid, value)
            })
            .collect();
        WorldSnapshot { actors, hash }
    }

    /// The text a saveable actor's file holds now, with its instance overrides worked out.
    pub fn file_text(&self, guid: u64) -> Option<String> {
        let actor = self.actors.get(&guid)?;
        if actor.member.is_some() {
            return None;
        }
        let mut actor = actor.clone();
        if let Some(link) = &mut actor.prefab {
            if let Some(prefab) = self.prefabs.get(&link.path) {
                link.overrides = overrides_of(prefab, self.parts_of(guid));
            }
        }
        Some(write_actor_file(&actor))
    }

    /// The cell an actor's file goes in, from its world position.
    pub fn cell_of(&self, guid: u64) -> CellId {
        CellId::of(self.world_xform(guid).position, self.cell_size)
    }

    /// Writes the files of every actor that changed, removes those of deleted actors, rewrites
    /// the touched cells' summaries and saves changed prefabs. Files whose text is the same are
    /// not touched.
    pub fn save(&mut self) -> Result<SaveReport, WorldEditorError> {
        let Some(path) = self.path.clone() else {
            return Err(WorldEditorError::Invalid(
                "the level has no place on disk yet; choose a world and level name first".into(),
            ));
        };
        let dir = path.dir();
        std::fs::create_dir_all(&dir)?;
        let mut report = SaveReport::default();
        let mut cells: BTreeSet<PathBuf> = BTreeSet::new();
        let dirty: Vec<u64> = self.dirty.iter().copied().collect();
        for guid in dirty {
            let old = self.files.get(&guid).cloned();
            match self.file_text(guid) {
                Some(text) => {
                    let cell = PathBuf::from(self.cell_of(guid).folder());
                    let relative = cell.join("actors").join(format!("{}.ron", guid_text(guid)));
                    let full = dir.join(&relative);
                    let same = std::fs::read_to_string(&full).is_ok_and(|t| t == text);
                    if !same {
                        write_file(&full, text.as_bytes())?;
                        report.written.push(relative.clone());
                    }
                    if let Some(old) = &old {
                        if *old != relative {
                            remove_file(&dir.join(old))?;
                            report.removed.push(old.clone());
                            if let Some(cell) = old.components().next() {
                                cells.insert(PathBuf::from(cell.as_os_str()));
                            }
                        }
                    }
                    cells.insert(cell);
                    self.files.insert(guid, relative);
                }
                None => {
                    // Deleted, or now a prefab part: its file goes.
                    if let Some(old) = old {
                        remove_file(&dir.join(&old))?;
                        report.removed.push(old.clone());
                        if let Some(cell) = old.components().next() {
                            cells.insert(PathBuf::from(cell.as_os_str()));
                        }
                        self.files.remove(&guid);
                    }
                }
            }
        }
        for cell in cells {
            self.write_cell(&dir, &cell, &mut report)?;
        }
        for prefab in std::mem::take(&mut self.dirty_prefabs) {
            if let Some(content) = self.prefabs.get(&prefab) {
                safe_relative(&prefab)?;
                write_file(&self.root.join(&prefab), content.write().as_bytes())?;
            }
        }
        for prefab in std::mem::take(&mut self.deleted_prefabs) {
            if !self.prefabs.contains_key(&prefab) && safe_relative(&prefab).is_ok() {
                let _ = std::fs::remove_file(self.root.join(&prefab));
            }
        }
        self.dirty.clear();
        Ok(report)
    }

    /// Rewrites `cell.ron` for one cell folder, or removes the folder when it holds no actors.
    fn write_cell(
        &self,
        dir: &Path,
        cell: &Path,
        report: &mut SaveReport,
    ) -> Result<(), WorldEditorError> {
        let inside: Vec<u64> = self
            .files
            .iter()
            .filter(|(_, file)| file.starts_with(cell))
            .map(|(guid, _)| *guid)
            .collect();
        let summary = cell.join("cell.ron");
        if inside.is_empty() {
            let full = dir.join(&summary);
            if full.exists() {
                remove_file(&full)?;
                report.removed.push(summary);
            }
            let _ = std::fs::remove_dir(dir.join(cell).join("actors"));
            let _ = std::fs::remove_dir(dir.join(cell));
            return Ok(());
        }
        let name = cell.to_string_lossy();
        let mut coords = name.split('_').map(|v| v.parse::<i64>().unwrap_or(0));
        let (x, y) = (coords.next().unwrap_or(0), coords.next().unwrap_or(0));
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for guid in &inside {
            let p = self.world_xform(*guid).position.to_array();
            for axis in 0..3 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        let value = structv(
            "Cell",
            vec![
                ("x", Value::I64(x)),
                ("y", Value::I64(y)),
                ("size", Value::F64(self.cell_size)),
                ("actors", Value::I64(inside.len() as i64)),
                ("min", crate::component::vec3v(lo)),
                ("max", crate::component::vec3v(hi)),
                ("layers", Value::List(Vec::new())),
            ],
        );
        let mut text = crate::ron_value::write(&value);
        text.push('\n');
        let full = dir.join(&summary);
        if !std::fs::read_to_string(&full).is_ok_and(|t| t == text) {
            write_file(&full, text.as_bytes())?;
            report.written.push(summary);
        }
        Ok(())
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), WorldEditorError> {
    mer_platform::write_atomic(path, bytes).map_err(|e| WorldEditorError::Io(e.to_string()))
}

fn remove_file(path: &Path) -> Result<(), WorldEditorError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Refuses absolute paths and `..`, so prefab paths stay inside the project.
fn safe_relative(path: &str) -> Result<(), WorldEditorError> {
    let p = Path::new(path);
    if path.is_empty()
        || p.is_absolute()
        || p.components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(WorldEditorError::Invalid(format!(
            "{path} is not a path inside the project"
        )));
    }
    Ok(())
}

fn store_error(message: impl Into<String>) -> EditorError {
    EditorError::Store(message.into())
}

impl TxStore for WorldDocument {
    fn read(&self, target: &TxTarget) -> Result<Value, EditorError> {
        match target {
            TxTarget::Entity { entity, component } => {
                let Some(actor) = self.actors.get(entity) else {
                    return Ok(Value::Unit);
                };
                Ok(match component.as_str() {
                    ACTOR_META => actor.meta_value(),
                    PREFAB_LINK => actor.prefab.as_ref().map_or(Value::Unit, |link| {
                        structv("PrefabLink", vec![("path", Value::Str(link.path.clone()))])
                    }),
                    MEMBER_LINK => actor.member.map_or(Value::Unit, |m| {
                        structv(
                            "Member",
                            vec![
                                ("root", Value::Str(guid_text(m.root))),
                                ("id", Value::Str(guid_text(m.member))),
                            ],
                        )
                    }),
                    name => actor.components.get(name).cloned().unwrap_or(Value::Unit),
                })
            }
            TxTarget::Asset { id } if id == LEVEL_INDEX => Ok(self.index_value()),
            TxTarget::Asset { id } => match self.peek_prefab(id) {
                Ok(prefab) => Ok(prefab.to_value()),
                Err(_) => Ok(Value::Unit),
            },
            TxTarget::Setting { .. } => Err(store_error("a level holds no settings")),
        }
    }

    fn write(&mut self, target: &TxTarget, value: Value) -> Result<(), EditorError> {
        match target {
            TxTarget::Entity { entity, component } => {
                let guid = *entity;
                if !self.actors.contains_key(&guid) {
                    return Err(store_error(format!(
                        "there is no actor {}",
                        guid_text(guid)
                    )));
                }
                match component.as_str() {
                    ACTOR_META => self.write_meta(guid, &value)?,
                    PREFAB_LINK => {
                        let link = match &value {
                            Value::Unit => None,
                            other => match other.field("path") {
                                Some(Value::Str(path)) => Some(PrefabLink {
                                    path: path.clone(),
                                    overrides: Vec::new(),
                                }),
                                _ => return Err(store_error("a prefab link needs a path")),
                            },
                        };
                        if let Some(actor) = self.actors.get_mut(&guid) {
                            actor.prefab = link;
                        }
                        self.mark(guid, false);
                    }
                    MEMBER_LINK => {
                        let member = match &value {
                            Value::Unit => None,
                            other => {
                                let read = |f: &str| match other.field(f) {
                                    Some(Value::Str(t)) => parse_guid(t),
                                    _ => None,
                                };
                                Some(crate::actor::MemberOf {
                                    root: read("root")
                                        .ok_or_else(|| store_error("a bad member"))?,
                                    member: read("id")
                                        .ok_or_else(|| store_error("a bad member"))?,
                                })
                            }
                        };
                        let before = self.owner(guid);
                        if let Some(actor) = self.actors.get_mut(&guid) {
                            actor.member = member;
                        }
                        self.dirty.insert(before);
                        self.mark(guid, false);
                    }
                    name => {
                        if !crate::ron_value::is_name(name) {
                            return Err(store_error(format!(
                                "{name} is not a component name; use letters, digits, `_` and `.`"
                            )));
                        }
                        let moved = name == TRANSFORM;
                        if value == Value::Unit {
                            if let Some(actor) = self.actors.get_mut(&guid) {
                                actor.components.remove(name);
                            }
                        } else {
                            let value = self.registry.conform(name, value);
                            if name == TRANSFORM {
                                let t = Transform::from_value(&value).ok_or_else(|| {
                                    store_error("a transform needs position, rotation and scale")
                                })?;
                                if !t.is_finite() {
                                    return Err(store_error(
                                        "a transform must hold finite numbers",
                                    ));
                                }
                            }
                            if let Some(actor) = self.actors.get_mut(&guid) {
                                actor.components.insert(name.to_string(), value);
                            }
                        }
                        self.mark(guid, moved);
                    }
                }
                Ok(())
            }
            TxTarget::Asset { id } => {
                safe_relative(id)?;
                if value == Value::Unit {
                    return self.delete_asset(id);
                }
                let prefab = Prefab::from_value(&value)?;
                self.prefabs.insert(id.clone(), prefab);
                self.deleted_prefabs.remove(id);
                self.dirty_prefabs.insert(id.clone());
                self.touch();
                Ok(())
            }
            TxTarget::Setting { .. } => Err(store_error("a level holds no settings")),
        }
    }

    fn snapshot(&self, entities: &[u64]) -> Result<Value, EditorError> {
        entities
            .iter()
            .map(|guid| {
                self.actors
                    .get(guid)
                    .map(|a| a.to_value(true))
                    .ok_or_else(|| store_error(format!("there is no actor {}", guid_text(*guid))))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List)
    }

    fn spawn(&mut self, entities: &[u64], snapshot: &Value) -> Result<(), EditorError> {
        let Value::List(items) = snapshot else {
            return Err(store_error("actors to add must be a list"));
        };
        if items.len() != entities.len() {
            return Err(store_error("the actors do not match their GUIDs"));
        }
        let mut actors = Vec::with_capacity(items.len());
        for (guid, item) in entities.iter().zip(items) {
            let mut actor = Actor::from_value(item)?;
            if actor.guid != *guid {
                return Err(store_error("the actors do not match their GUIDs"));
            }
            if self.actors.contains_key(guid) || actors.iter().any(|a: &Actor| a.guid == *guid) {
                return Err(store_error(format!(
                    "actor {} already exists",
                    guid_text(*guid)
                )));
            }
            if let Some(bad) = actor
                .components
                .keys()
                .find(|n| !crate::ron_value::is_name(n))
            {
                return Err(store_error(format!("{bad} is not a component name")));
            }
            self.conform(&mut actor);
            actors.push(actor);
        }
        for actor in actors {
            let guid = actor.guid;
            self.actors.insert(guid, actor);
            self.mark(guid, false);
        }
        Ok(())
    }

    fn despawn(&mut self, entities: &[u64]) -> Result<(), EditorError> {
        if let Some(missing) = entities.iter().find(|g| !self.actors.contains_key(g)) {
            return Err(store_error(format!(
                "there is no actor {}",
                guid_text(*missing)
            )));
        }
        for guid in entities {
            let owner = self.owner(*guid);
            self.dirty.insert(owner);
            self.dirty.insert(*guid);
        }
        for guid in entities {
            self.actors.remove(guid);
        }
        self.touch();
        Ok(())
    }

    fn create_asset(&mut self, id: &str, content: &Value) -> Result<(), EditorError> {
        safe_relative(id)?;
        let exists = self.prefabs.contains_key(id)
            || (!self.deleted_prefabs.contains(id) && self.root.join(id).exists());
        if exists {
            return Err(store_error(format!("{id} already exists")));
        }
        let prefab = Prefab::from_value(content)?;
        self.prefabs.insert(id.to_string(), prefab);
        self.deleted_prefabs.remove(id);
        self.dirty_prefabs.insert(id.to_string());
        self.touch();
        Ok(())
    }

    fn delete_asset(&mut self, id: &str) -> Result<(), EditorError> {
        safe_relative(id)?;
        self.prefabs.remove(id);
        self.dirty_prefabs.remove(id);
        self.deleted_prefabs.insert(id.to_string());
        self.touch();
        Ok(())
    }
}

impl WorldDocument {
    fn write_meta(&mut self, guid: u64, value: &Value) -> Result<(), EditorError> {
        let text = |field: &str| match value.field(field) {
            Some(Value::Str(t)) => Ok(t.clone()),
            _ => Err(store_error(format!("{ACTOR_META} needs {field} as text"))),
        };
        let name = text("name")?;
        let folder = text("folder")?;
        let parent = match text("parent")?.as_str() {
            "" => None,
            hex => Some(parse_guid(hex).ok_or_else(|| store_error("the parent is not a GUID"))?),
        };
        let actor = &self.actors[&guid];
        let parent_changed = actor.parent != parent;
        if parent_changed {
            if actor.member.is_some() {
                return Err(store_error(
                    "parts of a prefab instance keep their place; break the instance first",
                ));
            }
            if let Some(p) = parent {
                if p == guid || !self.actors.contains_key(&p) || self.is_ancestor(guid, p) {
                    return Err(store_error(
                        "an actor cannot go under itself or under one of its own children",
                    ));
                }
            }
        }
        if let Some(actor) = self.actors.get_mut(&guid) {
            actor.name = name;
            actor.folder = folder;
            actor.parent = parent;
        }
        self.mark(guid, parent_changed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{MeshShape, StaticMesh, STATIC_MESH};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mer_world_doc_{name}_{}_{}",
            std::process::id(),
            crate::actor::fresh_guid()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn save_writes_one_file_per_actor_and_only_what_changed() {
        let root = scratch("save");
        let path = LevelPath::new(&root, "test", "main");
        let mut doc = WorldDocument::create(&root, path.clone());
        let a = Actor::new(0x11, "Floor").with_transform(Transform::at([0.0, 0.0, 0.0]));
        let b = Actor::new(0x22, "Far").with_transform(Transform::at([300.0, 0.0, -10.0]));
        doc.insert(a.with(
            STATIC_MESH,
            StaticMesh::primitive(MeshShape::Plane, [10.0, 0.0, 10.0]).to_value(),
        ));
        doc.insert(b);
        let report = doc.save().unwrap();
        assert!(report
            .written
            .contains(&PathBuf::from("0_0/actors/0000000000000011.ron")));
        assert!(report
            .written
            .contains(&PathBuf::from("2_-1/actors/0000000000000022.ron")));
        assert!(report.written.contains(&PathBuf::from("2_-1/cell.ron")));
        assert!(!doc.is_dirty());

        // Move the far actor into cell 0_0: its old file and cell go.
        let target = TxTarget::Entity {
            entity: 0x22,
            component: TRANSFORM.into(),
        };
        doc.write(&target, Transform::at([5.0, 0.0, 5.0]).to_value())
            .unwrap();
        let report = doc.save().unwrap();
        assert_eq!(
            report.written,
            vec![
                PathBuf::from("0_0/actors/0000000000000022.ron"),
                PathBuf::from("0_0/cell.ron")
            ]
        );
        assert!(report
            .removed
            .contains(&PathBuf::from("2_-1/actors/0000000000000022.ron")));
        assert!(!path.dir().join("2_-1").exists());

        let loaded = WorldDocument::load(&root, path, ComponentRegistry::with_builtins()).unwrap();
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.snapshot().hash, doc.snapshot().hash);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn meta_writes_refuse_cycles() {
        let mut doc = WorldDocument::new("/nowhere");
        doc.insert(Actor::new(1, "a"));
        let mut b = Actor::new(2, "b");
        b.parent = Some(1);
        doc.insert(b);
        let meta = |parent: &str| {
            structv(
                "Actor",
                vec![
                    ("name", Value::Str("a".into())),
                    ("parent", Value::Str(parent.into())),
                    ("folder", Value::Str(String::new())),
                ],
            )
        };
        let target = TxTarget::Entity {
            entity: 1,
            component: ACTOR_META.into(),
        };
        assert!(doc.write(&target, meta(&guid_text(2))).is_err());
        assert!(doc.write(&target, meta("")).is_ok());
        assert!(doc.is_ancestor(1, 2));
        assert_eq!(doc.descendants(1), vec![2]);
    }
}
