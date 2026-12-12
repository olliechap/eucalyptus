//! The notices file every package ships: `NOTICES.txt` for people and `notices.json` for tools.
//!
//! Code rows come from `cargo metadata` for the build's target and features: every crate the
//! game links through normal dependency edges, with its version, licence expression and licence
//! text. Content rows come from the asset attribution list. A third-party crate with no licence
//! text, or a content row with no licence, fails the pack.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Digest, PackageError};

/// `NOTICES.txt`.
pub const NOTICES_TEXT_FILE: &str = "NOTICES.txt";
/// `notices.json`.
pub const NOTICES_JSON_FILE: &str = "notices.json";

/// The licence report a content cook writes beside its package (`euc_asset_pipeline`'s
/// `LICENCE_REPORT_JSON`): the content rows' default when `--content` is a cook's output.
pub const COOK_LICENCE_REPORT: &str = "licences.json";
/// The folder of a cook's output that holds the content's notices as they are: licence texts,
/// credits and the source list (`euc_asset_pipeline`'s `NOTICES_DIR`). It ships in the
/// package's content folder, and the licence texts in it are written into `NOTICES.txt`.
pub const COOK_NOTICES_DIR: &str = "notices";

/// One crate linked into the build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateNotice {
    pub name: String,
    pub version: String,
    /// SPDX expression from the crate's manifest.
    pub licence: String,
    /// A crate of this workspace rather than a third-party dependency.
    pub first_party: bool,
    pub authors: Vec<String>,
    /// Licence text; always present for third-party crates.
    pub text: Option<String>,
}

impl CrateNotice {
    pub fn text_hash(&self) -> Option<Digest> {
        self.text.as_ref().map(|text| Digest::of(text.as_bytes()))
    }
}

/// One attribution row for shipped content, from the asset database's licence report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentNotice {
    pub asset: String,
    pub licence: String,
    pub attribution: String,
}

/// A licence text that ships with the content, at its content path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentText {
    pub path: String,
    pub text: String,
}

/// Code ported into a first-party crate, whose upstream notice ships with any game that links
/// the crate (PKG-25): one entry of `engine/licence_texts/ported.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PortedNotice {
    /// The crate the code was ported into.
    pub krate: String,
    /// The notice's file name under `engine/licence_texts/`.
    pub notice: String,
    /// What was ported and why the notice ships.
    pub why: String,
    /// The notice's text: embedded at build time for the engine's list.
    #[serde(skip)]
    pub text: String,
}

/// `engine/licence_texts/ported.ron`, embedded so a pack never depends on `--licence-texts`.
const PORTED_RON: &str = include_str!("../../../../licence_texts/ported.ron");

/// Every notice file `ported.ron` names, embedded by name. A test checks the two agree.
const PORTED_TEXTS: &[(&str, &str)] = &[
    (
        "fidelityfx-fsr.txt",
        include_str!("../../../../licence_texts/fidelityfx-fsr.txt"),
    ),
    (
        "jetbrains-mono.txt",
        include_str!("../../../../licence_texts/jetbrains-mono.txt"),
    ),
];

/// The engine's list of code ported into first-party crates, with each notice's text
/// (PKG-25). An entry whose file is not embedded has an empty text, which [`Notices::new`]
/// refuses for any build that links its crate.
pub fn ported_notices() -> Vec<PortedNotice> {
    let mut list: Vec<PortedNotice> =
        ron::from_str(PORTED_RON).expect("engine/licence_texts/ported.ron parses");
    for entry in &mut list {
        entry.text = PORTED_TEXTS
            .iter()
            .find(|(name, _)| *name == entry.notice)
            .map(|(_, text)| (*text).to_string())
            .unwrap_or_default();
    }
    list
}

/// Everything the notices files say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notices {
    pub product: String,
    pub crates: Vec<CrateNotice>,
    pub content: Vec<ContentNotice>,
    /// The content's licence texts, sorted by path.
    pub content_texts: Vec<ContentText>,
    /// Notices for code ported into the first-party crates this build links (PKG-25), sorted
    /// by crate and file.
    pub ported: Vec<PortedNotice>,
}

#[derive(Serialize)]
struct JsonNotices<'a> {
    product: &'a str,
    generated_by: &'static str,
    crates: Vec<JsonCrate<'a>>,
    content: &'a [ContentNotice],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    content_texts: Vec<JsonText<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ported: Vec<JsonPorted<'a>>,
}

#[derive(Serialize)]
struct JsonPorted<'a> {
    #[serde(rename = "crate")]
    krate: &'a str,
    notice: &'a str,
    text_hash: String,
}

#[derive(Serialize)]
struct JsonText<'a> {
    path: &'a str,
    text_hash: String,
}

#[derive(Serialize)]
struct JsonCrate<'a> {
    #[serde(rename = "crate")]
    name: &'a str,
    version: &'a str,
    licence: &'a str,
    first_party: bool,
    text_hash: Option<String>,
}

impl Notices {
    /// Sorts the rows and checks them: every third-party crate has licence text, every content
    /// row has a licence and an asset name, and every linked crate with ported code carries its
    /// notice ([`ported_notices`], PKG-25).
    pub fn new(
        product: impl Into<String>,
        crates: Vec<CrateNotice>,
        content: Vec<ContentNotice>,
    ) -> Result<Self, PackageError> {
        Self::with_ported(product, crates, content, ported_notices())
    }

