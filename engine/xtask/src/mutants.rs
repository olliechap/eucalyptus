//! `xtask mutants` (VER-37): the nightly mutation run. The code a day's changes touched is
//! mutated one small change at a time, and each crate's own tests run against each mutant. A
//! mutant the tests still pass is a survivor: a place where the code can be wrong and no test
//! notices. A crate whose tests let more than `verify.mutation_survival_max` of its mutants
//! survive fails the run, and `euc_verify` files a `Test` finding and a task from the lines this
//! command prints (`euc_verify::mutation`).
//!
//! The mutator is in the repository and runs on the pinned stable toolchain, as VER-07's fuzzer
//! does: it parses each changed file with `syn`, visits only function bodies outside test code,
//! and makes the mutants on changed lines. Mutants are made in a copy of the repository under
//! `target/mutants/tree`, never in the checkout, so a run that is cut off leaves the sources as
//! they were. Selection is deterministic: the changed code comes from git (by default the last
//! day of HEAD's first-parent history, measured from HEAD's commit time, not the clock), and a
//! run with more mutants than `verify.mutation_max_mutants` samples them from a printed seed.
//!
//! The lines `euc_verify::mutation::parse_log` reads:
//!
//! ```text
//! mutation suite: <crate> survival <s> (<n> of <m> survived, <u> unviable, <r> not run) over|within <max>
//! mutation survived: <crate> <file>:<line> <op> <change>
//! mutation rerun: <crate> <command>
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use syn::spanned::Spanned;
use syn::visit::Visit;

pub const USAGE: &str = "cargo run --release -p xtask -- mutants [--base REF] [--crate C]... [--file F]... [--seed S] [--max N] [--skip N] [--minutes M] [--list]";

/// The settings this command reads.
pub const SURVIVAL_KEY: &str = "verify.mutation_survival_max";
pub const MINUTES_KEY: &str = "verify.mutation_minutes";
pub const MAX_KEY: &str = "verify.mutation_max_mutants";
pub const FACTOR_KEY: &str = "verify.mutation_timeout_factor";
const DEFAULT_SURVIVAL: f64 = 0.2;
const DEFAULT_MINUTES: u64 = 150;
const DEFAULT_MAX: u64 = 200;
const DEFAULT_FACTOR: u64 = 3;
/// Added to a mutant's test timeout, so a suite that runs in a moment still has time to start.
const TIMEOUT_SLACK_S: u64 = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MutantsArgs {
    pub base: Option<String>,
    pub crates: Vec<String>,
    /// Only mutants in files whose repository path contains one of these (VER-39).
    pub files: Vec<String>,
    pub seed: Option<u64>,
    pub max: Option<usize>,
    pub minutes: Option<u64>,
    /// Leave out the first N selected mutants, in run order: resumes a run cut off after
    /// `mutant N/...` (VER-39). The skipped ones are not counted.
    pub skip: usize,
    pub list: bool,
}

fn number(flag: &str, value: Option<String>) -> Result<u64, String> {
    let value = value.ok_or_else(|| format!("{flag} needs a value"))?;
    value
        .parse()
        .map_err(|_| format!("{flag} {value}: not a whole number"))
}

impl MutantsArgs {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--base" => out.base = Some(args.next().ok_or("--base needs a value")?),
                "--crate" | "-p" => out.crates.push(args.next().ok_or("--crate needs a value")?),
                "--file" => out.files.push(args.next().ok_or("--file needs a value")?),
                "--seed" => out.seed = Some(number("--seed", args.next())?),
                "--max" => out.max = Some(number("--max", args.next())?.max(1) as usize),
                "--skip" => out.skip = number("--skip", args.next())? as usize,
                "--minutes" => out.minutes = Some(number("--minutes", args.next())?.max(1)),
                "--list" => out.list = true,
                other => return Err(format!("unknown argument {other}\nusage: {USAGE}")),
            }
        }
        Ok(out)
    }
}

/// A kind of change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Op {
    /// A comparison negated: `==`/`!=`, `<`/`>=`, `>`/`<=`.
    Cmp,
    /// `+`/`-`, `*`/`/`, `%` to `*`, and their assignments.
    Arith,
    /// `&`/`|`, `^` to `&`, `<<`/`>>`, and their assignments.
    Bit,
    /// `&&`/`||`.
    Logic,
    /// `true`/`false`.
    Bool,
    /// A `!` deleted.
    Not,
    /// A function's body replaced by a default of its return type.
    Return,
    /// An expression statement that calls or assigns, deleted.
    Delete,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Op::Cmp => "cmp",
            Op::Arith => "arith",
            Op::Bit => "bit",
            Op::Logic => "logic",
            Op::Bool => "bool",
            Op::Not => "not",
            Op::Return => "return",
            Op::Delete => "delete",
        }
    }
}

/// One mutant: `range` of `file` replaced by `replacement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    pub krate: String,
    /// Relative to the repository root.
    pub file: String,
    pub line: u32,
    /// From 1, in characters.
    pub column: u32,
    pub op: Op,
    /// The text the mutant replaces.
    pub original: String,
    pub replacement: String,
    /// Bytes of the file.
    pub range: Range<usize>,
    /// What a person reads: `` `a < b` -> `a >= b` ``.
    pub change: String,
}

impl Mutant {
    /// `engine/crates/x/src/a.rs:42:17 cmp `a < b` -> `a >= b``.
    pub fn describe(&self) -> String {
        format!(
            "{}:{}:{} {} {}",
            self.file,
            self.line,
            self.column,
            self.op.name(),
            self.change
        )
    }

    /// The file's text with this mutant applied.
    pub fn apply(&self, source: &str) -> Result<String, String> {
        match source.get(self.range.clone()) {
            Some(text) if text == self.original => {
                let mut out = String::with_capacity(source.len() + self.replacement.len());
                out.push_str(&source[..self.range.start]);
                out.push_str(&self.replacement);
                out.push_str(&source[self.range.end..]);
                Ok(out)
            }
            _ => Err(format!(
                "{}: the source changed under the mutant",
                self.describe()
            )),
        }
    }
}

/// What a mutant's tests did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A test failed.
    Killed,
    /// Every test passed.
    Survived,
    /// The tests ran past the timeout; counted as killed.
    Timeout,
    /// The mutant did not build; not counted.
    Unviable,
    /// The time budget ran out first; not counted.
    NotRun,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Killed => "killed",
            Outcome::Survived => "survived",
            Outcome::Timeout => "timeout",
            Outcome::Unviable => "unviable",
            Outcome::NotRun => "not run",
        }
    }
}

/// Repository-relative file → the new side's changed lines.
pub type ChangedLines = BTreeMap<String, BTreeSet<u32>>;

/// The new side's changed lines of `git diff -U0` output.
pub fn parse_diff(diff: &str) -> ChangedLines {
    let mut out = ChangedLines::new();
    let mut file: Option<String> = None;
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            file = path.strip_prefix("b/").map(str::to_string);
            continue;
        }
        let (Some(file), Some(hunk)) = (&file, line.strip_prefix("@@ ")) else {
            continue;
        };
        // `@@ -a[,b] +c[,d] @@`
        let Some(new) = hunk.split_whitespace().find(|w| w.starts_with('+')) else {
            continue;
        };
        let mut parts = new[1..].split(',');
        let start: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let count: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
        if count == 0 {
            continue;
        }
        out.entry(file.clone())
            .or_default()
            .extend(start..start.saturating_add(count));
    }
    out.retain(|_, lines| !lines.is_empty());
    out
}

