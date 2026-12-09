//! `xtask check-code-pins` (SCRIPT-32): every place where code or data a plugin could hand over
//! is kept is classified.
//!
//! A native plugin's library is unmapped when the plugin is unloaded or swapped, so a holder
//! outside the `World` that keeps a plugin's trait object, `fn`, closure or `&'static` data
//! must pin it (`euc_kernel::code_pin`, `reviews/p4m-script32-plan-ruling.md` R6). This
//! check finds where such a value can be held: in every struct and enum field, and in every
//! public function's parameters and generic bounds, of every crate's `src`, a type holding
//! `Box<dyn …>`, `Arc<dyn …>` or `Rc<dyn …>`, a `fn(…)` pointer, `impl Fn*`, an `F: Fn*` bound
//! or a `&'static` reference other than `&'static str` literals. Each such item must have a
//! row in `ci/code-pins/allow.ron` with its class and a reason, and every row must still name
//! an item the check finds; a trait classed `provided-method` must carry
//! `euc_kernel::code_pin_method!()`. Crates whose processes load no plugin are named once, as
//! a whole.
//!
//! The check finds where code can be held; it cannot prove a pin is taken. Each pinned
//! holder's own test does that, and review checks the classes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use syn::visit::Visit;

/// The allow file, relative to the workspace root.
pub const ALLOW_FILE: &str = "ci/code-pins/allow.ron";

/// `ci/code-pins/allow.ron`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    /// Crates linked only by processes that load no plugin library, each with the reason.
    /// Their sources are not scanned.
    pub no_plugin_process: BTreeMap<String, String>,
    pub rows: Vec<Row>,
}

/// One classified holder.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// The source file, relative to the workspace root.
    pub file: String,
    /// The item, as the check names it: `Struct.field`, `Enum::Variant.field`, `fn name`,
    /// `Type::method`, `Trait::method`, or `trait Name` for a `provided-method` row.
    pub item: String,
    pub class: Class,
    pub reason: String,
}

/// How a holder is safe against a plugin's unmapping, written in the file as its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum Class {
    /// It takes a pin on what it keeps (a `Pinned`, a `CodePin` beside the value).
    Pinned,
    /// A trait whose objects a pinned holder keeps; it carries `code_pin_method!()`.
    ProvidedMethod,
    /// Owned by the world, so replacing the world drops it before the unmap.
    WorldOwned,
    /// A static in a crate a plugin links its own copy of; the host never reads the plugin's.
    PerLibrary,
    /// Queued work drained at the swap's sync point, before the unmap.
    DrainedAtSync,
    /// Set only by host code, from values that never come from a world: plugin code cannot
    /// reach it.
    HostOnly,
    /// The function uses the closure or value during the call and keeps nothing.
    CallOnly,
    /// A static descriptor or table; whoever holds it is classified where it is held.
    StaticDescriptor,
    /// Still to pin, or to show is one of the others, in SCRIPT-32b.
    Pending,
}

impl Class {
    const NAMES: [(&'static str, Class); 9] = [
        ("pinned", Class::Pinned),
        ("provided-method", Class::ProvidedMethod),
        ("world-owned", Class::WorldOwned),
        ("per-library", Class::PerLibrary),
        ("drained-at-sync", Class::DrainedAtSync),
        ("host-only", Class::HostOnly),
        ("call-only", Class::CallOnly),
        ("static-descriptor", Class::StaticDescriptor),
        ("pending: SCRIPT-32b", Class::Pending),
    ];
}

impl TryFrom<String> for Class {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Class::NAMES
            .iter()
            .find(|(name, _)| *name == text)
            .map(|(_, class)| *class)
            .ok_or_else(|| format!("unknown class `{text}`"))
    }
}

/// One item that can hold code or data.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub file: String,
    pub item: String,
    /// What it holds: `Box<dyn>`, `fn`, `impl Fn`, `&'static`.
    pub kind: String,
    pub line: usize,
}