    /// [`Self::new`] with a given list of ported code instead of the engine's.
    pub fn with_ported(
        product: impl Into<String>,
        mut crates: Vec<CrateNotice>,
        mut content: Vec<ContentNotice>,
        ported: Vec<PortedNotice>,
    ) -> Result<Self, PackageError> {
        crates.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
        crates.dedup_by(|a, b| a.name == b.name && a.version == b.version);
        content.sort_by(|a, b| a.asset.cmp(&b.asset));
        let mut problems = Vec::new();
        for krate in &crates {
            if krate.licence.trim().is_empty() {
                problems.push(format!("{} {} has no licence", krate.name, krate.version));
            }
            let has_text = krate
                .text
                .as_ref()
                .is_some_and(|text| !text.trim().is_empty());
            if !krate.first_party && !has_text {
                problems.push(format!(
                    "{} {} ships no licence text",
                    krate.name, krate.version
                ));
            }
        }
        let mut ported: Vec<PortedNotice> = ported
            .into_iter()
            .filter(|entry| crates.iter().any(|krate| krate.name == entry.krate))
            .collect();
        ported.sort_by(|a, b| (&a.krate, &a.notice).cmp(&(&b.krate, &b.notice)));
        ported.dedup_by(|a, b| a.krate == b.krate && a.notice == b.notice);
        for entry in &ported {
            if entry.text.trim().is_empty() {
                problems.push(format!(
                    "{} links code ported from elsewhere but its notice {} is missing",
                    entry.krate, entry.notice
                ));
            }
        }
        for row in &content {
            if row.asset.trim().is_empty() {
                problems.push("a content row has no asset".into());
            } else if row.licence.trim().is_empty() {
                problems.push(format!("content {} has no licence", row.asset));
            }
        }
        if !problems.is_empty() {
            return Err(PackageError::Notices(problems.join("; ")));
        }
        Ok(Self {
            product: product.into(),
            crates,
            content,
            content_texts: Vec::new(),
            ported,
        })
    }

    /// Adds the content's licence texts ([`load_content_texts`]).
    pub fn with_content_texts(mut self, mut texts: Vec<ContentText>) -> Self {
        texts.sort_by(|a, b| a.path.cmp(&b.path));
        self.content_texts = texts;
        self
    }

    pub fn third_party(&self) -> impl Iterator<Item = &CrateNotice> {
        self.crates.iter().filter(|krate| !krate.first_party)
    }

