//! A game's graph set and its build step (SCRIPT-24).
//!
//! A game declares the graphs it ships in a manifest beside them, `graphs.ron`
//! ([`GRAPHS_MANIFEST`]), and points its crate at it (`[package.metadata.euc] script_graphs =
//! ["content/scripts/graphs.ron"]`):
//!
//! ```ron
//! (
//!     // The host context type, as a Rust path from the generated module.
//!     context: "crate::GameCtx",
//!     // Where the generated module goes, relative to this file.
//!     out: "../../src/graphs",
//!     // Optional: the crate the module is compiled into, so its functions are `crate::` paths.
//!     local_crate: Some("my_game"),
//!     // Optional: Rust paths for host items whose module path is not public.
//!     rust_paths: { "my_game::doors::open": "my_game::open_door" },
//!     // Optional: the folder asset paths are relative to (the asset database's content
//!     // root), relative to this file; this file's folder by default.
//!     content_root: Some("../.."),
//!     // Each graph's module name and its `.mgraph` file, relative to this file.
//!     graphs: { "door": "door.mgraph", "lift": "lift.mgraph" },
//! )
//! ```
//!
//! The game's build step (a test, a `build.rs`-free tool or its cook) loads the set, adds its
//! reflected functions and compiles against its own bindings, since host items are Rust the
//! engine cannot see:
//!
//! ```no_run
//! use euc_script::{ApiVersion, HostBindings};
//! use euc_script_bindgen::GraphSet;
//!
//! struct GameCtx;
//! let bindings: HostBindings<GameCtx> = HostBindings::new(ApiVersion::new(1, 0));
//! // my_game::bind(&mut bindings);
//! let set = GraphSet::load(std::path::Path::new("content/scripts/graphs.ron")).unwrap();
//! let ddc = std::sync::Arc::new(
//!     euc_ddc::DerivedDataCache::open_project(std::path::Path::new("."), 1 << 30).unwrap(),
//! );
//! let runner = euc_ddc::StepRunner::new(ddc);
//! let graphs = set.rust_graphs(); // .with_registry(&my_game::script_registry())
//! let build = set.build(graphs, bindings.api(), &runner).unwrap();
//! build.generated.write(&set.out_dir()).unwrap();
//! ```
//!
//! Each module is the output of the cook step [`crate::EMIT_STEP`] on the cook's step runner,
//! so an unchanged graph is a cache hit and an edited one is the only one emitted again. The
//! module directory gets [`GRAPHS_LOCK`] beside `mod.rs`: what each module was emitted from
//! (the source's hash, the program's fingerprint, the module's hash, the back end version).
//! [`GraphSet::check_shipping`] reads only the manifest, the sources, the lock and the
//! modules, so a shipping build can refuse stale code without linking the game: `xtask build
//! --profile` and `xtask package --game` run it through `euc-script-graphs check`.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use euc_ddc::StepRunner;
use euc_script::{GraphCompiler, ScriptApi, ScriptGraph, Severity, EMIT_VERSION};
use serde::Deserialize;

use crate::graphs::{EmittedGraph, GeneratedGraphs, RustGraphs};

/// The conventional name of a graph set's manifest.
pub const GRAPHS_MANIFEST: &str = "graphs.ron";

/// The lock file a graph set's module directory holds.
pub const GRAPHS_LOCK: &str = "graphs.lock";

/// The lock file's format version.
const LOCK_FORMAT: u32 = 1;

/// The first line of [`GRAPHS_LOCK`].
const LOCK_BANNER: &str =
    "// Graphs compiled to Rust (SCRIPT-24): what each module was emitted from. Generated: do not edit.";

/// A graph set's manifest, `graphs.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphManifest {
    /// The host context type, as a Rust path from the generated module.
    pub context: String,
    /// The generated module's directory, relative to the manifest.
    pub out: String,
    #[serde(default)]
    pub local_crate: Option<String>,
    #[serde(default)]
    pub rust_paths: BTreeMap<String, String>,
    /// The folder asset paths are relative to, relative to the manifest; its folder by default.
    #[serde(default)]
    pub content_root: Option<String>,
    /// Module name to `.mgraph` file, relative to the manifest.
    pub graphs: BTreeMap<String, String>,
}

/// A graph set: its manifest and where it is.
#[derive(Clone, Debug)]
pub struct GraphSet {
    path: PathBuf,
    dir: PathBuf,
    manifest: GraphManifest,
}