/// Whether a repository-relative path is library or binary source the mutator may change:
/// `engine/crates/<group>/<crate>/src/**.rs`. Tests, benches, examples and build scripts are
/// not.
pub fn crate_dir_of(file: &str) -> Option<String> {
    let rest = file.strip_prefix("engine/crates/")?;
    let mut parts = rest.splitn(4, '/');
    let (group, krate, src) = (parts.next()?, parts.next()?, parts.next()?);
    let tail = parts.next()?;
    (src == "src" && tail.ends_with(".rs")).then(|| format!("engine/crates/{group}/{krate}"))
}

/// The mutants of `source` on `lines`, in file order.
pub fn mutants_in(
    source: &str,
    file: &str,
    krate: &str,
    lines: &BTreeSet<u32>,
) -> Result<Vec<Mutant>, String> {
    if source.lines().take(5).any(|l| l.contains("@generated")) {
        return Ok(Vec::new());
    }
    let parsed = syn::parse_file(source).map_err(|err| format!("{file}: {err}"))?;
    let mut finder = Finder {
        source,
        line_starts: std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .collect(),
        lines,
        in_fn: 0,
        generics: Vec::new(),
        found: Vec::new(),
    };
    finder.visit_file(&parsed);
    let mut out: Vec<Mutant> = finder
        .found
        .into_iter()
        .map(|f| Mutant {
            krate: krate.to_string(),
            file: file.to_string(),
            line: f.line,
            column: f.column,
            op: f.op,
            original: source[f.range.clone()].to_string(),
            replacement: f.replacement,
            range: f.range,
            change: f.change,
        })
        .collect();
    out.sort_by(|a, b| {
        (a.range.start, a.op, &a.replacement).cmp(&(b.range.start, b.op, &b.replacement))
    });
    out.dedup();
    Ok(out)
}

struct Found {
    line: u32,
    column: u32,
    op: Op,
    range: Range<usize>,
    replacement: String,
    change: String,
}

struct Finder<'a> {
    source: &'a str,
    line_starts: Vec<usize>,
    lines: &'a BTreeSet<u32>,
    /// Depth of function bodies: only code inside one is mutated.
    in_fn: u32,
    /// Generic type parameters in scope, from impls and functions.
    generics: Vec<Vec<String>>,
    found: Vec<Found>,
}

/// One line, whitespace collapsed, at most 72 characters.
fn short(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= 72 {
        flat
    } else {
        let cut: String = flat.chars().take(69).collect();
        format!("{cut}...")
    }
}

fn is_test_attr(attr: &syn::Attribute) -> bool {
    let path = attr.path();
    if path.segments.last().is_some_and(|s| s.ident == "test") {
        return true;
    }
    if path.is_ident("cfg") {
        let text = quote::ToTokens::to_token_stream(&attr.meta)
            .to_string()
            .replace(' ', "");
        return text.contains("test") && !text.contains("not(test");
    }
    false
}

fn is_test_code(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(is_test_attr)
}

const INTS: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

