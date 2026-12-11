//! Spec excerpts, a symbol index, the module catalogue and the settings catalogue, and the
//! lexical spec, symbol and decision search the `engine_*_search` tools serve ([`search`]).
//!
//! Context packs are plain text, not a model call. [`load_modules`] reads the module specs
//! so the studio and agents see the same engine map, [`settings`] reads the settings each
//! module declares beside its spec, and [`new_game`] turns a few answers into a new game.

#![forbid(unsafe_code)]

pub mod loc_ids;
mod modules;
pub mod new_game;
pub mod search;
pub mod settings;

pub use modules::{load_modules, ModuleSpec, MODULES_DIR};
pub use search::{DecisionRow, Hit, PublicSymbol, SearchIndex, SpecSection};

/// The engine repository this crate was built from: an engine clone, or cargo's checkout of the
/// engine as a git dependency. Its `docs/` and `engine/content/` are the engine's specs and sample
/// content, so tools and tests in other repositories (the studio) read them from here. A shipped
/// program must not: the folder is where the build happened, not where the program runs.
pub fn engine_checkout() -> &'static std::path::Path {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../.."))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub crate_name: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPack {
    pub crate_name: String,
    pub excerpts: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct KnowledgeIndex {
    docs: Vec<(String, String)>,
    symbols: Vec<Symbol>,
}

impl KnowledgeIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_doc(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.docs.push((path.into(), text.into()));
    }

    pub fn add_symbol(&mut self, crate_name: impl Into<String>, name: impl Into<String>) {
        self.symbols.push(Symbol {
            crate_name: crate_name.into(),
            name: name.into(),
        });
    }

    pub fn search(&self, needle: &str) -> Vec<String> {
        self.docs
            .iter()
            .filter(|(_, text)| text.contains(needle) || needle.is_empty())
            .map(|(path, _)| path.clone())
            .collect()
    }

    pub fn context_pack(&self, crate_name: &str, limit: usize) -> ContextPack {
        let mut excerpts = Vec::new();
        for (path, text) in &self.docs {
            if excerpts.len() >= limit {
                break;
            }
            if path.contains(crate_name) || text.contains(crate_name) {
                excerpts.push(format!("{path}: {text}"));
            }
        }
        for symbol in &self.symbols {
            if excerpts.len() >= limit {
                break;
            }
            if symbol.crate_name == crate_name {
                excerpts.push(format!("symbol {}", symbol.name));
            }
        }
        ContextPack {
            crate_name: crate_name.to_string(),
            excerpts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_checkout_holds_the_docs_and_content() {
        let root = engine_checkout();
        assert!(root.join(MODULES_DIR).is_dir(), "{}", root.display());
        assert!(root.join("engine/content").is_dir());
    }

    #[test]
    fn search_and_context_pack() {
        let mut index = KnowledgeIndex::new();
        index.add_doc("docs/euc_kernel.md", "fixed tick");
        index.add_symbol("euc_kernel", "TickClock");
        assert_eq!(index.search("tick"), vec!["docs/euc_kernel.md".to_string()]);
        let pack = index.context_pack("euc_kernel", 4);
        assert_eq!(pack.excerpts.len(), 2);
        assert!(pack.excerpts[1].contains("TickClock"));
    }
}