/// What [`GraphSet::build`] made: the files to write and what each graph's emit did.
#[derive(Clone, Debug)]
pub struct GraphBuild {
    pub generated: GeneratedGraphs,
    pub graphs: Vec<EmittedGraph>,
}

impl GraphBuild {
    /// How many graphs were emitted rather than taken from the cache.
    pub fn emitted(&self) -> usize {
        self.graphs.iter().filter(|g| !g.cache_hit).count()
    }
}

impl GraphSet {
    /// Reads the manifest at `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|err| format!("graph set {}: {err}", path.display()))?;
        Self::parse(path, &text)
    }

    /// A manifest's text, as if read from `path`.
    pub fn parse(path: &Path, text: &str) -> Result<Self, String> {
        let manifest: GraphManifest =
            ron::from_str(text).map_err(|err| format!("graph set {}: {err}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        Ok(Self {
            path: path.to_path_buf(),
            dir,
            manifest,
        })
    }

    pub fn manifest(&self) -> &GraphManifest {
        &self.manifest
    }

    /// The manifest's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The generated module's directory.
    pub fn out_dir(&self) -> PathBuf {
        self.dir.join(&self.manifest.out)
    }

    /// The source file of a graph the manifest lists.
    pub fn source_path(&self, name: &str) -> Option<PathBuf> {
        self.manifest
            .graphs
            .get(name)
            .map(|source| self.dir.join(source))
    }

    /// The asset path of a source file: relative to the content root, `/`-separated. It names
    /// the graph's asset id, which the emitted code records.
    fn asset_path(&self, source: &str) -> Result<String, String> {
        let Some(root) = &self.manifest.content_root else {
            return Ok(normal(Path::new(source)));
        };
        let real = |path: PathBuf| {
            fs::canonicalize(&path).map_err(|err| format!("{}: {err}", path.display()))
        };
        let file = real(self.dir.join(source))?;
        let root_dir = real(self.dir.join(root))?;
        let rel = file.strip_prefix(&root_dir).map_err(|_| {
            format!(
                "graph set {}: {source} is not under content_root {root}",
                self.path.display()
            )
        })?;
        Ok(normal(rel))
    }

    /// A [`RustGraphs`] with the manifest's context, local crate and Rust paths, writing the
    /// lock: add the game's reflected functions to it, then pass it to [`GraphSet::build`].
    pub fn rust_graphs(&self) -> RustGraphs {
        let mut graphs = RustGraphs::new(&self.manifest.context).with_lock();
        if let Some(local) = &self.manifest.local_crate {
            graphs = graphs.with_local_crate(local);
        }
        for (item, path) in &self.manifest.rust_paths {
            graphs = graphs.with_rust_path(item, path);
        }
        graphs
    }

    /// Compiles every graph against `api` and emits each through `runner`'s cache. A graph that
    /// does not load or compile fails the build, naming it and its first error.
    pub fn build(
        &self,
        mut graphs: RustGraphs,
        api: &ScriptApi,
        runner: &StepRunner,
    ) -> Result<GraphBuild, String> {
        for (name, source) in &self.manifest.graphs {
            let path = self.dir.join(source);
            let bytes = fs::read(&path)
                .map_err(|err| format!("graph `{name}` ({}): {err}", path.display()))?;
            let text = String::from_utf8(bytes)
                .map_err(|err| format!("graph `{name}` ({}): {err}", path.display()))?;
            let graph = ScriptGraph::load(&self.asset_path(source)?, &text)
                .map_err(|err| format!("graph `{name}` ({}): {err}", path.display()))?;
            let program = GraphCompiler::compile(&graph, api).map_err(|diags| {
                let first = diags
                    .iter()
                    .find(|d| d.severity == Severity::Error)
                    .map(ToString::to_string)
                    .unwrap_or_default();
                format!(
                    "graph `{name}` ({}) does not compile: {first}",
                    path.display()
                )
            })?;
            graphs.add(name, &program)?;
            graphs.set_source(name, source, text_hash(text.as_bytes()));
        }
        let (generated, emitted) = graphs.generate_cached(runner)?;
        Ok(GraphBuild {
            generated,
            graphs: emitted,
        })
    }

    /// The shipping check: every graph the manifest lists has a module emitted from its
    /// current source at this [`EMIT_VERSION`] for the manifest's context, every module and
    /// `mod.rs` is what the lock says was written, and the lock names no graph the manifest
    /// does not. It needs no game code, so a shipping build runs it before it builds.
    pub fn check_shipping(&self) -> Result<usize, ShipGraphsError> {
        let out = self.out_dir();
        let mut stale = Vec::new();
        let lock = match fs::read(out.join(GRAPHS_LOCK)) {
            Ok(bytes) => match parse_lock(&String::from_utf8_lossy(&bytes)) {
                Ok(lock) => Some(lock),
                Err(err) => {
                    stale.push(StaleShipped::set(format!(
                        "{GRAPHS_LOCK} is not readable: {err}"
                    )));
                    None
                }
            },
            Err(_) => {
                stale.push(StaleShipped::set(format!(
                    "{} has no {GRAPHS_LOCK}: the graphs were never built",
                    out.display()
                )));
                None
            }
        };
        if let Some(lock) = &lock {
            if lock.emit_version != EMIT_VERSION {
                stale.push(StaleShipped::set(format!(
                    "the modules were emitted at back end version {}, and this engine's is {EMIT_VERSION}",
                    lock.emit_version
                )));
            }
            if lock.context != self.manifest.context {
                stale.push(StaleShipped::set(format!(
                    "the modules were emitted for context {}, and the manifest names {}",
                    lock.context, self.manifest.context
                )));
            }
            match fs::read(out.join(GeneratedGraphs::MOD)) {
                Ok(bytes) if text_hash(&bytes) == lock.mod_hash => {}
                Ok(_) => stale.push(StaleShipped::set(format!(
                    "{} is not the one the lock records",
                    GeneratedGraphs::MOD
                ))),
                Err(_) => stale.push(StaleShipped::set(format!(
                    "{} is missing",
                    GeneratedGraphs::MOD
                ))),
            }
            for entry in &lock.graphs {
                if !self.manifest.graphs.contains_key(&entry.name) {
                    stale.push(StaleShipped::graph(
                        entry,
                        "is in the lock but no longer in the manifest",
                    ));
                }
            }
        }
        for (name, source) in &self.manifest.graphs {
            let entry = lock
                .as_ref()
                .and_then(|lock| lock.graphs.iter().find(|e| e.name == *name));
            let Some(entry) = entry else {
                if lock.is_some() {
                    stale.push(StaleShipped {
                        graph: Some(name.clone()),
                        fingerprint: None,
                        why: format!("({source}) has no compiled module"),
                    });
                }
                continue;
            };
            if entry.source != *source {
                stale.push(StaleShipped::graph(
                    entry,
                    &format!(
                        "was emitted from {}, and the manifest names {source}",
                        entry.source
                    ),
                ));
                continue;
            }
            match fs::read(self.dir.join(source)) {
                Ok(bytes) if text_hash(&bytes) == entry.source_hash => {}
                Ok(_) => stale.push(StaleShipped::graph(
                    entry,
                    &format!("({source}) changed since its module was emitted"),
                )),
                Err(err) => stale.push(StaleShipped::graph(entry, &format!("({source}): {err}"))),
            }
            let module = format!("{name}.rs");
            match fs::read(out.join(&module)) {
                Ok(bytes) if text_hash(&bytes) == entry.module_hash => {}
                Ok(_) => stale.push(StaleShipped::graph(
                    entry,
                    &format!("{module} is not the module the lock records"),
                )),
                Err(_) => stale.push(StaleShipped::graph(entry, &format!("{module} is missing"))),
            }
        }
        if stale.is_empty() {
            Ok(self.manifest.graphs.len())
        } else {
            Err(ShipGraphsError {
                manifest: self.path.clone(),
                stale,
            })
        }
    }
}