    /// `NOTICES.txt`. Identical licence texts are written once and referred to after that.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Third-party notices for {}\n", self.product));
        out.push_str(
            "Generated by euc_package from the build's dependency graph and the content \
             attribution list. Do not edit by hand.\n",
        );
        let third: Vec<&CrateNotice> = self.third_party().collect();
        out.push_str(&format!(
            "\n== Code ({}) ==\n\n",
            count(third.len(), "crate", "crates")
        ));
        for krate in &third {
            out.push_str(&format!(
                "{} {}  {}\n",
                krate.name, krate.version, krate.licence
            ));
        }
        out.push_str(&format!(
            "\n== Content ({}) ==\n\n",
            count(self.content.len(), "asset", "assets")
        ));
        if self.content.is_empty() {
            out.push_str("No third-party content.\n");
        }
        for row in &self.content {
            out.push_str(&format!(
                "{}  {}  {}\n",
                row.asset,
                row.licence,
                one_line(&row.attribution)
            ));
        }
        let first: Vec<&CrateNotice> = self.crates.iter().filter(|k| k.first_party).collect();
        if !first.is_empty() {
            out.push_str(&format!("\n== First-party crates ({}) ==\n\n", first.len()));
            for krate in first {
                out.push_str(&format!(
                    "{} {}  {}\n",
                    krate.name, krate.version, krate.licence
                ));
            }
        }
        out.push_str("\n== Licence texts ==\n");
        let mut written: BTreeMap<Digest, String> = BTreeMap::new();
        for krate in &third {
            let (Some(text), Some(hash)) = (&krate.text, krate.text_hash()) else {
                continue;
            };
            out.push_str(&format!(
                "\n---- {} {} ({}) ----\n",
                krate.name, krate.version, krate.licence
            ));
            if !krate.authors.is_empty() {
                out.push_str(&format!(
                    "Authors: {}\n",
                    one_line(&krate.authors.join(", "))
                ));
            }
            match written.get(&hash) {
                Some(first) => out.push_str(&format!("Same licence text as {first} above.\n")),
                None => {
                    out.push('\n');
                    out.push_str(text.trim_end());
                    out.push('\n');
                    written.insert(hash, format!("{} {}", krate.name, krate.version));
                }
            }
        }
        if !self.ported.is_empty() {
            out.push_str("\n== Code ported into first-party crates ==\n");
            for entry in &self.ported {
                out.push_str(&format!("\n---- {} ({}) ----\n", entry.krate, entry.notice));
                out.push_str(&format!("{}\n\n", one_line(&entry.why)));
                out.push_str(entry.text.trim_end());
                out.push('\n');
            }
        }
        if !self.content_texts.is_empty() {
            out.push_str("\n== Content licence texts ==\n\n");
            out.push_str(
                "These ship with the content, in its notices folder with its credits and \
                 source list.\n",
            );
            for text in &self.content_texts {
                out.push_str(&format!("\n---- {} ----\n", text.path));
                let hash = Digest::of(text.text.as_bytes());
                match written.get(&hash) {
                    Some(first) => out.push_str(&format!("Same licence text as {first} above.\n")),
                    None => {
                        out.push('\n');
                        out.push_str(text.text.trim_end());
                        out.push('\n');
                        written.insert(hash, text.path.clone());
                    }
                }
            }
        }
        out
    }

    /// `notices.json`: `{crate, version, licence, text_hash}` and
    /// `{asset, licence, attribution}` rows.
    pub fn to_json(&self) -> Result<String, PackageError> {
        let doc = JsonNotices {
            product: &self.product,
            generated_by: "euc_package",
            crates: self
                .crates
                .iter()
                .map(|krate| JsonCrate {
                    name: &krate.name,
                    version: &krate.version,
                    licence: &krate.licence,
                    first_party: krate.first_party,
                    text_hash: krate.text_hash().map(|hash| hash.to_hex()),
                })
                .collect(),
            content: &self.content,
            content_texts: self
                .content_texts
                .iter()
                .map(|text| JsonText {
                    path: &text.path,
                    text_hash: Digest::of(text.text.as_bytes()).to_hex(),
                })
                .collect(),
            ported: self
                .ported
                .iter()
                .map(|entry| JsonPorted {
                    krate: &entry.krate,
                    notice: &entry.notice,
                    text_hash: Digest::of(entry.text.as_bytes()).to_hex(),
                })
                .collect(),
        };
        let mut text = serde_json::to_string_pretty(&doc)
            .map_err(|err| PackageError::format(NOTICES_JSON_FILE, err))?;
        text.push('\n');
        Ok(text)
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The crates `root_package` links, from `cargo metadata --format-version 1` output. Only
/// normal dependency edges count: build scripts and dev-dependencies are not linked, and
/// neither are proc-macro crates or what only they depend on. Crates
/// with no source are first-party. Licence texts come from `licence_texts/<name>-<version>.txt`
/// or `licence_texts/<name>.txt` when present, else the crate's `license-file`, else every
/// `LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*`, `NOTICE*` and `UNLICENSE*` file beside
/// its `Cargo.toml`, else, when the crate ships none, the standard text of each licence its
/// manifest names, with its authors as the copyright line ([`STANDARD_TEXTS`]).
pub fn crates_from_metadata(
    metadata_json: &str,
    root_package: &str,
    licence_texts: Option<&Path>,
) -> Result<Vec<CrateNotice>, PackageError> {
    let meta: Metadata = serde_json::from_str(metadata_json)
        .map_err(|err| PackageError::format("cargo metadata", err))?;
    let members: BTreeSet<&str> = meta.workspace_members.iter().map(String::as_str).collect();
    let root = meta
        .packages
        .iter()
        .find(|package| package.name == root_package && members.contains(package.id.as_str()))
        .ok_or_else(|| {
            PackageError::Invalid(format!("{root_package} is not a package of this workspace"))
        })?;
    let resolve = meta.resolve.as_ref().ok_or_else(|| {
        PackageError::format(
            "cargo metadata",
            "no dependency graph (run without --no-deps)",
        )
    })?;
    let nodes: BTreeMap<&str, &Node> = resolve
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let packages: BTreeMap<&str, &Package> = meta
        .packages
        .iter()
        .map(|package| (package.id.as_str(), package))
        .collect();
    let mut linked = BTreeSet::new();
    let mut queue = VecDeque::from([root.id.as_str()]);
    while let Some(id) = queue.pop_front() {
        if packages
            .get(id)
            .is_some_and(|package| package.is_proc_macro() && package.id != root.id)
        {
            continue;
        }
        if !linked.insert(id) {
            continue;
        }
        let Some(node) = nodes.get(id) else {
            continue;
        };
        for dep in &node.deps {
            let normal =
                dep.dep_kinds.is_empty() || dep.dep_kinds.iter().any(|kind| kind.kind.is_none());
            if normal {
                queue.push_back(dep.pkg.as_str());
            }
        }
    }
    let mut out = Vec::new();
    for id in linked {
        let package = packages.get(id).ok_or_else(|| {
            PackageError::format("cargo metadata", format!("package {id} is not listed"))
        })?;
        let first_party = package.source.is_none();
        let licence = package.license.clone().unwrap_or_else(|| {
            if package.license_file.is_some() {
                "see licence text".into()
            } else {
                String::new()
            }
        });
        let text = if first_party {
            None
        } else {
            licence_text(package, licence_texts, meta.workspace_root.as_deref())?
                .or_else(|| standard_text(package))
        };
        out.push(CrateNotice {
            name: package.name.clone(),
            version: package.version.clone(),
            licence,
            first_party,
            authors: package.authors.clone(),
            text,
        });
    }
    Ok(out)
}

/// True for a licence text by its file name: `LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*`,
/// `NOTICE*`, `UNLICENSE*` or `OFL*`.
pub fn is_licence_text(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "license",
        "licence",
        "copying",
        "copyright",
        "notice",
        "unlicense",
        "ofl",
    ]
    .iter()
    .any(|start| lower.starts_with(start))
}

/// The licence texts under a cook's notices folder ([`COOK_NOTICES_DIR`]), at their content
/// paths, sorted. Credits and the source list beside them ship as files and are not texts.
pub fn load_content_texts(dir: &Path) -> Result<Vec<ContentText>, PackageError> {
    let mut texts = Vec::new();
    for rel in crate::verify::files_under(dir)? {
        let name = rel.rsplit('/').next().unwrap_or(&rel);
        if !is_licence_text(name) {
            continue;
        }
        let path = dir.join(&rel);
        let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
        let text = String::from_utf8(bytes)
            .map_err(|err| PackageError::format(path.display().to_string(), err.utf8_error()))?;
        texts.push(ContentText { path: rel, text });
    }
    texts.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(texts)
}

/// Content attribution rows from a RON or JSON list of `{asset, licence, attribution}`.
pub fn load_content_licences(path: &Path) -> Result<Vec<ContentNotice>, PackageError> {
    let text = std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))?;
    let what = path.display().to_string();
    if path.extension().is_some_and(|ext| ext == "json") {
        serde_json::from_str(&text).map_err(|err| PackageError::format(what, err))
    } else {
        ron::from_str(&text).map_err(|err| PackageError::format(what, err))
    }
}