impl Finder<'_> {
    /// The byte offset of a span's start or end.
    fn offset(&self, at: proc_macro2::LineColumn) -> Option<usize> {
        let start = *self.line_starts.get(at.line.checked_sub(1)?)?;
        let line = &self.source[start..];
        let within = line
            .char_indices()
            .nth(at.column)
            .map_or(line.len(), |(i, _)| i);
        Some(start + within)
    }

    fn range(&self, span: proc_macro2::Span) -> Option<Range<usize>> {
        Some(self.offset(span.start())?..self.offset(span.end())?)
    }

    fn push(
        &mut self,
        span: proc_macro2::Span,
        range: Range<usize>,
        op: Op,
        replacement: &str,
        change: String,
    ) {
        let start = span.start();
        self.found.push(Found {
            line: start.line as u32,
            column: start.column as u32 + 1,
            op,
            range,
            replacement: replacement.to_string(),
            change,
        });
    }

    fn changed(&self, span: proc_macro2::Span) -> bool {
        self.in_fn > 0 && self.lines.contains(&(span.start().line as u32))
    }

    fn changed_within(&self, span: proc_macro2::Span) -> bool {
        let (from, to) = (span.start().line as u32, span.end().line as u32);
        self.lines.range(from..=to).next().is_some()
    }

    /// A function: its body is mutated, and replaced by its return type's defaults.
    fn function(
        &mut self,
        attrs: &[syn::Attribute],
        sig: &syn::Signature,
        block: &syn::Block,
        visit: impl FnOnce(&mut Self),
    ) {
        if is_test_code(attrs) {
            return;
        }
        let names = sig
            .generics
            .type_params()
            .map(|p| p.ident.to_string())
            .collect();
        self.generics.push(names);
        if sig.constness.is_none()
            && sig.asyncness.is_none()
            && sig.ident != "main"
            && self.changed_within(block.span())
        {
            self.return_defaults(sig, block);
        }
        self.in_fn += 1;
        visit(self);
        self.in_fn -= 1;
        self.generics.pop();
    }

    fn return_defaults(&mut self, sig: &syn::Signature, block: &syn::Block) {
        let open = block.brace_token.span.open();
        let close = block.brace_token.span.close();
        let (Some(start), Some(end)) = (self.offset(open.start()), self.offset(close.end())) else {
            return;
        };
        let body = &self.source[start..end];
        for value in self.defaults(&sig.output) {
            let replacement = if value.is_empty() {
                "{}".to_string()
            } else {
                format!("{{ {value} }}")
            };
            let inner = body.trim_start_matches('{').trim_end_matches('}').trim();
            if inner == value {
                continue;
            }
            let change = if value.is_empty() {
                format!("`fn {}` body emptied", sig.ident)
            } else {
                format!("`fn {}` body -> `{value}`", sig.ident)
            };
            self.push(open, start..end, Op::Return, &replacement, change);
        }
    }

    /// The defaults a body of this return type is replaced by; none where no default is sure
    /// to build (references, generics, `impl Trait`).
    fn defaults(&self, output: &syn::ReturnType) -> Vec<&'static str> {
        let syn::ReturnType::Type(_, ty) = output else {
            return vec![""];
        };
        self.defaults_of(ty)
    }

    fn defaults_of(&self, ty: &syn::Type) -> Vec<&'static str> {
        match ty {
            syn::Type::Paren(inner) => self.defaults_of(&inner.elem),
            syn::Type::Group(inner) => self.defaults_of(&inner.elem),
            syn::Type::Tuple(t) if t.elems.is_empty() => vec![""],
            syn::Type::Tuple(_) => vec!["Default::default()"],
            syn::Type::Reference(r) => match &*r.elem {
                syn::Type::Path(p) if p.path.is_ident("str") => vec!["\"\""],
                syn::Type::Slice(_) => vec!["&[]"],
                _ => Vec::new(),
            },
            syn::Type::Path(p) if p.qself.is_none() => {
                let Some(last) = p.path.segments.last() else {
                    return Vec::new();
                };
                let name = last.ident.to_string();
                if p.path.segments.len() == 1 && self.generics.iter().flatten().any(|g| *g == name)
                {
                    return Vec::new();
                }
                match name.as_str() {
                    "bool" => vec!["true", "false"],
                    n if INTS.contains(&n) => vec!["0", "1"],
                    "f32" | "f64" => vec!["0.0"],
                    "String" => vec!["String::new()"],
                    "Vec" => vec!["Vec::new()"],
                    "Option" => vec!["None"],
                    "Result" => {
                        let unit = match &last.arguments {
                            syn::PathArguments::AngleBracketed(args) => {
                                matches!(args.args.first(),
                                    Some(syn::GenericArgument::Type(syn::Type::Tuple(t)))
                                        if t.elems.is_empty())
                            }
                            _ => false,
                        };
                        if unit {
                            vec!["Ok(())"]
                        } else {
                            vec!["Ok(Default::default())"]
                        }
                    }
                    _ => vec!["Default::default()"],
                }
            }
            _ => Vec::new(),
        }
    }

    fn binary(&mut self, expr: &syn::ExprBinary) {
        use syn::BinOp::*;
        let swap: &[(&str, Op)] = match expr.op {
            Eq(_) => &[("!=", Op::Cmp)],
            Ne(_) => &[("==", Op::Cmp)],
            Lt(_) => &[(">=", Op::Cmp)],
            Ge(_) => &[("<", Op::Cmp)],
            Gt(_) => &[("<=", Op::Cmp)],
            Le(_) => &[(">", Op::Cmp)],
            Add(_) => &[("-", Op::Arith)],
            Sub(_) => &[("+", Op::Arith)],
            Mul(_) => &[("/", Op::Arith)],
            Div(_) => &[("*", Op::Arith)],
            Rem(_) => &[("*", Op::Arith)],
            AddAssign(_) => &[("-=", Op::Arith)],
            SubAssign(_) => &[("+=", Op::Arith)],
            MulAssign(_) => &[("/=", Op::Arith)],
            DivAssign(_) => &[("*=", Op::Arith)],
            BitAnd(_) => &[("|", Op::Bit)],
            BitOr(_) => &[("&", Op::Bit)],
            BitXor(_) => &[("&", Op::Bit)],
            Shl(_) => &[(">>", Op::Bit)],
            Shr(_) => &[("<<", Op::Bit)],
            BitAndAssign(_) => &[("|=", Op::Bit)],
            BitOrAssign(_) => &[("&=", Op::Bit)],
            And(_) => &[("||", Op::Logic)],
            Or(_) => &[("&&", Op::Logic)],
            _ => &[],
        };
        let span = expr.op.span();
        if swap.is_empty() || !self.changed(span) {
            return;
        }
        let op_text = quote::ToTokens::to_token_stream(&expr.op)
            .to_string()
            .replace(' ', "");
        let Some(start) = self.offset(span.start()) else {
            return;
        };
        let range = start..start + op_text.len();
        if self.source.get(range.clone()) != Some(op_text.as_str()) {
            return;
        }
        let whole = self.range(expr.span()).and_then(|r| self.source.get(r));
        for (to, op) in swap {
            let change = match whole {
                Some(text) if text.contains(&op_text) => {
                    let mutated = format!(
                        "{}{to}{}",
                        &self.source
                            [self.range(expr.left.span()).map_or(start, |r| r.start)..start],
                        &self.source
                            [range.end..self.range(expr.right.span()).map_or(range.end, |r| r.end)]
                    );
                    format!("`{}` -> `{}`", short(text), short(&mutated))
                }
                _ => format!("`{op_text}` -> `{to}`"),
            };
            self.push(span, range.clone(), *op, to, change);
        }
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !is_test_code(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if is_test_code(&item.attrs) {
            return;
        }
        let names = item
            .generics
            .type_params()
            .map(|p| p.ident.to_string())
            .collect();
        self.generics.push(names);
        syn::visit::visit_item_impl(self, item);
        self.generics.pop();
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if is_test_code(&item.attrs) {
            return;
        }
        // `Self` in a trait's default body is generic.
        self.generics.push(vec!["Self".to_string()]);
        syn::visit::visit_item_trait(self, item);
        self.generics.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.function(&item.attrs, &item.sig, &item.block, |me| {
            me.visit_block(&item.block)
        });
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(&item.attrs, &item.sig, &item.block, |me| {
            me.visit_block(&item.block)
        });
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(block) = &item.default {
            self.function(&item.attrs, &item.sig, block, |me| me.visit_block(block));
        }
    }

    fn visit_expr_binary(&mut self, expr: &'ast syn::ExprBinary) {
        self.binary(expr);
        syn::visit::visit_expr_binary(self, expr);
    }

    fn visit_expr_unary(&mut self, expr: &'ast syn::ExprUnary) {
        if let syn::UnOp::Not(token) = expr.op
            && self.changed(token.spans[0])
            && let Some(start) = self.offset(token.spans[0].start())
            && self.source.get(start..start + 1) == Some("!")
        {
            let change = match self.range(expr.span()).and_then(|r| self.source.get(r)) {
                Some(text) => format!("`{}` -> `{}`", short(text), short(&text[1..])),
                None => "`!` deleted".to_string(),
            };
            self.push(token.spans[0], start..start + 1, Op::Not, "", change);
        }
        syn::visit::visit_expr_unary(self, expr);
    }

    fn visit_lit_bool(&mut self, lit: &'ast syn::LitBool) {
        if self.changed(lit.span)
            && let Some(range) = self.range(lit.span)
        {
            let (from, to) = if lit.value {
                ("true", "false")
            } else {
                ("false", "true")
            };
            if self.source.get(range.clone()) == Some(from) {
                self.push(lit.span, range, Op::Bool, to, format!("`{from}` -> `{to}`"));
            }
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        if let syn::Stmt::Expr(expr, Some(semi)) = stmt {
            use syn::BinOp::*;
            let deletable = match expr {
                syn::Expr::Call(_) | syn::Expr::MethodCall(_) | syn::Expr::Assign(_) => true,
                syn::Expr::Binary(b) => matches!(
                    b.op,
                    AddAssign(_)
                        | SubAssign(_)
                        | MulAssign(_)
                        | DivAssign(_)
                        | RemAssign(_)
                        | BitAndAssign(_)
                        | BitOrAssign(_)
                        | BitXorAssign(_)
                        | ShlAssign(_)
                        | ShrAssign(_)
                ),
                _ => false,
            };
            let span = expr.span();
            if deletable
                && self.changed(span)
                && let (Some(start), Some(end)) =
                    (self.offset(span.start()), self.offset(semi.spans[0].end()))
                && start < end
            {
                let text = &self.source[start..end];
                let change = format!("`{}` deleted", short(text));
                self.push(span, start..end, Op::Delete, "", change);
            }
        }
        syn::visit::visit_stmt(self, stmt);
    }

    // Closures, consts and statics outside a function are not visited for mutants; macro
    // bodies are tokens to syn and are never reached.
}

/// splitmix64, as `euc_verify_harness::fuzz::Rng`: the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// At most `max` of `all`, chosen by `seed`, in their original order.
pub fn select(all: Vec<Mutant>, seed: u64, max: usize) -> Vec<Mutant> {
    if all.len() <= max {
        return all;
    }
    let mut order: Vec<usize> = (0..all.len()).collect();
    let mut rng = Rng(seed);
    for i in (1..order.len()).rev() {
        let j = (rng.next() % (i as u64 + 1)) as usize;
        order.swap(i, j);
    }
    let mut keep: Vec<usize> = order.into_iter().take(max).collect();
    keep.sort_unstable();
    let mut all: Vec<Option<Mutant>> = all.into_iter().map(Some).collect();
    keep.into_iter().filter_map(|i| all[i].take()).collect()
}

/// One crate's tally.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuiteVerdict {
    pub krate: String,
    pub killed: u32,
    pub survived: u32,
    pub timeout: u32,
    pub unviable: u32,
    pub not_run: u32,
}

impl SuiteVerdict {
    pub fn add(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Killed => self.killed += 1,
            Outcome::Survived => self.survived += 1,
            Outcome::Timeout => self.timeout += 1,
            Outcome::Unviable => self.unviable += 1,
            Outcome::NotRun => self.not_run += 1,
        }
    }

    /// Mutants whose tests ran to a verdict.
    pub fn tested(&self) -> u32 {
        self.killed + self.survived + self.timeout
    }

    /// Survivors over tested mutants; `None` when none was tested.
    pub fn survival(&self) -> Option<f64> {
        (self.tested() > 0).then(|| f64::from(self.survived) / f64::from(self.tested()))
    }

    /// Over the limit: the crate's tests are weak in the changed code.
    pub fn weak(&self, max: f64) -> bool {
        self.survival().is_some_and(|s| s > max)
    }

    /// The `mutation suite:` line.
    pub fn line(&self, max: f64) -> String {
        format!(
            "mutation suite: {} survival {:.2} ({} of {} survived, {} unviable, {} not run) {} {:.2}",
            self.krate,
            self.survival().unwrap_or(0.0),
            self.survived,
            self.tested(),
            self.unviable,
            self.not_run,
            if self.weak(max) { "over" } else { "within" },
            max
        )
    }
}

