//! Graphs compiled to Rust, as checked-in files a game keeps fresh (SCRIPT-06).
//!
//! A game's codegen test fills its bindings and registry with its own registration code,
//! compiles its graph assets, adds each program to a [`RustGraphs`] under a module name, and
//! calls [`GeneratedGraphs::sync`] on a directory inside its crate. The directory gets one
//! `<name>.rs` per graph ([`euc_script::GraphCompiler::emit_rust`]) and a `mod.rs` that declares
//! them and adds them all to the game's bindings (`add_all`). The test fails when the files are
//! not what the graphs give, naming the first differing line; `EUC_BLESS=1` rewrites them and
//! removes generated files of graphs that are gone.
//!
//! `mod.rs` marks each graph module `#[rustfmt::skip]`, so a game's `cargo fmt` never rewrites
//! generated code (and a newer `rustfmt` cannot make it stale); the code is laid out the way
//! `rustfmt` lays out code.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_ddc::{CookCtx, CookStep, StepInputs, StepRunner};
use euc_reflect::{FnInfo, TypeRegistry};
use euc_script::{GraphCompiler, GraphProgram, RustEmit, EMIT_VERSION};

use crate::graph_build::{lock_text, LockEntry};

/// The first line of every file [`RustGraphs`] writes; [`GeneratedGraphs::write`] removes only
/// `.rs` files that start with it.
pub const GRAPHS_BANNER: &str = "//! Graph";

/// The first line of the generated `mod.rs`.
const MOD_BANNER: &str = "//! Graphs compiled to Rust by euc_script's graph back end.";

/// Graphs to write as one Rust module directory, for one host context type.
#[derive(Clone, Debug)]
pub struct RustGraphs {
    context: String,
    functions: Vec<&'static FnInfo>,
    paths: BTreeMap<String, String>,
    local_crate: Option<String>,
    graphs: BTreeMap<String, GraphProgram>,
    /// Each graph's source file, relative to its manifest, and the source's hash (SCRIPT-24).
    sources: BTreeMap<String, (String, String)>,
    /// Whether [`GeneratedGraphs`] holds the lock file ([`crate::GRAPHS_LOCK`]).
    lock: bool,
}

impl RustGraphs {
    /// Graphs for a host whose context type is `context`, as a path from the generated
    /// directory's module (`crate::GameCtx`).
    pub fn new(context: &str) -> Self {
        Self {
            context: context.to_string(),
            functions: Vec::new(),
            paths: BTreeMap::new(),
            local_crate: None,
            graphs: BTreeMap::new(),
            sources: BTreeMap::new(),
            lock: false,
        }
    }

    /// Also writes [`crate::GRAPHS_LOCK`], what each module was emitted from, which the
    /// shipping check reads ([`crate::GraphSet::check_shipping`]).
    pub(crate) fn with_lock(mut self) -> Self {
        self.lock = true;
        self
    }

    /// Records graph `name`'s source file (relative to its manifest) and the source's hash.
    pub(crate) fn set_source(&mut self, name: &str, path: &str, hash: String) {
        self.sources
            .insert(name.to_string(), (path.to_string(), hash));
    }

    /// The context type the files are written for.
    pub fn context(&self) -> &str {
        &self.context
    }

    /// Every function in `registry` marked `call` may be called directly by its Rust path.
    pub fn with_registry(mut self, registry: &TypeRegistry) -> Self {
        self.functions
            .extend(registry.functions().filter(|info| info.is_callable()));
        self
    }

    /// One function that may be called directly by its Rust path.
    pub fn with_function(mut self, info: &'static FnInfo) -> Self {
        self.functions.push(info);
        self
    }

    /// The Rust path to call for host item `item`, where its module path is not public.
    pub fn with_rust_path(mut self, item: &str, path: &str) -> Self {
        self.paths.insert(item.to_string(), path.to_string());
        self
    }

    /// The crate the files are compiled into: its functions' paths start with `crate`.
    pub fn with_local_crate(mut self, name: &str) -> Self {
        self.local_crate = Some(name.to_string());
        self
    }