/// A shipped graph set whose compiled code is missing or stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShipGraphsError {
    pub manifest: PathBuf,
    pub stale: Vec<StaleShipped>,
}

/// One reason a graph set's code is stale: about one graph (with the fingerprint its module
/// was emitted from, when there is one) or the whole set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleShipped {
    pub graph: Option<String>,
    pub fingerprint: Option<String>,
    pub why: String,
}

impl StaleShipped {
    fn set(why: String) -> Self {
        Self {
            graph: None,
            fingerprint: None,
            why,
        }
    }

    fn graph(entry: &LockEntry, why: &str) -> Self {
        Self {
            graph: Some(entry.name.clone()),
            fingerprint: Some(entry.fingerprint.clone()),
            why: why.to_string(),
        }
    }
}

impl fmt::Display for ShipGraphsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "the compiled graphs of {} are stale, and a shipping build does not fall back to the interpreter:",
            self.manifest.display()
        )?;
        for stale in &self.stale {
            match (&stale.graph, &stale.fingerprint) {
                (Some(graph), Some(fp)) => {
                    writeln!(f, "  graph `{graph}` (fingerprint {fp}) {}", stale.why)?
                }
                (Some(graph), None) => writeln!(f, "  graph `{graph}` {}", stale.why)?,
                _ => writeln!(f, "  {}", stale.why)?,
            }
        }
        write!(
            f,
            "run the game's graph build (GraphSet::build) and commit the module"
        )
    }
}