/// The `mutation survived:` line.
pub fn survivor_line(mutant: &Mutant) -> String {
    format!(
        "mutation survived: {} {}:{} {} {}",
        mutant.krate,
        mutant.file,
        mutant.line,
        mutant.op.name(),
        mutant.change
    )
}

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// How one `cargo test` went.
#[derive(Debug)]
pub struct Run {
    pub ok: bool,
    pub timed_out: bool,
    pub seconds: f64,
    pub output: String,
}

/// `cargo test -p <krate> --tests` (with `--no-run` to build only) in `workspace`, building
/// into `target`, killed with its process group after `timeout`.
pub fn cargo_test(
    workspace: &Path,
    target: &Path,
    krate: &str,
    build_only: bool,
    timeout: Duration,
) -> Result<Run, String> {
    let log = target.join(format!("mutants-{krate}.log"));
    fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let out = fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out
        .try_clone()
        .map_err(|e| format!("{}: {e}", log.display()))?;
    let mut command = Command::new(cargo());
    command
        .current_dir(workspace)
        .args(["test", "-q", "-p", krate, "--tests"])
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    if build_only {
        command.arg("--no-run");
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > timeout {
            timed_out = true;
            kill_group(child.id());
            let _ = child.kill();
            break child.wait().map_err(|e| e.to_string())?;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(Run {
        ok: status.success() && !timed_out,
        timed_out,
        seconds: started.elapsed().as_secs_f64(),
        output: fs::read_to_string(&log).unwrap_or_default(),
    })
}

/// How long a crate's mutants may take.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub timeout_factor: u64,
    /// When no further mutant starts.
    pub deadline: Option<Instant>,
}

/// Runs one crate's mutants in `workspace` (a copy the mutants may write to; the repository
/// root is its parent), each file restored after its mutant. Prints a line per mutant.
pub fn run_suite(
    repo: &Path,
    workspace: &Path,
    target: &Path,
    krate: &str,
    mutants: &[Mutant],
    limits: Limits,
) -> Result<Vec<(Mutant, Outcome)>, String> {
    let not_run = || -> Vec<(Mutant, Outcome)> {
        mutants
            .iter()
            .map(|m| (m.clone(), Outcome::NotRun))
            .collect()
    };
    if limits.deadline.is_some_and(|d| Instant::now() > d) {
        return Ok(not_run());
    }
    touch_sources(repo, mutants)?;
    let build = cargo_test(
        workspace,
        target,
        krate,
        true,
        Duration::from_secs(3 * 3600),
    )?;
    let baseline = if build.ok {
        cargo_test(workspace, target, krate, false, Duration::from_secs(3600))?
    } else {
        build
    };
    if !baseline.ok {
        println!(
            "mutants: {krate}: the unmutated tests fail, so its mutants are not run\n{}",
            tail(&baseline.output, 20)
        );
        return Ok(not_run());
    }
    let test_timeout = Duration::from_secs_f64(
        baseline.seconds * limits.timeout_factor as f64 + TIMEOUT_SLACK_S as f64,
    );
    let build_timeout = Duration::from_secs(1800);
    println!(
        "mutants: {krate}: {} mutants, baseline tests {:.1} s, timeout {:.0} s",
        mutants.len(),
        baseline.seconds,
        test_timeout.as_secs_f64()
    );
    let mut out = Vec::new();
    for (i, mutant) in mutants.iter().enumerate() {
        if limits.deadline.is_some_and(|d| Instant::now() > d) {
            out.push((mutant.clone(), Outcome::NotRun));
            continue;
        }
        let path = repo.join(&mutant.file);
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mutated = mutant.apply(&source)?;
        fs::write(&path, mutated).map_err(|e| format!("{}: {e}", path.display()))?;
        let started = Instant::now();
        let result = (|| -> Result<Outcome, String> {
            let built = cargo_test(workspace, target, krate, true, build_timeout)?;
            if !built.ok {
                return Ok(Outcome::Unviable);
            }
            let tested = cargo_test(workspace, target, krate, false, test_timeout)?;
            Ok(if tested.timed_out {
                Outcome::Timeout
            } else if tested.ok {
                Outcome::Survived
            } else {
                Outcome::Killed
            })
        })();
        fs::write(&path, &source).map_err(|e| format!("{}: {e}", path.display()))?;
        let outcome = result?;
        println!(
            "mutant {}/{} {} {}: {} ({:.1} s)",
            i + 1,
            mutants.len(),
            krate,
            mutant.describe(),
            outcome.name(),
            started.elapsed().as_secs_f64()
        );
        out.push((mutant.clone(), outcome));
    }
    Ok(out)
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The commit the changes are measured from, and how it was chosen. With no `base`, the last
/// first-parent commit at least a day older than HEAD's commit: a day's changes.
pub fn resolve_base(repo: &Path, base: Option<&str>) -> Result<(String, String), String> {
    if let Some(base) = base {
        let sha = git(repo, &["merge-base", base, "HEAD"])?;
        return Ok((sha, format!("merge base of {base} and HEAD")));
    }
    let head_time: u64 = git(repo, &["log", "-1", "--format=%ct", "HEAD"])?
        .parse()
        .map_err(|_| "git log: no commit time for HEAD".to_string())?;
    let before = head_time.saturating_sub(86_400);
    let sha = git(
        repo,
        &[
            "rev-list",
            "--first-parent",
            "-1",
            &format!("--before={before}"),
            "HEAD",
        ],
    )?;
    if sha.is_empty() {
        let root = git(repo, &["rev-list", "--max-parents=0", "HEAD"])?;
        let root = root.lines().next().unwrap_or_default().to_string();
        return Ok((
            root,
            "the first commit (no commit a day older than HEAD)".into(),
        ));
    }
    Ok((sha, "a day before HEAD's commit".into()))
}

/// The comment that marks a line whose mutants cannot change behaviour (VER-39), followed by
/// the reason: `// mutants: equivalent <reason>`, at the end of the line or alone on the line
/// above it. The comment must be the line's first `//` outside a string, so a doc comment or a
/// string that mentions it marks nothing.
pub const EQUIVALENT_MARK: &str = "mutants: equivalent";

/// The lines `source` marks equivalent, each with its reason, and the lines of markers that give
/// no reason, which are not honoured.
pub fn equivalent_lines(source: &str) -> (BTreeMap<u32, String>, Vec<u32>) {
    let mut marked = BTreeMap::new();
    let mut unexplained = Vec::new();
    for (index, text) in source.lines().enumerate() {
        let line = index as u32 + 1;
        // The first `//` outside a string literal on the line.
        let Some(at) = text.match_indices("//").map(|(i, _)| i).find(|&i| {
            let before = &text[..i];
            (before.matches('"').count() - before.matches("\\\"").count()) % 2 == 0
        }) else {
            continue;
        };
        let comment = &text[at + 2..];
        let Some(reason) = comment.trim_start().strip_prefix(EQUIVALENT_MARK) else {
            continue;
        };
        if !comment.starts_with(' ') || comment.starts_with("/") {
            continue;
        }
        let reason = reason.trim();
        if reason.is_empty() {
            unexplained.push(line);
            continue;
        }
        let alone = text[..at].trim().is_empty();
        marked.insert(if alone { line + 1 } else { line }, reason.to_string());
    }
    (marked, unexplained)
}

/// The mutants of the changed crate sources and, by crate, a note for each line an equivalent
/// marker kept from mutation and each marker that was not honoured, for the run to print.
pub type FoundMutants = (BTreeMap<String, Vec<Mutant>>, Vec<(String, String)>);

/// Every mutant of the changed crate sources, by crate, with the equivalent markers' notes.
pub fn find_mutants(repo: &Path, changed: &ChangedLines) -> Result<FoundMutants, String> {
    let mut out: BTreeMap<String, Vec<Mutant>> = BTreeMap::new();
    let mut notes = Vec::new();
    let mut names: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (file, lines) in changed {
        let Some(dir) = crate_dir_of(file) else {
            continue;
        };
        let name = names
            .entry(dir.clone())
            .or_insert_with(|| {
                fs::read_to_string(repo.join(&dir).join("Cargo.toml"))
                    .ok()
                    .and_then(|m| crate::layers::package_name(&m))
            })
            .clone();
        let Some(name) = name else {
            continue;
        };
        let Ok(source) = fs::read_to_string(repo.join(file)) else {
            continue; // deleted
        };
        match mutants_in(&source, file, &name, lines) {
            Ok(mut found) => {
                let (marked, unexplained) = equivalent_lines(&source);
                for line in unexplained.iter().filter(|l| lines.contains(l)) {
                    notes.push((
                        name.clone(),
                        format!(
                            "mutants: {file}:{line} has `// {EQUIVALENT_MARK}` with no reason; not honoured"
                        ),
                    ));
                }
                for (line, reason) in &marked {
                    let before = found.len();
                    found.retain(|m| m.line != *line);
                    let skipped = before - found.len();
                    if skipped > 0 {
                        notes.push((
                            name.clone(),
                            format!(
                                "mutants: equivalent {file}:{line} ({skipped} skipped): {reason}"
                            ),
                        ));
                    }
                }
                if !found.is_empty() {
                    out.entry(name).or_default().extend(found);
                }
            }
            Err(err) => println!("mutants: skipped {err}"),
        }
    }
    Ok((out, notes))
}

/// Copies the repository at `from` into `to` without `.git` or `target` folders, keeping each
/// file's modified time so the copy's builds reuse what has not changed.
pub fn copy_tree(from: &Path, to: &Path) -> Result<u64, String> {
    let mut copied = 0;
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let (src, dst) = (entry.path(), to.join(&name));
        if kind.is_dir() {
            copied += copy_tree(&src, &dst)?;
        } else if kind.is_file() {
            fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                let _ = fs::File::options()
                    .write(true)
                    .open(&dst)
                    .and_then(|f| f.set_modified(modified));
            }
            copied += 1;
        }
    }
    Ok(copied)
}