/// Runs `cargo metadata` for the workspace at `engine_root`, filtered to `triple` and with
/// `features` (`crate/feature` form) enabled.
pub fn cargo_metadata(
    engine_root: &Path,
    triple: Option<&str>,
    features: &[String],
) -> Result<String, PackageError> {
    let mut args: Vec<String> = vec!["metadata".into(), "--format-version".into(), "1".into()];
    args.push("--manifest-path".into());
    args.push(engine_root.join("Cargo.toml").display().to_string());
    if let Some(triple) = triple {
        args.push("--filter-platform".into());
        args.push(triple.into());
    }
    if !features.is_empty() {
        args.push("--features".into());
        args.push(features.join(","));
    }
    let output = crate::tool::run(&crate::tool::cargo(), &args, Some(engine_root))?;
    String::from_utf8(output.stdout).map_err(|err| PackageError::format("cargo metadata", err))
}

/// The largest licence text read from a dependency's folder: 1 MiB.
const MAX_LICENCE_TEXT_BYTES: u64 = 1 << 20;

/// Refuses a dependency's licence file whose real path leaves the crate's own folder (PKG-22):
/// a manifest's `license-file`, or a link beside it, cannot make the pack read an arbitrary
/// file into `NOTICES.txt`. A registry or git crate (one with a `source`) is held to its own
/// folder, where all its files are; only a path crate (no `source`) may also use the workspace,
/// for the usual `license-file = "../../LICENSE"`. Path crates are first-party today and their
/// texts are not read, so in practice every text read is from the crate's own folder.
fn contained_licence(
    package: &Package,
    crate_dir: &Path,
    workspace: Option<&Path>,
    path: &Path,
) -> Result<(), PackageError> {
    let real = path
        .canonicalize()
        .map_err(|err| PackageError::io(path, err))?;
    let inside = |root: &Path| root.canonicalize().is_ok_and(|root| real.starts_with(root));
    let path_crate = package.source.is_none();
    if inside(crate_dir) || (path_crate && workspace.is_some_and(inside)) {
        return Ok(());
    }
    Err(PackageError::Invalid(format!(
        "{} {}'s licence file {} is outside the crate{}; put its text in \
         licence_texts/{}-{}.txt instead",
        package.name,
        package.version,
        path.display(),
        if path_crate { " and the workspace" } else { "" },
        package.name,
        package.version
    )))
}

fn licence_text(
    package: &Package,
    overrides: Option<&Path>,
    workspace: Option<&Path>,
) -> Result<Option<String>, PackageError> {
    if let Some(dir) = overrides {
        for name in [
            format!("{}-{}.txt", package.name, package.version),
            format!("{}.txt", package.name),
        ] {
            let path = dir.join(name);
            if path.is_file() {
                return read_text(&path).map(Some);
            }
        }
    }
    let Some(dir) = Path::new(&package.manifest_path).parent() else {
        return Ok(None);
    };
    if let Some(file) = &package.license_file {
        let path = dir.join(file);
        if path.is_file() {
            contained_licence(package, dir, workspace, &path)?;
            return read_text(&path).map(Some);
        }
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(None);
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && is_licence_name(path))
        .collect();
    files.sort();
    let mut parts = Vec::new();
    for path in files {
        contained_licence(package, dir, workspace, &path)?;
        let text = read_text(&path)?;
        if !text.trim().is_empty() {
            parts.push(text.trim_end().to_string());
        }
    }
    Ok((!parts.is_empty()).then(|| parts.join("\n\n") + "\n"))
}

/// Standard licence texts, without a copyright line, for crates that publish no licence file.
pub const STANDARD_TEXTS: &[(&str, &str)] = &[
    ("Apache-2.0", include_str!("../licences/Apache-2.0.txt")),
    ("BSD-3-Clause", include_str!("../licences/BSD-3-Clause.txt")),
    ("MIT", include_str!("../licences/MIT.txt")),
    ("OFL-1.1", include_str!("../licences/OFL-1.1.txt")),
    (
        "Ubuntu-font-1.0",
        include_str!("../licences/Ubuntu-font-1.0.txt"),
    ),
    ("Zlib", include_str!("../licences/Zlib.txt")),
];

/// The standard texts a crate's SPDX expression needs, or `None` when it names a licence this
/// crate does not hold (an exception, a custom licence). Of an `OR`, the first choice whose
/// texts are all held is taken; an `AND` needs every part.
fn standard_text(package: &Package) -> Option<String> {
    let expression = package.license.as_deref()?;
    let spaced = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut pos = 0;
    let mut ids = spdx_or(&tokens, &mut pos)?;
    if pos != tokens.len() {
        return None;
    }
    ids.dedup();
    let texts: Vec<String> = ids
        .iter()
        .map(|id| {
            let (_, text) = STANDARD_TEXTS.iter().find(|(known, _)| known == id)?;
            Some(format!(
                "== {id} ==\n\n{}",
                text.trim_end().replace("\r\n", "\n")
            ))
        })
        .collect::<Option<_>>()?;
    let holders = if package.authors.is_empty() {
        format!("the {} authors", package.name)
    } else {
        package.authors.join(", ")
    };
    Some(format!(
        "{} {} publishes no licence file. Its manifest declares {expression}; the standard \
         text of each licence that applies follows.\n\nCopyright (c) {holders}\n\n{}\n",
        package.name,
        package.version,
        texts.join("\n\n")
    ))
}

