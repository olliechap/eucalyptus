//! Bindgen (SCRIPT-05): what a [`TypeRegistry`] marked `#[script_api]`, written as checked-in,
//! reviewable files.
//!
//! [`Bindgen::generate`] writes three files, each the same bytes for the same registry whatever
//! the build, link, target or registration order:
//!
//! - `script_api.schema.json`: reflection's schema export (REFL-18) unchanged: JSON Schema
//!   2020-12 for every type, and the script types and functions with their signatures.
//! - `script_api.md`: a Markdown reference for people and agents.
//! - `script_api.nodes.json`: the node descriptors graph-tools lists in its palette, one
//!   `host.call` node per function a graph can call, with the pins the script host's type
//!   checker gives it, and the functions no graph can call with the reason.
//! - `script_api.wit` (SCRIPT-21): the WIT package `euc:game@MAJOR.MINOR.0` a WASM guest is
//!   built against: script types in a `types` interface, functions in one interface per
//!   capability group (`#[script_api(attr(capability = "ecs-read"))]`, one of
//!   [`CAPABILITY_GROUPS`]), a `mod` world importing them all, and every item it cannot write
//!   listed with the reason. [`check_wit`] validates WIT text without WASM tooling.
//!
//! A game runs bindgen from its own workspace with a test that fills a registry with its own
//! registration code and calls [`Generated::sync`] on a directory it checks in: the test fails
//! when the files are not what the code gives, and `EUC_BLESS=1` rewrites them.
//!
//! ```no_run
//! use euc_reflect::TypeRegistry;
//! use euc_script::ApiVersion;
//! use euc_script_bindgen::Bindgen;
//!
//! let mut registry = TypeRegistry::new();
//! // my_game::register_script_api(&mut registry);
//! let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("script_api");
//! if let Err(stale) = Bindgen::new(&registry, ApiVersion::new(1, 0)).generate().sync(&dir) {
//!     panic!("{stale}");
//! }
//! ```
//!
//! Rust host shims are not generated: a function marked `#[script_api(call)]` carries its own
//! call thunk (REFL-17).
//!
//! [`RustGraphs`] (SCRIPT-06) writes a game's graphs as Rust the same way: one module per graph
//! from `euc_script`'s graph back end, kept fresh by [`GeneratedGraphs::sync`] in a test of the
//! game's own workspace.
//!
//! ```no_run
//! use euc_script::{ApiVersion, GraphCompiler, HostBindings, ScriptGraph};
//! use euc_script_bindgen::RustGraphs;
//!
//! struct GameCtx;
//! let bindings: HostBindings<GameCtx> = HostBindings::new(ApiVersion::new(1, 0));
//! // my_game::bind(&mut bindings);
//! let door = ScriptGraph::from_ron("(api_version: (major: 1, minor: 0))").unwrap();
//! let mut graphs = RustGraphs::new("crate::GameCtx");
//! graphs.add("door", &GraphCompiler::compile(&door, bindings.api()).unwrap()).unwrap();
//! let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/graphs");
//! if let Err(stale) = graphs.generate().sync(&dir) {
//!     panic!("{stale}");
//! }
//! ```

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::{FnInfo, TypeRegistry};
use euc_script::{ApiItem, ApiVersion, ScriptApi, ScriptError};

mod docs;
mod graph_build;
mod graphs;
mod json;
mod nodes;
mod wit;
mod wit_check;

pub use docs::BANNER;
pub use euc_script::wit::{wit_name, CAPABILITY_ATTR, CAPABILITY_GROUPS, WIT_PACKAGE};
pub use graph_build::{
    GraphBuild, GraphManifest, GraphSet, ShipGraphsError, StaleShipped, GRAPHS_LOCK,
    GRAPHS_MANIFEST,
};
pub use graphs::{
    EmittedGraph, GeneratedGraphs, RustGraphs, StaleGraphFile, StaleGraphWhy, StaleGraphs,
    EMIT_STEP, EMIT_STEP_VERSION, GRAPHS_BANNER,
};
pub use nodes::{FORMAT as NODES_FORMAT, VERSION as NODES_VERSION};
pub use wit::WIT_BANNER;
pub use wit_check::{check_wit, WitError};

/// Bindgen over one registry at one API version.
#[derive(Clone, Debug)]
pub struct Bindgen<'r> {
    registry: &'r TypeRegistry,
    version: ApiVersion,
    title: String,
}