/// Every hit in the crates `allow` does not exempt, and each trait with whether it carries the
/// macro, keyed by file and `trait Name`.
type Found = (Vec<Hit>, BTreeMap<(String, String), bool>);

fn find(root: &Path, crates: &BTreeMap<String, String>, allow: &Allow) -> Result<Found, String> {
    let mut hits = Vec::new();
    let mut traits = BTreeMap::new();
    for (name, dir) in crates {
        if allow.no_plugin_process.contains_key(name) {
            continue;
        }
        for file in sources(&root.join(dir).join("src")) {
            let rel = rel(root, &file);
            let text = std::fs::read_to_string(&file)
                .map_err(|err| format!("{}: {err}", file.display()))?;
            let parsed = syn::parse_file(&text).map_err(|err| format!("{rel}: {err}"))?;
            let mut scan = Scan::new(&rel);
            scan.visit_file(&parsed);
            hits.extend(scan.hits);
            for (name, has) in scan.traits {
                traits.insert((rel.clone(), format!("trait {name}")), has);
            }
        }
    }
    Ok((hits, traits))
}

/// `xtask check-code-pins --list`: every hit with no row, one per line as a row to fill in.
pub fn list_unclassified(root: &Path) -> Result<String, String> {
    let allow = read_allow(&root.join(ALLOW_FILE))?;
    let crates = crates(root)?;
    let (hits, _) = find(root, &crates, &allow)?;
    let known: BTreeSet<(&str, &str)> = allow
        .rows
        .iter()
        .map(|r| (r.file.as_str(), r.item.as_str()))
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = String::new();
    for hit in &hits {
        if known.contains(&(hit.file.as_str(), hit.item.as_str()))
            || !seen.insert((hit.file.clone(), hit.item.clone()))
        {
            continue;
        }
        out.push_str(&format!(
            "(file: {:?}, item: {:?}, class: \"?\", reason: \"{}\"),\n",
            hit.file, hit.item, hit.kind
        ));
    }
    Ok(out)
}

/// Runs the check on the workspace at `root`; `Ok` is the summary line.
pub fn check_code_pins(root: &Path) -> Result<String, String> {
    let allow = read_allow(&root.join(ALLOW_FILE))?;
    let crates = crates(root)?;
    let mut errors = Vec::new();
    for name in allow.no_plugin_process.keys() {
        if !crates.contains_key(name) {
            errors.push(format!(
                "{ALLOW_FILE}: no_plugin_process names no crate `{name}`"
            ));
        }
    }
    let (hits, traits) = find(root, &crates, &allow)?;
    errors.extend(judge(&hits, &traits, &allow));
    if !errors.is_empty() {
        errors.push(format!(
            "code pin check failed: every place a plugin's code or data can be held is classified \
             in {ALLOW_FILE} (SCRIPT-32; euc_kernel::code_pin)"
        ));
        return Err(errors.join("\n"));
    }
    let pending = allow
        .rows
        .iter()
        .filter(|r| r.class == Class::Pending)
        .count();
    Ok(format!(
        "code pin check ok: {} holders in {} crates classified, {} crates with no plugin process, \
         {pending} pending",
        allow.rows.len(),
        crates.len() - allow.no_plugin_process.len(),
        allow.no_plugin_process.len()
    ))
}

pub fn read_allow(path: &Path) -> Result<Allow, String> {
    let text = crate::layers::read(path)?;
    ron::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
}