/// `a OR b OR ...`: the ids of the first alternative whose texts are all held.
fn spdx_or<'a>(tokens: &[&'a str], pos: &mut usize) -> Option<Vec<&'a str>> {
    let mut chosen = None;
    loop {
        let alternative = spdx_and(tokens, pos);
        if chosen.is_none() {
            chosen = alternative;
        }
        if tokens.get(*pos) == Some(&"OR") {
            *pos += 1;
        } else {
            return chosen;
        }
    }
}

/// `a AND b AND ...`: every part's ids, or `None` if any part is not held. Always consumes
/// the whole term so the caller can carry on after it.
fn spdx_and<'a>(tokens: &[&'a str], pos: &mut usize) -> Option<Vec<&'a str>> {
    let mut ids = Some(Vec::new());
    loop {
        let part = match tokens.get(*pos) {
            Some(&"(") => {
                *pos += 1;
                let inner = spdx_or(tokens, pos);
                if tokens.get(*pos) == Some(&")") {
                    *pos += 1;
                }
                inner
            }
            Some(&id) if id != ")" && id != "AND" && id != "OR" => {
                *pos += 1;
                let id = id.trim_end_matches('+');
                if tokens.get(*pos) == Some(&"WITH") {
                    *pos += 2;
                    None
                } else {
                    STANDARD_TEXTS
                        .iter()
                        .any(|(known, _)| *known == id)
                        .then(|| vec![id])
                }
            }
            _ => None,
        };
        ids = match (ids, part) {
            (Some(mut ids), Some(part)) => {
                ids.extend(part);
                Some(ids)
            }
            _ => None,
        };
        if tokens.get(*pos) == Some(&"AND") {
            *pos += 1;
        } else {
            return ids;
        }
    }
}

fn is_licence_name(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default();
    [
        "LICENSE",
        "LICENCE",
        "COPYING",
        "COPYRIGHT",
        "NOTICE",
        "UNLICENSE",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Licence text with `\r\n` normalised, so the same crate gives the same bytes on every host.
fn read_text(path: &Path) -> Result<String, PackageError> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|err| PackageError::io(path, err))?;
    let mut bytes = Vec::new();
    file.take(MAX_LICENCE_TEXT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| PackageError::io(path, err))?;
    if bytes.len() as u64 > MAX_LICENCE_TEXT_BYTES {
        return Err(PackageError::Invalid(format!(
            "{} is larger than {MAX_LICENCE_TEXT_BYTES} bytes, too large for a licence text",
            path.display()
        )));
    }
    Ok(String::from_utf8_lossy(&bytes).replace("\r\n", "\n"))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
    #[serde(default)]
    workspace_root: Option<PathBuf>,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    id: String,
    license: Option<String>,
    license_file: Option<String>,
    manifest_path: String,
    source: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    targets: Vec<Target>,
}

impl Package {
    /// A proc-macro crate runs inside the compiler and is not linked into the game.
    fn is_proc_macro(&self) -> bool {
        self.targets
            .iter()
            .any(|target| target.kind.iter().any(|kind| kind == "proc-macro"))
    }
}

#[derive(Deserialize)]
struct Target {
    #[serde(default)]
    kind: Vec<String>,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    #[serde(default)]
    deps: Vec<NodeDep>,
}

#[derive(Deserialize)]
struct NodeDep {
    pkg: String,
    #[serde(default)]
    dep_kinds: Vec<DepKind>,
}