/// A function in the registry that no graph can call, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The function's path.
    pub path: String,
    /// Its `FnId` as 16 hex digits.
    pub id: String,
    /// Why a graph cannot call it.
    pub reason: String,
}

impl<'r> Bindgen<'r> {
    /// Bindgen over `registry`, writing `version` as the API version.
    pub fn new(registry: &'r TypeRegistry, version: ApiVersion) -> Self {
        Self {
            registry,
            version,
            title: "Script API".to_string(),
        }
    }

    /// The reference's heading; "Script API" unless set.
    pub fn with_title(mut self, title: &str) -> Self {
        self.title = title.to_string();
        self
    }

    /// The graph catalogue: every function marked `call` that a graph can call, in path order,
    /// as `HostBindings::add_registry` adds it.
    pub fn script_api(&self) -> ScriptApi {
        let mut api = ScriptApi::new(self.version);
        for info in self.registry.functions() {
            if let Ok(item) = catalogue_item(info) {
                api.insert(item);
            }
        }
        api
    }

    /// Every function in the registry that no graph can call, with the reason, in path order.
    pub fn refused(&self) -> Vec<Refusal> {
        self.registry
            .functions()
            .filter_map(|info| {
                catalogue_item(info).err().map(|reason| Refusal {
                    path: info.path(),
                    id: info.id().to_string(),
                    reason,
                })
            })
            .collect()
    }

    /// `script_api.schema.json`: reflection's schema export of the registry, byte for byte.
    pub fn schemas(&self) -> String {
        self.registry.schema_export().to_json()
    }

    /// `script_api.md`: the Markdown reference.
    pub fn docs(&self) -> String {
        docs::document(
            self,
            &self.script_api(),
            &self.refused(),
            &self.wit_package(),
        )
    }

    /// `script_api.wit`: the WIT package.
    pub fn wit(&self) -> String {
        self.wit_package().text()
    }

    /// Every function and script type that is not in the WIT package, with the reason, in path
    /// order. A function needs `call`, no receiver, a capability group, and parameters and a
    /// return with a WIT form; a script type needs a WIT form; and no two items may share a WIT
    /// name.
    pub fn wit_refused(&self) -> Vec<Refusal> {
        self.wit_package().refused
    }

    fn wit_package(&self) -> wit::Package {
        let functions: Vec<&'static FnInfo> = self.registry.functions().collect();
        let types: Vec<_> = self.registry.script_types().collect();
        wit::Package::build(&functions, &types, self.version, &self.title)
    }

    /// `script_api.nodes.json`: the node descriptors, canonical JSON.
    pub fn nodes(&self) -> String {
        let functions: Vec<&'static FnInfo> = self.registry.functions().collect();
        json::to_canonical(&nodes::document(
            &functions,
            &self.script_api(),
            &self.refused(),
            self.version,
        ))
    }

    /// All four files.
    pub fn generate(&self) -> Generated {
        let api = self.script_api();
        let refused = self.refused();
        let package = self.wit_package();
        let functions: Vec<&'static FnInfo> = self.registry.functions().collect();
        let nodes = json::to_canonical(&nodes::document(&functions, &api, &refused, self.version));
        Generated {
            files: vec![
                (
                    Generated::DOCS,
                    docs::document(self, &api, &refused, &package),
                ),
                (Generated::NODES, nodes),
                (Generated::SCHEMAS, self.schemas()),
                (Generated::WIT, package.text()),
            ],
        }
    }
}

/// `add_registry`'s rule without a context type: an item for a `call` function a graph can
/// call, the reason otherwise.
fn catalogue_item(info: &'static FnInfo) -> Result<ApiItem, String> {
    if !info.is_callable() {
        return Err(
            "it is not marked `#[script_api(call)]`, so it is listed but cannot be called".into(),
        );
    }
    ApiItem::from_reflected(info).map_err(|err| match err {
        // `from_reflected` names the function first; the reason is what follows.
        ScriptError::Binding(message) => {
            let prefix = format!("reflected function {}: ", info.path());
            match message.strip_prefix(&prefix) {
                // "is a method ...", "returns a ..." read as a sentence with "it" first;
                // "parameter `x` is ..." already has its subject.
                Some(reason) if reason.starts_with("parameter") => reason.to_string(),
                Some(reason) => format!("it {reason}"),
                None => message,
            }
        }
        other => other.to_string(),
    })
}