/// Every hit has a row, every row a hit (or, for `provided-method`, a trait carrying the
/// macro), and no item has two rows.
pub fn judge(
    hits: &[Hit],
    traits: &BTreeMap<(String, String), bool>,
    allow: &Allow,
) -> Vec<String> {
    let mut errors = Vec::new();
    let mut rows: BTreeMap<(&str, &str), &Row> = BTreeMap::new();
    for row in &allow.rows {
        if rows
            .insert((row.file.as_str(), row.item.as_str()), row)
            .is_some()
        {
            errors.push(format!(
                "{ALLOW_FILE}: two rows for {} {}",
                row.file, row.item
            ));
        }
        if row.reason.trim().is_empty() {
            errors.push(format!(
                "{ALLOW_FILE}: {} {} has no reason",
                row.file, row.item
            ));
        }
    }
    let found: BTreeSet<(&str, &str)> = hits
        .iter()
        .map(|h| (h.file.as_str(), h.item.as_str()))
        .collect();
    for hit in hits {
        if !rows.contains_key(&(hit.file.as_str(), hit.item.as_str())) {
            errors.push(format!(
                "{}:{}: `{}` can hold a plugin's code or data ({}) and has no row",
                hit.file, hit.line, hit.item, hit.kind
            ));
        }
    }
    let mut reported = BTreeSet::new();
    errors.retain(|e| reported.insert(e.clone()));
    for row in &allow.rows {
        let key = (row.file.clone(), row.item.clone());
        if row.class == Class::ProvidedMethod {
            match traits.get(&key) {
                Some(true) => {}
                Some(false) => errors.push(format!(
                    "{}: {} is classed provided-method but has no code_pin_method!()",
                    row.file, row.item
                )),
                None => errors.push(format!(
                    "{ALLOW_FILE}: {} {} names no trait the check finds",
                    row.file, row.item
                )),
            }
        } else if !found.contains(&(row.file.as_str(), row.item.as_str())) {
            errors.push(format!(
                "{ALLOW_FILE}: {} {} names nothing the check finds; remove the row",
                row.file, row.item
            ));
        }
    }
    errors
}

/// Every workspace crate under `crates/` (name to folder, relative to `root`).
fn crates(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let groups = std::fs::read_dir(root.join("crates")).map_err(|e| e.to_string())?;
    for group in groups.flatten() {
        let Ok(members) = std::fs::read_dir(group.path()) else {
            continue;
        };
        for member in members.flatten() {
            let manifest = member.path().join("Cargo.toml");
            let Ok(text) = std::fs::read_to_string(&manifest) else {
                continue;
            };
            let Some(name) = text
                .lines()
                .find_map(|l| l.strip_prefix("name = \"")?.strip_suffix('"'))
            else {
                continue;
            };
            out.insert(name.to_string(), rel(root, &member.path()));
        }
    }
    Ok(out)
}

/// The `.rs` files under `dir`, sorted, less test modules kept in their own files.
fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "tests") {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name != "tests.rs" && !name.ends_with("_tests.rs") {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Whether `attrs` hold `#[cfg(test)]`.
fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.parse_args::<syn::Meta>()
                .is_ok_and(|m| m.path().is_ident("test"))
    })
}

/// The kinds of holding `ty` contains, outermost first.
pub fn holds(ty: &syn::Type) -> Vec<&'static str> {
    let mut find = Holds::default();
    find.visit_type(ty);
    find.kinds
}

#[derive(Default)]
struct Holds {
    kinds: Vec<&'static str>,
}

impl Holds {
    fn push(&mut self, kind: &'static str) {
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
        }
    }
}

fn fn_bound(bounds: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>) -> bool {
    bounds.iter().any(|b| match b {
        syn::TypeParamBound::Trait(t) => t
            .path
            .segments
            .last()
            .is_some_and(|s| matches!(s.ident.to_string().as_str(), "Fn" | "FnMut" | "FnOnce")),
        _ => false,
    })
}

