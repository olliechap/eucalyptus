//! The graph domains this process can open.
//!
//! Commands are built from JSON by the shell's dispatcher with no context, so they find the
//! adapter for a document here. The studio registers the domain adapters at start; the toy
//! `test.math` domain is always present.

use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use crate::model::GraphDomainAdapter;
use crate::types::GraphDomain;

type Adapters = RwLock<Vec<Arc<dyn GraphDomainAdapter>>>;

fn adapters() -> &'static Adapters {
    static ADAPTERS: OnceLock<Adapters> = OnceLock::new();
    ADAPTERS.get_or_init(|| RwLock::new(vec![Arc::new(crate::math::MathAdapter::new())]))
}

/// Adds an adapter, replacing one for the same top domain.
pub fn register_domain(adapter: Arc<dyn GraphDomainAdapter>) {
    let mut list = adapters().write().unwrap_or_else(|p| p.into_inner());
    list.retain(|known| known.domain() != adapter.domain());
    list.push(adapter);
}

/// Every registered adapter.
pub fn registered() -> Vec<Arc<dyn GraphDomainAdapter>> {
    adapters().read().unwrap_or_else(|p| p.into_inner()).clone()
}

/// The adapter for a document whose top graph is `domain`, or that holds `domain` graphs.
pub fn adapter_for(domain: GraphDomain) -> Option<Arc<dyn GraphDomainAdapter>> {
    let list = registered();
    list.iter()
        .find(|a| a.domain() == domain)
        .or_else(|| list.iter().find(|a| a.domains().contains(&domain)))
        .cloned()
}

/// True when some adapter opens files with this path's extension.
pub fn is_graph_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    registered()
        .iter()
        .any(|a| a.extensions().iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// The adapter for a file: by extension, then by what the text holds when several adapters
/// share the extension.
pub fn adapter_for_file(path: &str, text: &str) -> Option<Arc<dyn GraphDomainAdapter>> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str())?;
    registered()
        .into_iter()
        .filter(|a| a.extensions().iter().any(|e| e.eq_ignore_ascii_case(ext)))
        .find(|a| a.sniff(text))
}