    /// Adds a compiled graph as module `name`: a Rust identifier in snake case, not `mod`, used
    /// once.
    pub fn add(&mut self, name: &str, program: &GraphProgram) -> Result<(), String> {
        if !is_module_name(name) {
            return Err(format!(
                "graph name {name:?} is not a module name: use lowercase letters, digits and `_`, \
                 starting with a letter"
            ));
        }
        if self.graphs.contains_key(name) {
            return Err(format!("graph name {name:?} is used twice"));
        }
        self.graphs.insert(name.to_string(), program.clone());
        Ok(())
    }

    /// The options [`GraphCompiler::emit_rust`] gets for graph `name`.
    pub fn options(&self, name: &str) -> RustEmit {
        let mut options = RustEmit::new(name, &self.context);
        for info in &self.functions {
            options = options.with_function(info);
        }
        for (item, path) in &self.paths {
            options = options.with_rust_path(item, path);
        }
        if let Some(local) = &self.local_crate {
            options = options.with_local_crate(local);
        }
        options
    }

    /// Every file: each graph's module, then `mod.rs`, in name order.
    pub fn generate(&self) -> GeneratedGraphs {
        let texts = self
            .graphs
            .iter()
            .map(|(name, program)| GraphCompiler::emit_rust(program, &self.options(name)))
            .collect();
        self.files(texts)
    }

    /// [`RustGraphs::generate`] through `runner`'s cache (SCRIPT-24): each graph's module is the
    /// output of the [`EMIT_STEP`] cook step, keyed by the program's fingerprint and source
    /// asset, [`EMIT_VERSION`] and the bindings the program uses
    /// ([`RustEmit::binding_key`]), so only a graph whose key changed is emitted again. The
    /// files are the same bytes [`RustGraphs::generate`] gives.
    pub fn generate_cached(
        &self,
        runner: &StepRunner,
    ) -> Result<(GeneratedGraphs, Vec<EmittedGraph>), String> {
        let mut texts = Vec::with_capacity(self.graphs.len());
        let mut emitted = Vec::with_capacity(self.graphs.len());
        for (name, program) in &self.graphs {
            let options = self.options(name);
            let step = EmitStep {
                program,
                options: &options,
            };
            let fingerprint = program.fingerprint().to_le_bytes();
            let source = program.source.to_bytes();
            let version = EMIT_VERSION.to_le_bytes();
            let bindings = options.binding_key(program);
            let inputs = StepInputs::new()
                .with("fingerprint", &fingerprint)
                .with("source", &source)
                .with("emit_version", &version)
                .with("bindings", bindings.as_bytes());
            let out = runner
                .run(&step, &inputs)
                .map_err(|err| format!("graph `{name}`: {err}"))?;
            let text = String::from_utf8(out.bytes)
                .map_err(|err| format!("graph `{name}`: the cached module is not text: {err}"))?;
            emitted.push(EmittedGraph {
                name: name.clone(),
                fingerprint: program.fingerprint(),
                cache_hit: out.cache_hit,
            });
            texts.push(text);
        }
        Ok((self.files(texts), emitted))
    }

    /// The files for each graph's module text, in graph name order.
    fn files(&self, texts: Vec<String>) -> GeneratedGraphs {
        let mut files: Vec<(String, String)> = self
            .graphs
            .keys()
            .zip(texts)
            .map(|(name, text)| (format!("{name}.rs"), text))
            .collect();
        let mod_rs = self.mod_rs();
        if self.lock {
            let entries: Vec<LockEntry> = self
                .graphs
                .iter()
                .zip(&files)
                .map(|((name, program), (_, text))| {
                    let (source, source_hash) = self.sources.get(name).cloned().unwrap_or_default();
                    LockEntry {
                        name: name.clone(),
                        source,
                        source_hash,
                        fingerprint: format!("{:#018x}", program.fingerprint()),
                        module_hash: crate::graph_build::text_hash(text.as_bytes()),
                    }
                })
                .collect();
            let lock = lock_text(&self.context, &mod_rs, &entries);
            files.push((crate::GRAPHS_LOCK.to_string(), lock));
        }
        files.push((GeneratedGraphs::MOD.to_string(), mod_rs));
        files.sort();
        GeneratedGraphs { files }
    }