impl<'ast> Visit<'ast> for Holds {
    fn visit_type_path(&mut self, ty: &'ast syn::TypePath) {
        // A type argument of a marker or a query names types and holds no value of them:
        // `PhantomData<fn() -> T>`, `QueryState<(&'static mut A, &'static B)>`.
        if ty.path.segments.last().is_some_and(|s| {
            matches!(
                s.ident.to_string().as_str(),
                "PhantomData" | "QueryState" | "Query"
            )
        }) {
            return;
        }
        if let Some(last) = ty.path.segments.last()
            && matches!(last.ident.to_string().as_str(), "Box" | "Arc" | "Rc")
            && let syn::PathArguments::AngleBracketed(args) = &last.arguments
            && args.args.iter().any(|a| {
                matches!(a, syn::GenericArgument::Type(syn::Type::TraitObject(t)) if t.dyn_token.is_some())
            })
        {
            self.push("dyn");
        }
        syn::visit::visit_type_path(self, ty);
    }

    fn visit_type_bare_fn(&mut self, ty: &'ast syn::TypeBareFn) {
        self.push("fn");
        syn::visit::visit_type_bare_fn(self, ty);
    }

    fn visit_type_impl_trait(&mut self, ty: &'ast syn::TypeImplTrait) {
        if fn_bound(&ty.bounds) {
            self.push("impl Fn");
        }
        syn::visit::visit_type_impl_trait(self, ty);
    }

    fn visit_type_reference(&mut self, ty: &'ast syn::TypeReference) {
        let is_static = ty.lifetime.as_ref().is_some_and(|l| l.ident == "static");
        let is_str = matches!(&*ty.elem, syn::Type::Path(p) if p.path.is_ident("str"));
        if is_static && !is_str {
            self.push("&'static");
        }
        syn::visit::visit_type_reference(self, ty);
    }
}

/// One file's items.
struct Scan<'a> {
    file: &'a str,
    hits: Vec<Hit>,
    /// Each trait's name and whether it carries `code_pin_method!()`.
    traits: Vec<(String, bool)>,
}

impl<'a> Scan<'a> {
    fn new(file: &'a str) -> Self {
        Self {
            file,
            hits: Vec::new(),
            traits: Vec::new(),
        }
    }