/// A setting as the project resolves it, or `default`.
fn setting(project: &Path, key: &str, default: f64) -> f64 {
    use euc_knowledge::settings::{load_catalogue, load_values, PROJECT_CONFIG_DIR};
    let Ok(loaded) = load_catalogue(project) else {
        return default;
    };
    let (saved, _) = load_values(&project.join(PROJECT_CONFIG_DIR), &loaded.catalogue);
    loaded
        .catalogue
        .resolve(&saved, None)
        .get(key)
        .and_then(|value| value.as_f64())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(default)
}

/// Kills the process group `leader` leads (cargo and every test process under it). The `--`
/// matters: util-linux's `kill` reads `-KILL -<pgid>` as two signal names, returns 0 and kills
/// nothing, which left every timed-out mutant's tests running forever (VER-39).
pub fn kill_group(leader: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{leader}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    let _ = leader;
}

/// Sets the modified time of every file `mutants` change to now, so the baseline rebuilds them.
/// The copy keeps the checkout's times, which are older than a build of a mutant that a run cut
/// off mid-mutant left in the copy's target; without this, cargo would take that build as up to
/// date and the baseline would test the mutant (VER-39).
pub fn touch_sources(repo: &Path, mutants: &[Mutant]) -> Result<(), String> {
    let now = std::time::SystemTime::now();
    let files: BTreeSet<&str> = mutants.iter().map(|m| m.file.as_str()).collect();
    for file in files {
        let path = repo.join(file);
        fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(now))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Runs the mutants; returns the process exit code.
pub fn mutants(engine: &Path, args: &MutantsArgs) -> Result<i32, String> {
    let started = Instant::now();
    let engine = &engine
        .canonicalize()
        .map_err(|e| format!("{}: {e}", engine.display()))?;
    let repo = engine
        .parent()
        .ok_or("the engine folder has no parent")?
        .to_path_buf();
    let (base, how) = resolve_base(&repo, args.base.as_deref())?;
    let diff = git(
        &repo,
        &[
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            &base,
            "--",
            "engine/crates",
        ],
    )?;
    let changed = parse_diff(&diff);
    let (found, notes) = find_mutants(&repo, &changed)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seed = args.seed.unwrap_or(now / 86_400);
    let max = args
        .max
        .unwrap_or_else(|| setting(&repo, MAX_KEY, DEFAULT_MAX as f64).max(1.0) as usize);
    let minutes = args
        .minutes
        .unwrap_or_else(|| setting(&repo, MINUTES_KEY, DEFAULT_MINUTES as f64).max(1.0) as u64);
    let survival_max = setting(&repo, SURVIVAL_KEY, DEFAULT_SURVIVAL);
    let factor = setting(&repo, FACTOR_KEY, DEFAULT_FACTOR as f64).max(1.0) as u64;
    let total: usize = found.values().map(Vec::len).sum();
    // Sampled over every crate before `--crate` filters, so a rerun of one crate runs the
    // same mutants as the night did.
    let chosen = select(found.into_values().flatten().collect(), seed, max);
    let mut by_crate: BTreeMap<String, Vec<Mutant>> = BTreeMap::new();
    for mutant in chosen {
        let file_kept = args.files.is_empty() || args.files.iter().any(|f| mutant.file.contains(f));
        if file_kept && (args.crates.is_empty() || args.crates.contains(&mutant.krate)) {
            by_crate
                .entry(mutant.krate.clone())
                .or_default()
                .push(mutant);
        }
    }
    let mut skip = args.skip;
    for mutants in by_crate.values_mut() {
        let cut = skip.min(mutants.len());
        mutants.drain(..cut);
        skip -= cut;
    }
    by_crate.retain(|_, mutants| !mutants.is_empty());
    if args.skip > 0 {
        println!(
            "mutants: skipped the first {} selected mutants (--skip)",
            args.skip
        );
    }
    let selected: usize = by_crate.values().map(Vec::len).sum();
    println!(
        "mutants: base {base} ({how}), {} changed files, {total} mutants, {selected} selected in {} crates (at most {max}, seed {seed}; rerun with --base {base} --seed {seed}), {minutes} min budget, survival limit {survival_max:.2}",
        changed.len(),
        by_crate.len()
    );
    // Only the crates this run looks at, so a marker anywhere else does not crowd the log.
    for (krate, note) in &notes {
        if args.crates.is_empty() || args.crates.contains(krate) {
            println!("{note}");
        }
    }
    if args.list {
        for mutant in by_crate.values().flatten() {
            println!("{} {}", mutant.krate, mutant.describe());
        }
        return Ok(0);
    }
    if by_crate.is_empty() {
        println!("mutants: no changed code to mutate");
        return Ok(0);
    }
    let work = engine.join("target/mutants");
    let tree = work.join("tree");
    let target = work.join("target");
    if tree.exists() {
        fs::remove_dir_all(&tree).map_err(|e| format!("{}: {e}", tree.display()))?;
    }
    let files = copy_tree(&repo, &tree)?;
    println!("mutants: copied {files} files into {}", tree.display());
    let limits = Limits {
        timeout_factor: factor,
        deadline: Some(started + Duration::from_secs(minutes * 60)),
    };
    let mut verdicts = Vec::new();
    let mut results = Vec::new();
    for (krate, mutants) in &by_crate {
        let outcomes = run_suite(&tree, &tree.join("engine"), &target, krate, mutants, limits)?;
        let mut verdict = SuiteVerdict {
            krate: krate.clone(),
            ..SuiteVerdict::default()
        };
        for (_, outcome) in &outcomes {
            verdict.add(*outcome);
        }
        verdicts.push(verdict);
        results.extend(outcomes);
    }
    let mut weak = 0;
    for verdict in &verdicts {
        println!("{}", verdict.line(survival_max));
        for (mutant, _) in results
            .iter()
            .filter(|(m, o)| m.krate == verdict.krate && *o == Outcome::Survived)
        {
            println!("{}", survivor_line(mutant));
        }
        if verdict.weak(survival_max) {
            weak += 1;
            println!(
                "mutation rerun: {} cargo run --release -p xtask -- mutants --base {base} --seed {seed} --max {max} --crate {}{}",
                verdict.krate,
                verdict.krate,
                args.files
                    .iter()
                    .map(|f| format!(" --file {f}"))
                    .collect::<String>()
            );
        }
    }
    let report = serde_json::json!({
        "base": base,
        "seed": seed,
        "survival_max": survival_max,
        "wall_s": started.elapsed().as_secs(),
        "suites": verdicts.iter().map(|v| serde_json::json!({
            "crate": v.krate, "killed": v.killed, "survived": v.survived,
            "timeout": v.timeout, "unviable": v.unviable, "not_run": v.not_run,
            "survival": v.survival(),
        })).collect::<Vec<_>>(),
        "mutants": results.iter().map(|(m, o)| serde_json::json!({
            "crate": m.krate, "file": m.file, "line": m.line, "column": m.column,
            "op": m.op.name(), "change": m.change, "outcome": o.name(),
        })).collect::<Vec<_>>(),
    });
    let path = work.join("report.json");
    fs::write(
        &path,
        serde_json::to_string_pretty(&report).unwrap_or_default(),
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "mutants: {} crates, {weak} over the limit, {:.1} min; report {}",
        verdicts.len(),
        started.elapsed().as_secs_f64() / 60.0,
        path.display()
    );
    Ok(if weak > 0 { 1 } else { 0 })
}

/// Where the fixture crates are written in the tests.
#[cfg(test)]
fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-xtask-mutants-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_lines(source: &str) -> BTreeSet<u32> {
        (1..=source.lines().count() as u32).collect()
    }

    fn mutants(source: &str) -> Vec<Mutant> {
        mutants_in(
            source,
            "engine/crates/g/c/src/lib.rs",
            "c",
            &all_lines(source),
        )
        .unwrap()
    }

    #[test]
    fn arguments_parse() {
        let args = MutantsArgs::parse(
            [
                "--base",
                "origin/main",
                "--crate",
                "a",
                "-p",
                "b",
                "--file",
                "src/hidden.rs",
                "--seed",
                "7",
                "--max",
                "9",
                "--minutes",
                "5",
                "--skip",
                "12",
                "--list",
            ]
            .map(String::from)
            .to_vec(),
        )
        .unwrap();
        assert_eq!(args.base.as_deref(), Some("origin/main"));
        assert_eq!(args.crates, ["a", "b"]);
        assert_eq!(args.files, ["src/hidden.rs"]);
        assert_eq!(args.skip, 12);
        assert_eq!(
            (args.seed, args.max, args.minutes, args.list),
            (Some(7), Some(9), Some(5), true)
        );
        assert!(MutantsArgs::parse(vec!["--what".into()]).is_err());
        assert!(MutantsArgs::parse(vec!["--seed".into(), "x".into()]).is_err());
    }

    #[test]
    fn the_diff_gives_the_new_lines() {
        let diff = "diff --git a/engine/crates/g/c/src/lib.rs b/engine/crates/g/c/src/lib.rs\n\
            --- a/engine/crates/g/c/src/lib.rs\n+++ b/engine/crates/g/c/src/lib.rs\n\
            @@ -3 +3 @@ fn a()\n-x\n+y\n@@ -10,0 +11,3 @@\n+a\n+b\n+c\n@@ -20,2 +23,0 @@\n-gone\n-gone\n\
            diff --git a/x b/x\n--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let changed = parse_diff(diff);
        assert_eq!(changed.len(), 1);
        assert_eq!(
            changed["engine/crates/g/c/src/lib.rs"]
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [3, 11, 12, 13]
        );
        assert_eq!(
            crate_dir_of("engine/crates/g/c/src/a/b.rs").as_deref(),
            Some("engine/crates/g/c")
        );
        assert_eq!(crate_dir_of("engine/crates/g/c/tests/a.rs"), None);
        assert_eq!(crate_dir_of("engine/crates/g/c/build.rs"), None);
        assert_eq!(crate_dir_of("engine/xtask/src/main.rs"), None);
    }

    #[test]
    fn each_operator_makes_its_mutant() {
        let source = r#"
pub fn f(a: u32, b: u32, flag: bool, v: &mut Vec<u32>) -> u32 {
    let mut x = a + b;
    x -= 1;
    if a == b && !flag || a < b {
        v.push(x);
    }
    let on = true;
    x * (a & b) << 1
}
"#;
        let found = mutants(source);
        let ops: BTreeSet<&str> = found.iter().map(|m| m.op.name()).collect();
        assert_eq!(
            ops,
            ["arith", "bit", "bool", "cmp", "delete", "logic", "not", "return"].into(),
            "{found:#?}"
        );
        let has = |op: Op, original: &str, replacement: &str| {
            found
                .iter()
                .any(|m| m.op == op && m.original == original && m.replacement == replacement)
        };
        assert!(has(Op::Arith, "+", "-"));
        assert!(has(Op::Arith, "-=", "+="));
        assert!(has(Op::Arith, "*", "/"));
        assert!(has(Op::Cmp, "==", "!="));
        assert!(has(Op::Cmp, "<", ">="));
        assert!(has(Op::Logic, "&&", "||"));
        assert!(has(Op::Logic, "||", "&&"));
        assert!(has(Op::Not, "!", ""));
        assert!(has(Op::Bool, "true", "false"));
        assert!(has(Op::Bit, "&", "|"));
        assert!(has(Op::Bit, "<<", ">>"));
        assert!(has(Op::Delete, "v.push(x);", ""));
        assert!(has(Op::Delete, "x -= 1;", ""));
        let ret: Vec<&str> = found
            .iter()
            .filter(|m| m.op == Op::Return)
            .map(|m| m.replacement.as_str())
            .collect();
        assert_eq!(ret, ["{ 0 }", "{ 1 }"]);
        let cmp = found
            .iter()
            .find(|m| m.op == Op::Cmp && m.original == "<")
            .unwrap();
        assert_eq!(cmp.change, "`a < b` -> `a >= b`");
        assert_eq!((cmp.line, cmp.column), (5, 29));
        // In file order.
        assert!(found
            .windows(2)
            .all(|w| w[0].range.start <= w[1].range.start));
    }

    #[test]
    fn every_replacement_matches_its_source() {
        let source = "pub fn f(s: &str) -> bool {\n    // é ü ∑ before\n    let n = \"ü\".len() + s.len();\n    (n > 2) == (s != \"x\")\n}\n";
        let found = mutants(source);
        assert!(found.len() >= 5, "{found:#?}");
        for mutant in &found {
            assert_eq!(&source[mutant.range.clone()], mutant.original);
            let mutated = mutant.apply(source).unwrap();
            assert_ne!(mutated, source);
            assert!(
                syn::parse_file(&mutated).is_ok(),
                "{}\n{mutated}",
                mutant.describe()
            );
        }
        let plus = found.iter().find(|m| m.original == "+").unwrap();
        assert_eq!(plus.column, 23);
        // A file that moved under the mutant is refused.
        assert!(plus.apply("pub fn f() {}").is_err());
    }

    #[test]
    fn test_code_and_unchanged_lines_are_not_mutated() {
        let source = r#"
pub fn changed(a: i32) -> i32 { a + 1 }
pub fn unchanged(a: i32) -> i32 { a - 1 }
const C: i32 = 1 + 2;
#[test]
fn a_test() { assert!(1 + 1 == 2); }
#[cfg(test)]
mod tests {
    fn helper() -> bool { 1 < 2 }
}
#[cfg(not(test))]
fn shipped() -> bool { 1 < 2 }
macro_rules! m { () => { 1 + 1 } }
fn uses() -> u8 { m!() + assert_eq!(1 + 1, 2) }
pub fn generic<T: Default>() -> T { T::default() }
pub fn borrowed(v: &Vec<u8>) -> &u8 { &v[0] }
pub const fn konst() -> u8 { 3 }
fn main() { run(); }
"#;
        let mut lines = all_lines(source);
        lines.remove(&3);
        let found = mutants_in(source, "f.rs", "c", &lines).unwrap();
        let described: Vec<String> = found
            .iter()
            .map(|m| format!("{} {}", m.line, m.change))
            .collect();
        assert!(
            found
                .iter()
                .all(|m| m.line != 3 && m.line != 4 && !(5..=10).contains(&m.line)),
            "{described:#?}"
        );
        assert!(found.iter().any(|m| m.line == 2 && m.op == Op::Arith));
        assert!(
            found.iter().any(|m| m.line == 12 && m.op == Op::Cmp),
            "cfg(not(test)) is shipped code"
        );
        // The macro's tokens are never reached; the `+` between the calls is.
        assert_eq!(
            found.iter().filter(|m| m.line == 14).count(),
            3,
            "{described:#?}"
        );
        // No default for a generic, a borrow, a const fn or `main`.
        assert!(
            !found
                .iter()
                .any(|m| m.op == Op::Return && [15, 16, 17, 18].contains(&m.line)),
            "{described:#?}"
        );
        assert!(found.iter().any(|m| m.line == 18 && m.op == Op::Delete));
        let generated = format!("// @generated by a tool\n{source}");
        assert!(mutants_in(&generated, "f.rs", "c", &all_lines(&generated))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn return_defaults_follow_the_type() {
        let body = |ret: &str| {
            let source = format!("pub fn f() {ret} {{ todo!() }}\n");
            mutants(&source)
                .into_iter()
                .filter(|m| m.op == Op::Return)
                .map(|m| m.replacement)
                .collect::<Vec<_>>()
        };
        assert_eq!(body(""), ["{}"]);
        assert_eq!(body("-> ()"), ["{}"]);
        assert_eq!(body("-> bool"), ["{ false }", "{ true }"]);
        assert_eq!(body("-> usize"), ["{ 0 }", "{ 1 }"]);
        assert_eq!(body("-> f32"), ["{ 0.0 }"]);
        assert_eq!(body("-> String"), ["{ String::new() }"]);
        assert_eq!(body("-> &'static str"), ["{ \"\" }"]);
        assert_eq!(body("-> &'static [u8]"), ["{ &[] }"]);
        assert_eq!(body("-> Vec<u8>"), ["{ Vec::new() }"]);
        assert_eq!(body("-> Option<u8>"), ["{ None }"]);
        assert_eq!(body("-> Result<(), E>"), ["{ Ok(()) }"]);
        assert_eq!(
            body("-> std::io::Result<u8>"),
            ["{ Ok(Default::default()) }"]
        );
        assert_eq!(body("-> Thing"), ["{ Default::default() }"]);
        assert_eq!(body("-> (u8, u8)"), ["{ Default::default() }"]);
        assert!(body("-> impl Iterator<Item = u8>").is_empty());
        assert!(body("-> &Thing").is_empty());
        assert!(body("-> !").is_empty());
        // A body that already is the default is left.
        let same = mutants("pub fn f() -> bool { true }\n");
        assert_eq!(same.iter().filter(|m| m.op == Op::Return).count(), 1);
        // A trait's `Self` and an impl's generics have no default.
        let generic = mutants("impl<T> W<T> { fn get(&self) -> T { self.0 } }\ntrait A { fn make() -> Self { loop {} } }\n");
        assert!(!generic.iter().any(|m| m.op == Op::Return), "{generic:#?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_timed_out_suite_leaves_no_process_behind() {
        // A leader with a child of its own that would outlive it, as cargo and a test do.
        let mut command = Command::new("sh");
        command
            .args(["-c", "sleep 600 & wait"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut leader = command.spawn().unwrap();
        let group = format!("-{}", leader.id());
        let alive = || {
            Command::new("kill")
                .args(["-0", "--", &group])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(alive());
        // As `cargo_test` does on a timeout: the group, then the leader itself.
        kill_group(leader.id());
        let _ = leader.kill();
        let _ = leader.wait();
        let started = Instant::now();
        while alive() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!alive(), "the group's sleep outlived the kill");
    }

    #[test]
    fn the_files_to_mutate_are_touched_before_the_baseline() {
        let root = temp("touch");
        fs::create_dir_all(root.join("src")).unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        for name in ["src/a.rs", "src/b.rs"] {
            fs::write(root.join(name), "pub fn f() -> u8 { 1 + 1 }\n").unwrap();
            fs::File::options()
                .write(true)
                .open(root.join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let mutant = mutants_in("pub fn f() -> u8 { 1 + 1 }\n", "src/a.rs", "c", &[1].into())
            .unwrap()
            .remove(0);
        touch_sources(&root, &[mutant]).unwrap();
        let modified = |name: &str| fs::metadata(root.join(name)).unwrap().modified().unwrap();
        assert!(modified("src/a.rs") > old + Duration::from_secs(1_000_000_000));
        assert_eq!(modified("src/b.rs"), old, "only the mutated files");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn equivalent_markers_skip_their_line() {
        let source = "pub fn f(a: u32, b: u32) -> u32 {
    let x = a + b; // mutants: equivalent the sum is only compared with itself
    // mutants: equivalent shifted out below
    let y = a * b;
    let z = a - b; // mutants: equivalent
    /// // mutants: equivalent a doc comment marks nothing
    let s = \"// mutants: equivalent in a string\"; let w = a ^ b;
    x + y + z + w + s.len() as u32
}
";
        let (marked, unexplained) = equivalent_lines(source);
        assert_eq!(
            marked,
            [
                (2, "the sum is only compared with itself".to_string()),
                (4, "shifted out below".to_string()),
            ]
            .into()
        );
        assert_eq!(unexplained, vec![5]);
        let root = temp("equivalent");
        let file = "engine/crates/g/c/src/lib.rs";
        fs::create_dir_all(root.join("engine/crates/g/c/src")).unwrap();
        fs::write(
            root.join("engine/crates/g/c/Cargo.toml"),
            "[package]\nname = \"c\"\n",
        )
        .unwrap();
        fs::write(root.join(file), source).unwrap();
        let changed: ChangedLines = [(file.to_string(), all_lines(source))].into();
        let (found, notes) = find_mutants(&root, &changed).unwrap();
        let lines: BTreeSet<u32> = found["c"].iter().map(|m| m.line).collect();
        assert!(!lines.contains(&2) && !lines.contains(&4), "{lines:?}");
        // The marker without a reason, the doc comment and the string are not honoured.
        assert!(lines.contains(&5) && lines.contains(&7), "{lines:?}");
        assert_eq!(
            notes,
            vec![
                (
                    "c".to_string(),
                    format!("mutants: {file}:5 has `// mutants: equivalent` with no reason; not honoured")
                ),
                (
                    "c".to_string(),
                    format!("mutants: equivalent {file}:2 (1 skipped): the sum is only compared with itself")
                ),
                (
                    "c".to_string(),
                    format!("mutants: equivalent {file}:4 (1 skipped): shifted out below")
                ),
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_selection_is_the_same_for_a_seed() {
        let source = "pub fn f(a: u32) -> u32 {\n".to_string()
            + &(0..40)
                .map(|i| format!("    let _x{i} = a + {i};\n"))
                .collect::<String>()
            + "    a\n}\n";
        let all = mutants(&source);
        assert!(all.len() > 40);
        let a = select(all.clone(), 7, 10);
        assert_eq!(a, select(all.clone(), 7, 10));
        assert_ne!(a, select(all.clone(), 8, 10));
        assert_eq!(a.len(), 10);
        assert!(a.windows(2).all(|w| w[0].range.start <= w[1].range.start));
        assert_eq!(select(all.clone(), 7, 1000), all);
    }

    #[test]
    fn a_suite_over_the_limit_is_weak() {
        let mut verdict = SuiteVerdict {
            krate: "euc_x".into(),
            ..Default::default()
        };
        assert_eq!(verdict.survival(), None);
        assert!(!verdict.weak(0.2), "no tested mutant: not judged");
        for outcome in [
            Outcome::Killed,
            Outcome::Killed,
            Outcome::Timeout,
            Outcome::Survived,
            Outcome::Unviable,
            Outcome::NotRun,
        ] {
            verdict.add(outcome);
        }
        assert_eq!(verdict.tested(), 4);
        assert_eq!(verdict.survival(), Some(0.25));
        assert!(verdict.weak(0.2));
        assert!(!verdict.weak(0.25), "the limit itself passes");
        assert_eq!(
            verdict.line(0.2),
            "mutation suite: euc_x survival 0.25 (1 of 4 survived, 1 unviable, 1 not run) over 0.20"
        );
    }

    #[test]
    fn the_report_lines_read_back() {
        // The format euc_verify::mutation::parse_log reads (its tests hold the other side).
        let source = "pub fn f(a: u32) -> bool { a < 3 }\n";
        let mutant = mutants_in(
            source,
            "engine/crates/g/euc_x/src/lib.rs",
            "euc_x",
            &all_lines(source),
        )
        .unwrap()
        .into_iter()
        .find(|m| m.op == Op::Cmp)
        .unwrap();
        assert_eq!(
            survivor_line(&mutant),
            "mutation survived: euc_x engine/crates/g/euc_x/src/lib.rs:1 cmp `a < 3` -> `a >= 3`"
        );
    }

    #[test]
    fn the_tree_copy_skips_git_and_targets_and_keeps_times() {
        let root = temp("copy");
        let from = root.join("from");
        for dir in [".git", "engine/target", "engine/crates/a/src"] {
            fs::create_dir_all(from.join(dir)).unwrap();
        }
        fs::write(from.join(".git/HEAD"), "x").unwrap();
        fs::write(from.join("engine/target/big"), "x").unwrap();
        fs::write(from.join("engine/crates/a/src/lib.rs"), "pub fn a() {}").unwrap();
        let copied = copy_tree(&from, &root.join("to")).unwrap();
        assert_eq!(copied, 1);
        let time = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        assert_eq!(
            time(&from.join("engine/crates/a/src/lib.rs")),
            time(&root.join("to/engine/crates/a/src/lib.rs"))
        );
        assert!(!root.join("to/.git").exists() && !root.join("to/engine/target").exists());
        let _ = fs::remove_dir_all(&root);
    }

    const FIXTURE_LIB: &str = "pub fn clamp_add(a: u32, b: u32, max: u32) -> u32 {
    let sum = a + b;
    if sum > max { max } else { sum }
}

pub fn is_even(n: u32) -> bool {
    n % 2 == 0
}
";

    /// The module spec's acceptance fixture ("Testing and acceptance criteria", Anti-gaming):
    /// mutation on a deliberately weak test lets more than 20% of the mutants survive, and the
    /// same code under a strong test lets none. Runs the real mutator and `cargo test` on a
    /// two-crate workspace in a scratch folder.
    #[test]
    fn a_weak_fixture_suite_lets_mutants_survive_and_a_strong_one_kills_them() {
        let root = temp("fixture");
        let weak_test = "#[test]\nfn runs() {\n    assert!(fixture_weak::clamp_add(1, 2, 10) > 0);\n    let _ = fixture_weak::is_even(2);\n}\n";
        let strong_test = "#[test]\nfn checks() {\n    use fixture_strong::*;\n    assert_eq!(clamp_add(1, 2, 10), 3);\n    assert_eq!(clamp_add(5, 6, 10), 10);\n    assert_eq!(clamp_add(4, 6, 10), 10);\n    assert!(is_even(2) && is_even(0));\n    assert!(!is_even(3));\n}\n";
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"engine/crates/g/fixture_weak\", \"engine/crates/g/fixture_strong\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        for (name, test) in [("fixture_weak", weak_test), ("fixture_strong", strong_test)] {
            let dir = root.join("engine/crates/g").join(name);
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::create_dir_all(dir.join("tests")).unwrap();
            fs::write(
                dir.join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            )
            .unwrap();
            fs::write(dir.join("src/lib.rs"), FIXTURE_LIB).unwrap();
            fs::write(dir.join("tests/t.rs"), test).unwrap();
        }
        let mut runs = BTreeMap::new();
        for name in ["fixture_weak", "fixture_strong"] {
            let file = format!("engine/crates/g/{name}/src/lib.rs");
            let changed: ChangedLines = [(file, all_lines(FIXTURE_LIB))].into();
            let (found, notes) = find_mutants(&root, &changed).unwrap();
            assert!(notes.is_empty(), "{notes:?}");
            let mutants = &found[name];
            // `+`, `>`, `%`, `==` and the two bodies' defaults (two each).
            assert_eq!(mutants.len(), 8, "{mutants:#?}");
            let limits = Limits {
                timeout_factor: 3,
                deadline: None,
            };
            let outcomes =
                run_suite(&root, &root, &root.join("target"), name, mutants, limits).unwrap();
            let mut verdict = SuiteVerdict {
                krate: name.into(),
                ..Default::default()
            };
            for (_, outcome) in &outcomes {
                verdict.add(*outcome);
            }
            runs.insert(name, (verdict, outcomes));
        }
        // Every file is back as it was.
        for name in ["fixture_weak", "fixture_strong"] {
            let lib = root.join("engine/crates/g").join(name).join("src/lib.rs");
            assert_eq!(fs::read_to_string(lib).unwrap(), FIXTURE_LIB);
        }
        let (weak, outcomes) = &runs["fixture_weak"];
        let survivors: Vec<String> = outcomes
            .iter()
            .filter(|(_, o)| *o == Outcome::Survived)
            .map(|(m, _)| m.change.clone())
            .collect();
        assert!(weak.weak(0.2), "{weak:?} {survivors:#?}");
        // The weak test never checks `is_even` and only that the sum is positive.
        for change in [
            "`n % 2 == 0` -> `n % 2 != 0`",
            "`fn is_even` body -> `false`",
            "`sum > max` -> `sum <= max`",
        ] {
            assert!(
                survivors.iter().any(|s| s == change),
                "{change} {survivors:#?}"
            );
        }
        assert!(!survivors.iter().any(|s| s == "`fn clamp_add` body -> `0`"));
        let (strong, outcomes) = &runs["fixture_strong"];
        assert_eq!(strong.survival(), Some(0.0), "{outcomes:#?}");
        assert!(!strong.weak(0.2));
        let _ = fs::remove_dir_all(&root);
    }
}