impl std::error::Error for ShipGraphsError {}

/// One graph's line in the lock.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LockEntry {
    pub name: String,
    pub source: String,
    pub source_hash: String,
    pub fingerprint: String,
    pub module_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    format: u32,
    emit_version: u32,
    context: String,
    mod_hash: String,
    graphs: Vec<LockEntry>,
}

fn parse_lock(text: &str) -> Result<Lock, String> {
    let lock: Lock = ron::from_str(text).map_err(|err| err.to_string())?;
    if lock.format != LOCK_FORMAT {
        return Err(format!(
            "format {} is not this engine's ({LOCK_FORMAT})",
            lock.format
        ));
    }
    Ok(lock)
}

/// The lock's text: the same bytes for the same modules.
pub(crate) fn lock_text(context: &str, mod_rs: &str, entries: &[LockEntry]) -> String {
    let mut out = String::new();
    out.push_str(LOCK_BANNER);
    out.push('\n');
    out.push_str("(\n");
    out.push_str(&format!("    format: {LOCK_FORMAT},\n"));
    out.push_str(&format!("    emit_version: {EMIT_VERSION},\n"));
    out.push_str(&format!("    context: {context:?},\n"));
    out.push_str(&format!(
        "    mod_hash: {:?},\n",
        text_hash(mod_rs.as_bytes())
    ));
    out.push_str("    graphs: [\n");
    for entry in entries {
        out.push_str("        (\n");
        out.push_str(&format!("            name: {:?},\n", entry.name));
        out.push_str(&format!("            source: {:?},\n", entry.source));
        out.push_str(&format!(
            "            source_hash: {:?},\n",
            entry.source_hash
        ));
        out.push_str(&format!(
            "            fingerprint: {:?},\n",
            entry.fingerprint
        ));
        out.push_str(&format!(
            "            module_hash: {:?},\n",
            entry.module_hash
        ));
        out.push_str("        ),\n");
    }
    out.push_str("    ],\n");
    out.push_str(")\n");
    out
}

/// The blake3 hash of a text file, in hex, with `\r\n` read as `\n` so a checkout that
/// converts line endings hashes the same.
pub(crate) fn text_hash(bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    let mut rest = bytes;
    while let Some(at) = rest.windows(2).position(|w| w == b"\r\n") {
        hasher.update(&rest[..at]);
        rest = &rest[at + 1..];
    }
    hasher.update(rest);
    hasher.finalize().to_hex().to_string()
}

/// A relative path with `.` and `x/..` resolved, `/`-separated.
fn normal(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.last().is_some_and(|p| p != "..") {
                    parts.pop();
                } else {
                    parts.push("..".into());
                }
            }
            other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_hash_reads_crlf_as_lf() {
        assert_eq!(text_hash(b"a\r\nb\r\n"), text_hash(b"a\nb\n"));
        assert_ne!(text_hash(b"a\nb\n"), text_hash(b"a\nc\n"));
    }

    #[test]
    fn a_lock_reads_back() {
        let entries = [LockEntry {
            name: "door".into(),
            source: "door.mgraph".into(),
            source_hash: "aa".into(),
            fingerprint: "0x0000000000000001".into(),
            module_hash: "bb".into(),
        }];
        let text = lock_text("crate::Ctx", "mod", &entries);
        let lock = parse_lock(&text).unwrap();
        assert_eq!(lock.graphs, entries);
        assert_eq!(lock.emit_version, EMIT_VERSION);
        assert_eq!(lock.context, "crate::Ctx");
        assert!(parse_lock(&text.replace("format: 1", "format: 9")).is_err());
    }
}