#[derive(Deserialize)]
struct DepKind {
    kind: Option<String>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fixture workspace: `game` links `alpha` (MIT and Apache texts) and `beta` (a
    /// `license-file`), builds with `builder` and tests with `tester`, neither of which ships.
    /// `alpha` uses the proc-macro `derive`, which pulls in `parser`; neither is linked.
    pub(crate) fn fixture(dir: &Path, beta_has_text: bool) -> String {
        let pkg = |name: &str, files: &[(&str, &str)]| {
            let root = dir.join(name);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("Cargo.toml"), "").unwrap();
            for (file, text) in files {
                std::fs::write(root.join(file), text).unwrap();
            }
            root.join("Cargo.toml").display().to_string()
        };
        let game = pkg("game", &[]);
        let alpha = pkg(
            "alpha",
            &[
                ("LICENSE-MIT", "MIT text\r\nCopyright Alpha\r\n"),
                ("LICENSE-APACHE", "Apache text\n"),
                ("README.md", "not a licence"),
            ],
        );
        let beta = if beta_has_text {
            pkg("beta", &[("COPYING.txt", "Beta licence\n")])
        } else {
            pkg("beta", &[])
        };
        let builder = pkg("builder", &[]);
        let tester = pkg("tester", &[]);
        let registry = "\"registry+https://github.com/rust-lang/crates.io-index\"";
        let json = format!(
            r#"{{
  "packages": [
    {{"name": "game", "version": "0.1.0", "id": "game-id", "license": "MIT", "license_file": null,
      "manifest_path": {game:?}, "source": null, "authors": []}},
    {{"name": "alpha", "version": "1.2.0", "id": "alpha-id", "license": "MIT OR Apache-2.0",
      "license_file": null, "manifest_path": {alpha:?}, "source": {registry}, "authors": ["Alpha Dev <a@example.com>"]}},
    {{"name": "beta", "version": "0.3.1", "id": "beta-id", "license": null,
      "license_file": "COPYING.txt", "manifest_path": {beta:?}, "source": {registry}}},
    {{"name": "builder", "version": "2.0.0", "id": "builder-id", "license": null, "license_file": null,
      "manifest_path": {builder:?}, "source": {registry}}},
    {{"name": "tester", "version": "1.0.0", "id": "tester-id", "license": null, "license_file": null,
      "manifest_path": {tester:?}, "source": {registry}}},
    {{"name": "derive", "version": "1.0.0", "id": "derive-id", "license": null, "license_file": null,
      "manifest_path": {tester:?}, "source": {registry}, "targets": [{{"kind": ["proc-macro"]}}]}},
    {{"name": "parser", "version": "1.0.0", "id": "parser-id", "license": null, "license_file": null,
      "manifest_path": {tester:?}, "source": {registry}, "targets": [{{"kind": ["lib"]}}]}}
  ],
  "workspace_members": ["game-id"],
  "resolve": {{"nodes": [
    {{"id": "game-id", "deps": [
      {{"pkg": "alpha-id", "dep_kinds": [{{"kind": null, "target": null}}]}},
      {{"pkg": "builder-id", "dep_kinds": [{{"kind": "build", "target": null}}]}},
      {{"pkg": "tester-id", "dep_kinds": [{{"kind": "dev", "target": null}}]}}
    ]}},
    {{"id": "alpha-id", "deps": [
      {{"pkg": "beta-id", "dep_kinds": [{{"kind": null, "target": null}}]}},
      {{"pkg": "derive-id", "dep_kinds": [{{"kind": null, "target": null}}]}}
    ]}},
    {{"id": "derive-id", "deps": [{{"pkg": "parser-id", "dep_kinds": [{{"kind": null, "target": null}}]}}]}},
    {{"id": "parser-id", "deps": []}},
    {{"id": "beta-id", "deps": []}},
    {{"id": "builder-id", "deps": []}},
    {{"id": "tester-id", "deps": []}}
  ]}}
}}"#
        );
        json
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-package-notices-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn notices_list_linked_crates_with_texts_and_content() {
        let dir = temp_dir("ok");
        let crates = crates_from_metadata(&fixture(&dir, true), "game", None).unwrap();
        let names: Vec<&str> = crates.iter().map(|k| k.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta", "game"]);
        let content = vec![ContentNotice {
            asset: "meshes/box.gltf".into(),
            licence: "CC0-1.0".into(),
            attribution: "Engine sample box".into(),
        }];
        let notices = Notices::new("game", crates.clone(), content.clone()).unwrap();
        let text = notices.to_text();
        assert!(text.contains("alpha 1.2.0  MIT OR Apache-2.0\n"));
        assert!(text.contains("beta 0.3.1  see licence text\n"));
        assert!(text.contains("Apache text\n\nMIT text\nCopyright Alpha\n"));
        assert!(text.contains("Beta licence"));
        assert!(text.contains("meshes/box.gltf  CC0-1.0  Engine sample box"));
        assert!(text.contains("== First-party crates (1) ==\n\ngame 0.1.0  MIT"));
        assert!(!text.contains("builder") && !text.contains("tester") && !text.contains('\r'));
        let json = notices.to_json().unwrap();
        assert!(json.contains("\"crate\": \"alpha\""));
        assert!(json.contains("\"asset\": \"meshes/box.gltf\""));
        let alpha_hash = crates[0].text_hash().unwrap().to_hex();
        assert!(json.contains(&alpha_hash));
        // Same inputs, same bytes, whatever order the rows came in.
        let mut reversed = crates;
        reversed.reverse();
        let again = Notices::new("game", reversed, content).unwrap();
        assert_eq!(again.to_text(), text);
        assert_eq!(again.to_json().unwrap(), json);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_licence_file_outside_the_crate_and_workspace_is_refused() {
        let dir = temp_dir("escape");
        let secret = dir.join("secret.txt");
        std::fs::write(&secret, "not a licence\n").unwrap();
        let fixture = fixture(&dir, true);
        // beta's manifest names a licence file that climbs out of its folder.
        let climbing = fixture.replace(
            r#""license_file": "COPYING.txt""#,
            r#""license_file": "../secret.txt""#,
        );
        assert_ne!(climbing, fixture);
        let err = crates_from_metadata(&climbing, "game", None).unwrap_err();
        assert!(err.to_string().contains("outside the crate"), "{err}");
        // beta is a registry crate: inside the workspace is still outside its own folder.
        let with_root = climbing.replace(
            r#""workspace_members""#,
            &format!(
                r#""workspace_root": {:?}, "workspace_members""#,
                dir.display().to_string()
            ),
        );
        let err = crates_from_metadata(&with_root, "game", None).unwrap_err();
        assert!(err.to_string().contains("outside the crate;"), "{err}");
        // A path crate (no source) may name a licence file in the workspace.
        let path_crate = |source: Option<&str>| Package {
            name: "local".into(),
            version: "0.1.0".into(),
            id: "local".into(),
            license: None,
            license_file: Some("../secret.txt".into()),
            manifest_path: dir.join("alpha/Cargo.toml").display().to_string(),
            source: source.map(str::to_string),
            authors: Vec::new(),
            targets: Vec::new(),
        };
        let crate_dir = dir.join("alpha");
        contained_licence(&path_crate(None), &crate_dir, Some(&dir), &secret).unwrap();
        assert!(contained_licence(
            &path_crate(Some(
                "registry+https://github.com/rust-lang/crates.io-index"
            )),
            &crate_dir,
            Some(&dir),
            &secret
        )
        .is_err());
        assert!(contained_licence(&path_crate(None), &crate_dir, None, &secret).is_err());
        #[cfg(unix)]
        {
            // A LICENSE link beside a crate's manifest that points out of it is refused too.
            let alpha = dir.join("alpha");
            std::fs::remove_file(alpha.join("LICENSE-MIT")).unwrap();
            std::os::unix::fs::symlink(&secret, alpha.join("LICENSE-MIT")).unwrap();
            let err = crates_from_metadata(&fixture, "game", None).unwrap_err();
            assert!(
                err.to_string().contains("alpha 1.2.0's licence file"),
                "{err}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_licence_text_or_content_licence_fails_the_pack() {
        let dir = temp_dir("missing");
        let crates = crates_from_metadata(&fixture(&dir, false), "game", None).unwrap();
        let err = Notices::new("game", crates.clone(), Vec::new()).unwrap_err();
        assert!(
            err.to_string().contains("beta 0.3.1 ships no licence text"),
            "{err}"
        );

        let overrides = dir.join("licences");
        std::fs::create_dir_all(&overrides).unwrap();
        std::fs::write(overrides.join("beta-0.3.1.txt"), "Beta, supplied by hand\n").unwrap();
        let fixed = crates_from_metadata(&fixture(&dir, false), "game", Some(&overrides)).unwrap();
        Notices::new("game", fixed.clone(), Vec::new()).unwrap();

        let unlicensed = vec![ContentNotice {
            asset: "sounds/wind.wav".into(),
            licence: " ".into(),
            attribution: "Generated".into(),
        }];
        let err = Notices::new("game", fixed, unlicensed).unwrap_err();
        assert!(err
            .to_string()
            .contains("content sounds/wind.wav has no licence"));
        assert!(crates_from_metadata(&fixture(&dir, true), "alpha", None).is_err());
        assert!(crates_from_metadata("{}", "game", None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_licence_texts_from_a_cook_are_written_once_each() {
        let dir = temp_dir("content-texts");
        let notices_dir = dir.join(COOK_NOTICES_DIR);
        for (rel, text) in [
            ("fonts/OFL.txt", "SIL Open Font License 1.1\n"),
            ("meshes/LICENSE_Kit.txt", "CC0 1.0\n"),
            ("sounds/LICENSE_Kit.txt", "CC0 1.0\n"),
            ("CREDITS.md", "# Credits\n"),
            ("assets.json", "{}\n"),
        ] {
            let path = notices_dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let texts = load_content_texts(&notices_dir).unwrap();
        let paths: Vec<&str> = texts.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "fonts/OFL.txt",
                "meshes/LICENSE_Kit.txt",
                "sounds/LICENSE_Kit.txt"
            ]
        );
        let notices = Notices::new("game", Vec::new(), Vec::new())
            .unwrap()
            .with_content_texts(texts);
        let text = notices.to_text();
        assert!(text.contains("== Content licence texts =="), "{text}");
        assert!(text.contains("---- fonts/OFL.txt ----\n\nSIL Open Font License 1.1\n"));
        assert!(text.contains(
            "---- sounds/LICENSE_Kit.txt ----\nSame licence text as meshes/LICENSE_Kit.txt above."
        ));
        assert!(!text.contains("# Credits"));
        let json = notices.to_json().unwrap();
        assert!(json.contains("\"path\": \"fonts/OFL.txt\""), "{json}");
        // Without texts, the JSON keeps its old shape.
        let plain = Notices::new("game", Vec::new(), Vec::new()).unwrap();
        assert!(!plain.to_json().unwrap().contains("content_texts"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crate_with_no_licence_file_gets_the_standard_texts_of_its_licences() {
        let dir = temp_dir("standard");
        let json = fixture(&dir, false).replace(
            r#""license": null,
      "license_file": "COPYING.txt""#,
            r#""license": "MIT OR Apache-2.0", "authors": ["Beta Dev"],
      "license_file": null"#,
        );
        let crates = crates_from_metadata(&json, "game", None).unwrap();
        let beta = crates.iter().find(|c| c.name == "beta").unwrap();
        let text = beta.text.as_deref().unwrap();
        assert!(
            text.starts_with("beta 0.3.1 publishes no licence file."),
            "{text}"
        );
        assert!(text.contains("Copyright (c) Beta Dev\n"));
        assert!(text.contains("== MIT ==") && text.contains("Permission is hereby granted"));
        assert!(
            !text.contains("== Apache-2.0 =="),
            "the first held choice of an OR"
        );
        Notices::new("game", crates, Vec::new()).unwrap();

        let mixed = json.replace(
            "MIT OR Apache-2.0\", \"authors\": [\"Beta Dev\"]",
            "(MIT OR Apache-2.0) AND OFL-1.1\", \"authors\": [\"Beta Dev\"]",
        );
        let crates = crates_from_metadata(&mixed, "game", None).unwrap();
        let text = crates
            .iter()
            .find(|c| c.name == "beta")
            .unwrap()
            .text
            .clone()
            .unwrap();
        assert!(text.contains("== MIT ==") && text.contains("== OFL-1.1 =="));
        assert!(
            !text.contains("== Apache-2.0 =="),
            "one choice of an OR is enough"
        );
        let either = json.replace(
            "MIT OR Apache-2.0\", \"authors\": [\"Beta Dev\"]",
            "Unlicense OR MIT\", \"authors\": [\"Beta Dev\"]",
        );
        let crates = crates_from_metadata(&either, "game", None).unwrap();
        let text = crates
            .iter()
            .find(|c| c.name == "beta")
            .unwrap()
            .text
            .clone()
            .unwrap();
        assert!(text.contains("== MIT ==") && !text.contains("Unlicense =="));

        let custom = json.replace(
            "MIT OR Apache-2.0\", \"authors\": [\"Beta Dev\"]",
            "LicenseRef-Beta\", \"authors\": [\"Beta Dev\"]",
        );
        let crates = crates_from_metadata(&custom, "game", None).unwrap();
        assert!(Notices::new("game", crates, Vec::new()).is_err());
        let exception = json.replace(
            "MIT OR Apache-2.0\", \"authors\": [\"Beta Dev\"]",
            "Apache-2.0 WITH LLVM-exception\", \"authors\": [\"Beta Dev\"]",
        );
        let crates = crates_from_metadata(&exception, "game", None).unwrap();
        assert!(Notices::new("game", crates, Vec::new()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_licences_read_from_ron_and_json() {
        let dir = temp_dir("content");
        let ron_path = dir.join("content.ron");
        std::fs::write(
            &ron_path,
            "[(asset: \"a.png\", licence: \"CC-BY-4.0\", attribution: \"Someone\")]",
        )
        .unwrap();
        let json_path = dir.join("content.json");
        std::fs::write(
            &json_path,
            r#"[{"asset": "a.png", "licence": "CC-BY-4.0", "attribution": "Someone"}]"#,
        )
        .unwrap();
        assert_eq!(
            load_content_licences(&ron_path).unwrap(),
            load_content_licences(&json_path).unwrap()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn first_party(name: &str) -> CrateNotice {
        CrateNotice {
            name: name.into(),
            version: "0.1.0".into(),
            licence: "MIT OR Apache-2.0".into(),
            first_party: true,
            authors: Vec::new(),
            text: None,
        }
    }

    #[test]
    fn a_package_linking_euc_post_carries_the_fsr_notice() {
        // PKG-25: the engine's list, as every pack reads it.
        let notices = Notices::new("game", vec![first_party("euc_post")], Vec::new()).unwrap();
        assert_eq!(notices.ported.len(), 1);
        let text = notices.to_text();
        assert!(
            text.contains("== Code ported into first-party crates =="),
            "{text}"
        );
        assert!(
            text.contains("---- euc_post (fidelityfx-fsr.txt) ----"),
            "{text}"
        );
        assert!(
            text.contains("AMD FidelityFX Super Resolution 1"),
            "the notice's text is written: {text}"
        );
        let json = notices.to_json().unwrap();
        assert!(
            json.contains("\"notice\": \"fidelityfx-fsr.txt\""),
            "{json}"
        );

        // A build that does not link the crate carries no ported notice.
        let other = Notices::new("game", vec![first_party("euc_ecs")], Vec::new()).unwrap();
        assert!(other.ported.is_empty());
        assert!(!other.to_text().contains("Code ported"));
        assert!(!other.to_json().unwrap().contains("ported"));
    }

    #[test]
    fn a_package_linking_euc_ui_carries_the_mono_font_licence() {
        // UI-21: the monospace font's OFL-1.1 text ships with any build that links euc_ui.
        let notices = Notices::new("game", vec![first_party("euc_ui")], Vec::new()).unwrap();
        assert_eq!(notices.ported.len(), 1);
        let text = notices.to_text();
        assert!(
            text.contains("---- euc_ui (jetbrains-mono.txt) ----"),
            "{text}"
        );
        assert!(text.contains("Copyright 2020 The JetBrains Mono Project Authors"));
        assert!(text.contains("SIL OPEN FONT LICENSE Version 1.1"));
    }

    #[test]
    fn a_package_linking_ported_code_without_its_notice_is_refused() {
        let mut list = ported_notices();
        for entry in &mut list {
            entry.text.clear();
        }
        let err = Notices::with_ported(
            "game",
            vec![first_party("euc_post")],
            Vec::new(),
            list.clone(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("euc_post links code ported from elsewhere but its notice fidelityfx-fsr.txt is missing"),
            "{err}"
        );
        // Not linked, not needed.
        Notices::with_ported("game", vec![first_party("euc_ecs")], Vec::new(), list).unwrap();
    }

    #[test]
    fn every_licence_text_is_an_override_or_a_ported_notice() {
        // PKG-25: every file under engine/licence_texts/ is a third-party crate's override
        // (`<crate>.txt` or `<crate>-<version>.txt`, for a crate in Cargo.lock) or a notice
        // ported.ron names, and every notice ported.ron names is embedded.
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let lock = std::fs::read_to_string(engine.join("Cargo.lock")).unwrap();
        let locked: BTreeSet<(String, String)> = {
            let mut out = BTreeSet::new();
            let mut name = None;
            for line in lock.lines() {
                if let Some(rest) = line.strip_prefix("name = ") {
                    name = Some(rest.trim_matches('"').to_string());
                } else if let (Some(rest), Some(n)) = (line.strip_prefix("version = "), &name) {
                    out.insert((n.clone(), rest.trim_matches('"').to_string()));
                    name = None;
                }
            }
            out
        };
        let ported = ported_notices();
        for entry in &ported {
            assert!(
                !entry.text.trim().is_empty(),
                "ported.ron names {} for {}, but it is not embedded in PORTED_TEXTS",
                entry.notice,
                entry.krate
            );
        }
        for (name, _) in PORTED_TEXTS {
            assert!(
                ported.iter().any(|entry| entry.notice == *name),
                "PORTED_TEXTS embeds {name}, which ported.ron does not name"
            );
        }
        let mut stray = Vec::new();
        for entry in std::fs::read_dir(engine.join("licence_texts")).unwrap() {
            let file = entry.unwrap().file_name().to_string_lossy().into_owned();
            if file == "ported.ron" || ported.iter().any(|entry| entry.notice == file) {
                continue;
            }
            let Some(stem) = file.strip_suffix(".txt") else {
                stray.push(file);
                continue;
            };
            let overrides = locked
                .iter()
                .any(|(name, version)| stem == name || stem == format!("{name}-{version}"));
            if !overrides {
                stray.push(file);
            }
        }
        assert!(
            stray.is_empty(),
            "engine/licence_texts/ holds files that are neither a locked crate's licence \
             override nor on ported.ron: {stray:?}"
        );
    }
}