/// The files bindgen generated, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generated {
    files: Vec<(&'static str, String)>,
}

impl Generated {
    /// The schema export.
    pub const SCHEMAS: &'static str = "script_api.schema.json";
    /// The Markdown reference.
    pub const DOCS: &'static str = "script_api.md";
    /// The node descriptors.
    pub const NODES: &'static str = "script_api.nodes.json";
    /// The WIT package.
    pub const WIT: &'static str = "script_api.wit";

    /// Every file as `(name, text)`, in name order.
    pub fn files(&self) -> &[(&'static str, String)] {
        &self.files
    }

    /// One file's text by name.
    pub fn file(&self, name: &str) -> Option<&str> {
        self.files
            .iter()
            .find(|(file, _)| *file == name)
            .map(|(_, text)| text.as_str())
    }

    /// Writes every file into `dir`, creating it, replacing files of the same names and leaving
    /// every other file alone.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        for (name, text) in &self.files {
            let path = dir.join(name);
            // Rewriting a file that is already right would only touch its time.
            if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
                fs::write(path, text)?;
            }
        }
        Ok(())
    }

    /// Compares every file with the one of the same name in `dir`. Files in `dir` that bindgen
    /// does not write are ignored.
    pub fn check(&self, dir: &Path) -> Result<(), Stale> {
        let mut stale = Vec::new();
        for (name, text) in &self.files {
            let why = match fs::read(dir.join(name)) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => Some(StaleWhy::Missing),
                Err(err) => Some(StaleWhy::Unreadable(err.to_string())),
                Ok(bytes) if bytes == text.as_bytes() => None,
                Ok(bytes) => Some(StaleWhy::Differs {
                    line: first_differing_line(&bytes, text.as_bytes()),
                }),
            };
            if let Some(why) = why {
                stale.push(StaleFile { name, why });
            }
        }
        if stale.is_empty() {
            Ok(())
        } else {
            Err(Stale {
                dir: dir.to_path_buf(),
                files: stale,
            })
        }
    }

    /// [`Generated::write`] when the `EUC_BLESS` environment variable is exactly `1`, else
    /// [`Generated::check`]: the one call a game's freshness test makes. A failed write is
    /// reported as every file unreadable, with the error.
    pub fn sync(&self, dir: &Path) -> Result<(), Stale> {
        if std::env::var("EUC_BLESS").as_deref() == Ok("1")
            && let Err(err) = self.write(dir)
        {
            return Err(Stale {
                dir: dir.to_path_buf(),
                files: self
                    .files
                    .iter()
                    .map(|(name, _)| StaleFile {
                        name,
                        why: StaleWhy::Unreadable(err.to_string()),
                    })
                    .collect(),
            });
        }
        self.check(dir)
    }
}

/// The 1-based line where two texts first differ.
fn first_differing_line(old: &[u8], new: &[u8]) -> usize {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    1 + new[..same].iter().filter(|&&byte| byte == b'\n').count()
}

/// The checked-in files that are not what the registry gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stale {
    /// The directory that was checked.
    pub dir: PathBuf,
    /// Every stale file, in name order.
    pub files: Vec<StaleFile>,
}

/// One stale file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleFile {
    pub name: &'static str,
    pub why: StaleWhy,
}

/// Why a file is stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaleWhy {
    /// Not in the directory.
    Missing,
    /// Present with other text, from this line (1-based).
    Differs { line: usize },
    /// Could not be read or written.
    Unreadable(String),
}

impl fmt::Display for Stale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "the script API files in {} are not what the registry gives:",
            self.dir.display()
        )?;
        for file in &self.files {
            match &file.why {
                StaleWhy::Missing => writeln!(f, "  {}: missing", file.name)?,
                StaleWhy::Differs { line } => {
                    writeln!(f, "  {}: differs from line {line}", file.name)?
                }
                StaleWhy::Unreadable(err) => writeln!(f, "  {}: {err}", file.name)?,
            }
        }
        write!(
            f,
            "rerun the test with EUC_BLESS=1 to regenerate them, and review the diff"
        )
    }
}

impl std::error::Error for Stale {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_differing_line_counts_from_one() {
        assert_eq!(first_differing_line(b"a\nb\n", b"a\nc\n"), 2);
        assert_eq!(first_differing_line(b"x", b"y"), 1);
        assert_eq!(first_differing_line(b"a\n", b"a\nb\n"), 2);
    }
}