    fn mod_rs(&self) -> String {
        let mut out = String::new();
        let line = |out: &mut String, text: &str| {
            out.push_str(text);
            out.push('\n');
        };
        line(&mut out, MOD_BANNER);
        line(&mut out, "//!");
        line(
            &mut out,
            "//! Generated (SCRIPT-06): do not edit. Change the graphs and generate the code again.",
        );
        line(&mut out, "");
        for name in self.graphs.keys() {
            line(&mut out, "#[rustfmt::skip]");
            line(&mut out, &format!("pub mod {name};"));
        }
        if !self.graphs.is_empty() {
            line(&mut out, "");
        }
        line(
            &mut out,
            "/// Adds every graph here to the host's bindings.",
        );
        let bindings = if self.graphs.is_empty() {
            "_bindings"
        } else {
            "bindings"
        };
        line(
            &mut out,
            &format!(
                "pub fn add_all({bindings}: &mut euc_script::HostBindings<{}>) {{",
                self.context
            ),
        );
        for name in self.graphs.keys() {
            line(
                &mut out,
                &format!("    bindings.add_compiled({name}::GRAPH);"),
            );
        }
        line(&mut out, "}");
        out
    }
}

/// The cook step that emits one graph's Rust module (SCRIPT-24).
pub const EMIT_STEP: &str = "euc.script.emit_rust";

/// The version of [`EMIT_STEP`]: bump it when the step's output for the same inputs changes
/// for a reason [`EMIT_VERSION`] does not cover. The back end's own changes bump
/// [`EMIT_VERSION`], which is an input of the step.
pub const EMIT_STEP_VERSION: u32 = 1;

/// One graph [`RustGraphs::generate_cached`] wrote: its name, its program's fingerprint, and
/// whether the module came from the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmittedGraph {
    pub name: String,
    pub fingerprint: u64,
    pub cache_hit: bool,
}

/// [`EMIT_STEP`]: one graph's module text. The text is a function of the program's
/// fingerprinted content, its source asset id and the options' [`RustEmit::binding_key`]
/// (`emit_rust` reads nothing else), and those are exactly the step's inputs, so the program
/// and options it holds add nothing the key does not cover.
struct EmitStep<'a> {
    program: &'a GraphProgram,
    options: &'a RustEmit,
}

impl CookStep for EmitStep<'_> {
    fn name(&self) -> &'static str {
        EMIT_STEP
    }

    fn version(&self) -> u32 {
        EMIT_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        // The inputs must be the program's own: a stale caller is an error, not a wrong entry.
        if ctx.input("fingerprint")? != self.program.fingerprint().to_le_bytes() {
            return Err("the fingerprint input is not the program's".into());
        }
        if ctx.input("bindings")? != self.options.binding_key(self.program).as_bytes() {
            return Err("the bindings input is not the options'".into());
        }
        Ok(GraphCompiler::emit_rust(self.program, self.options).into_bytes())
    }
}

/// A Rust module name: `[a-z][a-z0-9_]*`, not a keyword, not `mod`.
fn is_module_name(name: &str) -> bool {
    let mut chars = name.chars();
    let starts = chars.next().is_some_and(|c| c.is_ascii_lowercase());
    const RESERVED: &[&str] = &[
        "mod", "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false",
        "fn", "for", "if", "impl", "in", "let", "loop", "match", "move", "mut", "pub", "ref",
        "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
        "where", "while", "async", "await", "dyn", "try", "gen", "box", "do", "final", "macro",
        "override", "priv", "typeof", "unsized", "virtual", "yield", "abstract", "become",
    ];
    starts
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !RESERVED.contains(&name)
}

/// The files [`RustGraphs`] generated, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedGraphs {
    files: Vec<(String, String)>,
}

impl GeneratedGraphs {
    /// The module file that declares the graphs.
    pub const MOD: &'static str = "mod.rs";

    /// Every file as `(name, text)`, in name order.
    pub fn files(&self) -> &[(String, String)] {
        &self.files
    }

    /// One file's text by name.
    pub fn file(&self, name: &str) -> Option<&str> {
        self.files
            .iter()
            .find(|(file, _)| file == name)
            .map(|(_, text)| text.as_str())
    }