    fn hit(&mut self, item: String, kinds: &[&'static str], span: proc_macro2::Span) {
        if kinds.is_empty() {
            return;
        }
        self.hits.push(Hit {
            file: self.file.to_string(),
            item,
            kind: kinds.join(", "),
            line: span.start().line,
        });
    }

    fn fields(&mut self, owner: &str, fields: &syn::Fields) {
        for (i, field) in fields.iter().enumerate() {
            let name = field
                .ident
                .as_ref()
                .map_or_else(|| i.to_string(), ToString::to_string);
            let kinds = holds(&field.ty);
            self.hit(format!("{owner}.{name}"), &kinds, field.ty_span());
        }
    }

    fn signature(&mut self, item: String, sig: &syn::Signature) {
        let mut kinds: Vec<&'static str> = Vec::new();
        let mut add = |k: Vec<&'static str>| {
            for k in k {
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
        };
        for input in &sig.inputs {
            if let syn::FnArg::Typed(arg) = input {
                add(holds(&arg.ty));
            }
        }
        for param in &sig.generics.params {
            if let syn::GenericParam::Type(t) = param
                && fn_bound(&t.bounds)
            {
                add(vec!["F: Fn"]);
            }
        }
        if let Some(clause) = &sig.generics.where_clause {
            for pred in &clause.predicates {
                if let syn::WherePredicate::Type(t) = pred
                    && fn_bound(&t.bounds)
                {
                    add(vec!["F: Fn"]);
                }
            }
        }
        self.hit(item, &kinds, sig.ident.span());
    }
}

trait TySpan {
    fn ty_span(&self) -> proc_macro2::Span;
}

impl TySpan for syn::Field {
    fn ty_span(&self) -> proc_macro2::Span {
        self.ident
            .as_ref()
            .map_or_else(|| syn::spanned::Spanned::span(&self.ty), |i| i.span())
    }
}

fn is_pub(vis: &syn::Visibility) -> bool {
    !matches!(vis, syn::Visibility::Inherited)
}

fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(p) => p
            .path
            .segments
            .last()
            .map_or_else(String::new, |s| s.ident.to_string()),
        other => quote::quote!(#other).to_string(),
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !is_test(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        if !is_test(&item.attrs) {
            self.fields(&item.ident.to_string(), &item.fields);
        }
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        if is_test(&item.attrs) {
            return;
        }
        for variant in &item.variants {
            self.fields(
                &format!("{}::{}", item.ident, variant.ident),
                &variant.fields,
            );
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !is_test(&item.attrs) && is_pub(&item.vis) {
            self.signature(format!("fn {}", item.sig.ident), &item.sig);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        // A trait impl's signatures are the trait's, found at the trait.
        if is_test(&item.attrs) || item.trait_.is_some() {
            return;
        }
        let owner = type_name(&item.self_ty);
        for inner in &item.items {
            if let syn::ImplItem::Fn(f) = inner
                && is_pub(&f.vis)
                && !is_test(&f.attrs)
            {
                self.signature(format!("{owner}::{}", f.sig.ident), &f.sig);
            }
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if is_test(&item.attrs) {
            return;
        }
        let name = item.ident.to_string();
        let mut carries = false;
        for inner in &item.items {
            match inner {
                syn::TraitItem::Fn(f) => {
                    self.signature(format!("{name}::{}", f.sig.ident), &f.sig);
                }
                syn::TraitItem::Macro(m)
                    if m.mac
                        .path
                        .segments
                        .last()
                        .is_some_and(|s| s.ident == "code_pin_method") =>
                {
                    carries = true;
                }
                _ => {}
            }
        }
        self.traits.push((name, carries));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(src: &str) -> (Vec<Hit>, Vec<(String, bool)>) {
        let parsed = syn::parse_file(src).unwrap();
        let mut scan = Scan::new("x.rs");
        scan.visit_file(&parsed);
        (scan.hits, scan.traits)
    }

    fn items(src: &str) -> Vec<(String, String)> {
        scan(src).0.into_iter().map(|h| (h.item, h.kind)).collect()
    }

    #[test]
    fn every_shape_of_held_code_is_found() {
        let found = items(
            r#"
            pub struct Holder {
                sinks: Vec<Box<dyn Sink>>,
                shared: Option<std::sync::Arc<dyn Fn() + Send>>,
                hook: fn(u64) -> u64,
                name: &'static str,
                table: &'static [u8],
                plain: Vec<u8>,
                marker: PhantomData<fn() -> u8>,
                query: Option<QueryState<(&'static mut A, &'static B)>>,
                boxed: Box<u8>,
            }
            pub enum Slot { Code(Rc<dyn Any>), Empty }
            pub struct Tuple(Box<dyn Sink>);
            impl Holder {
                pub fn add(&mut self, sink: Box<dyn Sink>) {}
                pub fn with(self, f: impl FnMut(u32)) -> Self { self }
                pub fn on<F: Fn()>(&mut self, f: F) {}
                pub fn when<F>(&mut self, f: F) where F: FnOnce() {}
                fn private(&mut self, sink: Box<dyn Sink>) {}
                pub fn returns(&self) -> Box<dyn Sink> { todo!() }
            }
            impl Sink for Holder { fn take(&mut self, s: Box<dyn Sink>) {} }
            pub fn free(hook: fn()) {}
            fn hidden(hook: fn()) {}
            pub trait Sink { fn take(&mut self, s: Box<dyn Sink>); }
            #[cfg(test)]
            mod tests { pub struct T { f: fn() } }
            "#,
        );
        assert_eq!(
            found,
            [
                ("Holder.sinks", "dyn"),
                ("Holder.shared", "dyn"),
                ("Holder.hook", "fn"),
                ("Holder.table", "&'static"),
                ("Slot::Code.0", "dyn"),
                ("Tuple.0", "dyn"),
                ("Holder::add", "dyn"),
                ("Holder::with", "impl Fn"),
                ("Holder::on", "F: Fn"),
                ("Holder::when", "F: Fn"),
                ("fn free", "fn"),
                ("Sink::take", "dyn"),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
        );
    }

    #[test]
    fn a_trait_carrying_the_macro_is_seen() {
        let (_, traits) = scan(
            "pub trait A { euc_kernel::code_pin_method!(); fn f(&self); }
             pub trait B { fn f(&self); }",
        );
        assert_eq!(traits, [("A".to_string(), true), ("B".to_string(), false)]);
    }

    fn allow(rows: &[(&str, &str, Class)]) -> Allow {
        Allow {
            no_plugin_process: BTreeMap::new(),
            rows: rows
                .iter()
                .map(|(file, item, class)| Row {
                    file: file.to_string(),
                    item: item.to_string(),
                    class: *class,
                    reason: "because".into(),
                })
                .collect(),
        }
    }

    fn hit(item: &str) -> Hit {
        Hit {
            file: "x.rs".into(),
            item: item.into(),
            kind: "dyn".into(),
            line: 1,
        }
    }

    #[test]
    fn an_unclassified_hit_a_stale_row_and_a_trait_without_the_macro_fail() {
        let traits = BTreeMap::from([
            (("x.rs".to_string(), "trait Good".to_string()), true),
            (("x.rs".to_string(), "trait Bare".to_string()), false),
        ]);
        let ok = allow(&[
            ("x.rs", "Holder.sinks", Class::Pinned),
            ("x.rs", "trait Good", Class::ProvidedMethod),
        ]);
        assert!(judge(&[hit("Holder.sinks")], &traits, &ok).is_empty());

        let errors = judge(&[hit("Holder.sinks"), hit("Holder.new")], &traits, &ok);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("`Holder.new`") && errors[0].contains("has no row"));

        let stale = allow(&[
            ("x.rs", "Holder.sinks", Class::Pinned),
            ("x.rs", "Holder.gone", Class::WorldOwned),
        ]);
        let errors = judge(&[hit("Holder.sinks")], &traits, &stale);
        assert!(errors
            .iter()
            .any(|e| e.contains("Holder.gone") && e.contains("remove the row")));

        let bare = allow(&[
            ("x.rs", "Holder.sinks", Class::Pinned),
            ("x.rs", "trait Bare", Class::ProvidedMethod),
            ("x.rs", "trait Missing", Class::ProvidedMethod),
        ]);
        let errors = judge(&[hit("Holder.sinks")], &traits, &bare);
        assert!(errors
            .iter()
            .any(|e| e.contains("trait Bare") && e.contains("no code_pin_method")));
        assert!(errors
            .iter()
            .any(|e| e.contains("trait Missing") && e.contains("names no trait")));

        let twice = allow(&[
            ("x.rs", "Holder.sinks", Class::Pinned),
            ("x.rs", "Holder.sinks", Class::HostOnly),
        ]);
        assert!(judge(&[hit("Holder.sinks")], &traits, &twice)
            .iter()
            .any(|e| e.contains("two rows")));
    }

    #[test]
    fn a_class_is_read_by_its_text() {
        assert_eq!(
            Class::try_from("call-only".to_string()),
            Ok(Class::CallOnly)
        );
        assert_eq!(
            Class::try_from("pending: SCRIPT-32b".to_string()),
            Ok(Class::Pending)
        );
        assert!(Class::try_from("pinnned".to_string()).is_err());
    }

    #[test]
    fn the_allow_file_parses_and_names_known_crates() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let allow = read_allow(&root.join(ALLOW_FILE)).unwrap();
        let crates = crates(root).unwrap();
        for name in allow.no_plugin_process.keys() {
            assert!(crates.contains_key(name), "{name}");
        }
    }
}