    /// Generated `.rs` files in `dir` that no graph makes now, by name.
    fn unexpected(&self, dir: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".rs") && self.file(name).is_none())
            .filter(|name| {
                fs::read_to_string(dir.join(name)).is_ok_and(|text| text.starts_with(GRAPHS_BANNER))
            })
            .collect();
        found.sort();
        found
    }

    /// Writes every file into `dir`, creating it, and removes generated `.rs` files no graph
    /// makes now. Other files are left alone.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        for name in self.unexpected(dir) {
            fs::remove_file(dir.join(name))?;
        }
        for (name, text) in &self.files {
            let path = dir.join(name);
            if fs::read(&path).ok().as_deref() != Some(text.as_bytes()) {
                fs::write(path, text)?;
            }
        }
        Ok(())
    }

    /// Compares every file with the one of the same name in `dir`, and reports generated files
    /// no graph makes now.
    pub fn check(&self, dir: &Path) -> Result<(), StaleGraphs> {
        let mut stale = Vec::new();
        for (name, text) in &self.files {
            let why = match fs::read(dir.join(name)) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => Some(StaleGraphWhy::Missing),
                Err(err) => Some(StaleGraphWhy::Unreadable(err.to_string())),
                Ok(bytes) if bytes == text.as_bytes() => None,
                Ok(bytes) => Some(StaleGraphWhy::Differs {
                    line: first_differing_line(&bytes, text.as_bytes()),
                }),
            };
            if let Some(why) = why {
                stale.push(StaleGraphFile {
                    name: name.clone(),
                    why,
                });
            }
        }
        for name in self.unexpected(dir) {
            stale.push(StaleGraphFile {
                name,
                why: StaleGraphWhy::Unexpected,
            });
        }
        stale.sort_by(|a, b| a.name.cmp(&b.name));
        if stale.is_empty() {
            Ok(())
        } else {
            Err(StaleGraphs {
                dir: dir.to_path_buf(),
                files: stale,
            })
        }
    }

    /// [`GeneratedGraphs::write`] when `EUC_BLESS` is exactly `1`, then
    /// [`GeneratedGraphs::check`]: the one call a game's freshness test makes.
    pub fn sync(&self, dir: &Path) -> Result<(), StaleGraphs> {
        if std::env::var("EUC_BLESS").as_deref() == Ok("1")
            && let Err(err) = self.write(dir)
        {
            return Err(StaleGraphs {
                dir: dir.to_path_buf(),
                files: vec![StaleGraphFile {
                    name: dir.display().to_string(),
                    why: StaleGraphWhy::Unreadable(err.to_string()),
                }],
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

/// The checked-in graph files that are not what the graphs give.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleGraphs {
    /// The directory that was checked.
    pub dir: PathBuf,
    /// Every stale file, in name order.
    pub files: Vec<StaleGraphFile>,
}

/// One stale graph file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleGraphFile {
    pub name: String,
    pub why: StaleGraphWhy,
}

/// Why a graph file is stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaleGraphWhy {
    /// Not in the directory.
    Missing,
    /// Present with other text, from this line (1-based).
    Differs { line: usize },
    /// Could not be read or written.
    Unreadable(String),
    /// A generated file no graph makes now.
    Unexpected,
}

impl fmt::Display for StaleGraphs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "the compiled graphs in {} are not what the graphs give:",
            self.dir.display()
        )?;
        for file in &self.files {
            match &file.why {
                StaleGraphWhy::Missing => writeln!(f, "  {}: missing", file.name)?,
                StaleGraphWhy::Differs { line } => {
                    writeln!(f, "  {}: differs from line {line}", file.name)?
                }
                StaleGraphWhy::Unreadable(err) => writeln!(f, "  {}: {err}", file.name)?,
                StaleGraphWhy::Unexpected => {
                    writeln!(f, "  {}: generated, but no graph makes it now", file.name)?
                }
            }
        }
        write!(
            f,
            "rerun the test with EUC_BLESS=1 to regenerate them, and review the diff"
        )
    }
}

impl std::error::Error for StaleGraphs {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_are_checked() {
        let program = euc_script::GraphCompiler::compile(
            &euc_script::ScriptGraph::new(euc_script::ApiVersion::new(1, 0)),
            &euc_script::ScriptApi::new(euc_script::ApiVersion::new(1, 0)),
        )
        .unwrap();
        let mut graphs = RustGraphs::new("crate::Ctx");
        assert!(graphs.add("door_2", &program).is_ok());
        assert!(graphs
            .add("door_2", &program)
            .unwrap_err()
            .contains("twice"));
        for bad in ["", "Door", "2door", "mod", "match", "a-b", "crate"] {
            assert!(graphs.add(bad, &program).is_err(), "{bad:?}");
        }
    }
}
