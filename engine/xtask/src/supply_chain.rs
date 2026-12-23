//! `xtask check-supply-chain` (BUILD-48): every third-party crate version in `Cargo.lock` is
//! recorded in the cargo-vet store, `engine/supply-chain/`, in a form `reviews/build48-ruling.md`
//! allows. It reads the store itself, so it runs where cargo-vet is not installed.
//!
//! It reads records, not identities: it cannot tell that a person wrote an audit. The protected
//! area on the store and the pull request's review cover that.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use toml_edit::{DocumentMut, Item, TableLike};

/// The BLAKE3 hash of `supply-chain/baseline.txt`. The baseline is what `cargo vet init` let in
/// unaudited and never changes after BUILD-48 merges, so neither does this: a new version is
/// recorded in the store in one of the other forms instead.
pub const BASELINE_HASH: &str = "4ca2e604e4a6b17ab8d2b031d29df1368dae35c23ff22884acc3da9f4eafcbde";

const STORE: &str = "supply-chain";
const DEPLOY: &str = "safe-to-deploy";
const RUN: &str = "safe-to-run";

/// Crates whose every version change needs a person's review (`reviews/tran48-ruling.md`), so
/// none is a `patch:` exemption.
const CRYPTO: [&str; 3] = ["ml-kem", "module-lattice", "keccak"];

const NEW_CRATE: &str = "new crate: needs a delegated ruling or a person's audit (BUILD-D6)";

/// What a passing store holds.
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub locked: usize,
    pub baseline: usize,
    pub exemptions: usize,
    pub audits: usize,
}

/// Checks the store of the workspace at `engine`, whose `line:` and `new:` exemptions name files
/// under `root`. `Err` lists every problem.
pub fn check(engine: &Path, root: &Path, baseline_hash: &str) -> Result<Summary, Vec<String>> {
    let store = engine.join(STORE);
    let mut unread = Vec::new();
    let mut read = |path: &Path| {
        std::fs::read_to_string(path).unwrap_or_else(|err| {
            unread.push(format!("{}: {err}", path.display()));
            String::new()
        })
    };
    let lock = read(&engine.join("Cargo.lock"));
    let baseline = read(&store.join("baseline.txt"));
    let config = read(&store.join("config.toml"));
    let audits = read(&store.join("audits.toml"));
    let imports = read(&store.join("imports.lock"));
    if !unread.is_empty() {
        return Err(unread);
    }

    let mut problems = Vec::new();
    let hash = blake3::hash(baseline.as_bytes()).to_hex();
    if hash.as_str() != baseline_hash {
        problems.push(format!(
            "{STORE}/baseline.txt: its hash is {hash}, not the pinned {baseline_hash}; the baseline never changes, so restore it"
        ));
    }
    let locked = locked_packages(&parse("Cargo.lock", &lock, &mut problems));
    let baseline = baseline_lines(&baseline, &mut problems);
    let config = parse("config.toml", &config, &mut problems);
    let audits = parse("audits.toml", &audits, &mut problems);
    let imports = parse("imports.lock", &imports, &mut problems);

    refuse_other_tables(
        "config.toml",
        &config,
        &["cargo-vet", "exemptions"],
        &mut problems,
    );
    refuse_other_tables("audits.toml", &audits, &["audits"], &mut problems);
    refuse_other_tables("imports.lock", &imports, &[], &mut problems);
    if let Some(settings) = config.get("cargo-vet").and_then(Item::as_table_like) {
        for (key, _) in settings.iter().filter(|(key, _)| *key != "version") {
            problems.push(format!(
                "{STORE}/config.toml: [cargo-vet] sets `{key}`, which the policy does not allow"
            ));
        }
    }

    let exemptions = exemptions(&config, &mut problems);
    let audits = audit_entries(&audits, &mut problems);
    let records = Records {
        baseline: &baseline,
        exemptions: &exemptions,
        audits: &audits,
    };
    for exemption in &exemptions {
        if let Err(why) = records.allows(exemption, root) {
            problems.push(format!(
                "{STORE}/config.toml: exemption for {exemption}: {why}"
            ));
        }
    }
    for (name, version) in &locked {
        if !records.covers(name, version) {
            let why = if records.knows(name) {
                "no exemption or audit for this version: record it as a `patch:` or `line:` exemption (CONTRIBUTING.md)"
            } else {
                NEW_CRATE
            };
            problems.push(format!("Cargo.lock: {name} {version}: {why}"));
        }
    }
    if problems.is_empty() {
        Ok(Summary {
            locked: locked.len(),
            baseline: baseline.len(),
            exemptions: exemptions.len(),
            audits: audits.len(),
        })
    } else {
        Err(problems)
    }
}

/// One crate version let in without an audit, or a line of the baseline.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Exemption {
    name: String,
    version: String,
    criteria: String,
    notes: String,
}

impl fmt::Display for Exemption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} ({})", self.name, self.version, self.criteria)
    }
}

/// The version an audit reaches (a full audit's, or the end of a delta), with its criteria.
struct Audit {
    name: String,
    version: String,
    criteria: Vec<String>,
}

struct Records<'a> {
    /// Its entries have empty notes.
    baseline: &'a BTreeSet<Exemption>,
    exemptions: &'a [Exemption],
    audits: &'a [Audit],
}

impl Records<'_> {
    /// Whether any version of the crate was let in: by the baseline, a `new:` exemption or an
    /// audit.
    fn knows(&self, name: &str) -> bool {
        self.baseline.iter().any(|e| e.name == name)
            || self.audits.iter().any(|a| a.name == name)
            || self
                .exemptions
                .iter()
                .any(|e| e.name == name && e.notes.starts_with("new:"))
    }

    /// Whether this exact version has an exemption or an audit.
    fn covers(&self, name: &str, version: &str) -> bool {
        self.exemptions
            .iter()
            .any(|e| e.name == name && e.version == version)
            || self
                .audits
                .iter()
                .any(|a| a.name == name && a.version == version)
    }

    /// Whether the exemption fits one of the policy's forms, else why not.
    fn allows(&self, exemption: &Exemption, root: &Path) -> Result<(), String> {
        let unnoted = Exemption {
            notes: String::new(),
            ..exemption.clone()
        };
        if self.baseline.contains(&unnoted) {
            return Ok(());
        }
        let (form, value) = exemption
            .notes
            .split_once(':')
            .map_or(("", ""), |(form, value)| (form, value.trim()));
        if form == "new" {
            return review_names(root, value, exemption);
        }
        if !self.knows(&exemption.name) {
            return Err(NEW_CRATE.into());
        }
        match form {
            "patch" => self.is_patch(exemption, value),
            "line" => review_names(root, value, exemption),
            _ => Err(
                "not in the baseline, and its notes are not `patch: <reason>`, `line: reviews/<file>.md` or `new: reviews/<file>.md`"
                    .into(),
            ),
        }
    }

    fn is_patch(&self, exemption: &Exemption, reason: &str) -> Result<(), String> {
        if CRYPTO.contains(&exemption.name.as_str()) {
            return Err(
                "a crypto crate is never a `patch:` exemption; its version change needs a person's review (reviews/tran48-ruling.md)"
                    .into(),
            );
        }
        if reason.is_empty() {
            return Err("`patch:` gives no reason".into());
        }
        let recorded = self
            .baseline
            .iter()
            .chain(
                self.exemptions
                    .iter()
                    .filter(|e| e.notes.starts_with("line:") || e.notes.starts_with("new:")),
            )
            .filter(|e| e.name == exemption.name && e.criteria == exemption.criteria)
            .map(|e| &e.version);
        let audited = self
            .audits
            .iter()
            .filter(|a| a.name == exemption.name && a.criteria.contains(&exemption.criteria))
            .map(|a| &a.version);
        if recorded
            .chain(audited)
            .any(|from| is_patch_bump(from, &exemption.version))
        {
            Ok(())
        } else {
            Err(format!(
                "no lower version of its line is recorded as {} by the baseline, a `line:` or `new:` exemption or an audit, so it needs `line: reviews/<file>.md`",
                exemption.criteria
            ))
        }
    }
}

/// Whether `to` is a later patch of `from`'s line: the same major and minor version, and for
/// `0.0.z` nothing, since every such version is its own line. A pre-release promises no
/// compatibility, so it is never either end.
fn is_patch_bump(from: &str, to: &str) -> bool {
    match (release(from), release(to)) {
        (Some([0, 0, _]), _) | (None, _) | (_, None) => false,
        (Some([a, b, from]), Some([c, d, to])) => (a, b) == (c, d) && from < to,
    }
}

/// A release's three numbers without its build metadata; `None` for a pre-release.
fn release(version: &str) -> Option<[u64; 3]> {
    let core = version.split('+').next()?;
    let numbers = core
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    numbers.try_into().ok()
}

/// Whether `file` is a review under `root` that names the exemption's crate and version.
fn review_names(root: &Path, file: &str, exemption: &Exemption) -> Result<(), String> {
    let is_review = file
        .strip_prefix("reviews/")
        .and_then(|name| name.strip_suffix(".md"))
        .is_some_and(|stem| !stem.is_empty() && !stem.contains(['/', '\\']));
    if !is_review {
        return Err(format!("`{file}` is not a `reviews/<file>.md`"));
    }
    let text = std::fs::read_to_string(root.join(file)).map_err(|err| format!("{file}: {err}"))?;
    let wanted = format!("{} {}", exemption.name, exemption.version);
    if names(&text, &wanted) {
        Ok(())
    } else {
        Err(format!("{file} does not contain `{wanted}`"))
    }
}

/// Whether `text` holds `wanted` (`<name> <version>`) whole: not as the end of a longer crate
/// name or the start of a longer version.
fn names(text: &str, wanted: &str) -> bool {
    text.match_indices(wanted).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let mut after = text[at + wanted.len()..].chars();
        let longer_name = before.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
        let longer_version = match after.next() {
            Some('.' | '-' | '+') => after.next().is_some_and(char::is_alphanumeric),
            Some(c) => c.is_alphanumeric(),
            None => false,
        };
        !longer_name && !longer_version
    })
}

fn parse(file: &str, text: &str, problems: &mut Vec<String>) -> DocumentMut {
    text.parse().unwrap_or_else(|err| {
        problems.push(format!("{file}: cannot parse: {err}"));
        DocumentMut::new()
    })
}

/// Refuses every top-level table but `allowed`: imports, trusted entries, wildcard audits, custom
/// criteria, `[policy]`, and whatever a later cargo-vet adds.
fn refuse_other_tables(
    file: &str,
    doc: &DocumentMut,
    allowed: &[&str],
    problems: &mut Vec<String>,
) {
    for (key, _) in doc.iter().filter(|(key, _)| !allowed.contains(key)) {
        problems.push(format!(
            "{STORE}/{file}: `{key}` is not allowed: the store takes no imports, trusted entries, wildcard audits, custom criteria or policy (reviews/build48-ruling.md)"
        ));
    }
}

/// The name and version of every package in the lock that comes from a registry.
fn locked_packages(lock: &DocumentMut) -> BTreeSet<(String, String)> {
    tables(lock.get("package"))
        .into_iter()
        .filter(|package| {
            let source = text(*package, "source");
            source.starts_with("registry+") || source.starts_with("sparse+")
        })
        .map(|package| (text(package, "name"), text(package, "version")))
        .collect()
}

fn baseline_lines(text: &str, problems: &mut Vec<String>) -> BTreeSet<Exemption> {
    let mut lines = BTreeSet::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let [name, version, criteria] = line.split(' ').collect::<Vec<_>>()[..] {
            lines.insert(Exemption {
                name: name.into(),
                version: version.into(),
                criteria: criteria.into(),
                notes: String::new(),
            });
        } else {
            problems.push(format!(
                "{STORE}/baseline.txt: `{line}` is not `<name> <version> <criteria>`"
            ));
        }
    }
    lines
}

fn exemptions(config: &DocumentMut, problems: &mut Vec<String>) -> Vec<Exemption> {
    let mut found = Vec::new();
    for (name, entry) in by_crate("config.toml", config, "exemptions", problems) {
        let criteria = strings(entry, "criteria");
        check_criteria("config.toml", &name, &criteria, problems);
        found.push(Exemption {
            version: text(entry, "version"),
            criteria: criteria.join(" "),
            notes: text(entry, "notes").trim().to_string(),
            name,
        });
    }
    found
}

/// Checks who recorded each entry of `audits.toml` and what they read, and returns the ones that
/// admit a version; a `violation` admits none.
fn audit_entries(audits: &DocumentMut, problems: &mut Vec<String>) -> Vec<Audit> {
    let mut found = Vec::new();
    for (name, entry) in by_crate("audits.toml", audits, "audits", problems) {
        let who = strings(entry, "who");
        if who.is_empty() || who.iter().any(|who| who.trim().is_empty()) {
            problems.push(format!(
                "{STORE}/audits.toml: audit of {name}: `who` is empty; it names the person who did the audit"
            ));
        }
        if text(entry, "notes").trim().is_empty() {
            problems.push(format!(
                "{STORE}/audits.toml: audit of {name}: `notes` is empty; it says what that person read"
            ));
        }
        let criteria = strings(entry, "criteria");
        check_criteria("audits.toml", &name, &criteria, problems);
        let delta = text(entry, "delta");
        let version = match delta.split_once("->") {
            Some((_, to)) => to.trim().to_string(),
            None => text(entry, "version"),
        };
        if !version.is_empty() {
            found.push(Audit {
                name,
                version,
                criteria,
            });
        }
    }
    found
}

fn check_criteria(file: &str, name: &str, criteria: &[String], problems: &mut Vec<String>) {
    if criteria.is_empty() || criteria.iter().any(|c| c != DEPLOY && c != RUN) {
        problems.push(format!(
            "{STORE}/{file}: {name}: criteria {criteria:?} are not {DEPLOY} or {RUN}"
        ));
    }
}

/// The entries of `[[<table>.<crate>]]`, each with its crate's name. An entry in a shape this
/// cannot read is a problem, not nothing.
fn by_crate<'a>(
    file: &str,
    doc: &'a DocumentMut,
    table: &str,
    problems: &mut Vec<String>,
) -> Vec<(String, &'a dyn TableLike)> {
    let Some(item) = doc.get(table) else {
        return Vec::new();
    };
    let Some(crates) = item.as_table_like() else {
        problems.push(format!("{STORE}/{file}: `{table}` is not a table"));
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, entries) in crates.iter() {
        let entries = tables(Some(entries));
        if entries.is_empty() {
            problems.push(format!(
                "{STORE}/{file}: `{table}.{name}` is not a list of tables"
            ));
        }
        found.extend(entries.into_iter().map(|entry| (name.to_string(), entry)));
    }
    found
}

/// The tables of `[[item]]`, or of `item = [{ .. }]`.
fn tables(item: Option<&Item>) -> Vec<&dyn TableLike> {
    match item {
        Some(Item::ArrayOfTables(tables)) => tables.iter().map(|t| t as &dyn TableLike).collect(),
        Some(Item::Value(toml_edit::Value::Array(array))) => array
            .iter()
            .filter_map(|v| v.as_inline_table().map(|t| t as &dyn TableLike))
            .collect(),
        _ => Vec::new(),
    }
}

fn text(table: &dyn TableLike, key: &str) -> String {
    table
        .get(key)
        .and_then(Item::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A field cargo-vet writes as one string or a list of them.
fn strings(table: &dyn TableLike, key: &str) -> Vec<String> {
    match table.get(key) {
        Some(item) => match (item.as_str(), item.as_array()) {
            (Some(one), _) => vec![one.to_string()],
            (_, Some(many)) => many
                .iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect(),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    const BASELINE: &str = "# Approved: reviews/base.md\n\
        alpha 1.2.3 safe-to-deploy\n\
        beta 0.4.1 safe-to-run\n\
        ml-kem 0.3.8 safe-to-deploy\n\
        zero 0.0.3 safe-to-deploy\n";

    /// A repository whose lock and store hold the baseline's crates; tests add to it.
    struct Repo {
        dir: PathBuf,
        lock: String,
        config: String,
        audits: String,
        imports: String,
        baseline: String,
    }

    impl Repo {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("xtask_supply_chain_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("engine/supply-chain")).unwrap();
            fs::create_dir_all(dir.join("reviews")).unwrap();
            let mut repo = Self {
                dir,
                lock: "version = 4\n\n[[package]]\nname = \"euc_ours\"\nversion = \"0.1.0\"\n"
                    .into(),
                config: "\n# cargo-vet config file\n\n[cargo-vet]\nversion = \"0.10\"\n".into(),
                audits: "\n# cargo-vet audits file\n\n[audits]\n".into(),
                imports: "\n# cargo-vet imports lock\n".into(),
                baseline: BASELINE.into(),
            };
            for line in BASELINE.lines().skip(1) {
                let [name, version, criteria] = line.split(' ').collect::<Vec<_>>()[..] else {
                    panic!("{line}");
                };
                repo.lock(name, version).exempt(name, version, criteria, "");
            }
            repo
        }

        fn lock(&mut self, name: &str, version: &str) -> &mut Self {
            self.lock += &format!(
                "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            );
            self
        }

        fn exempt(&mut self, name: &str, version: &str, criteria: &str, notes: &str) -> &mut Self {
            self.config += &format!(
                "\n[[exemptions.{name}]]\nversion = \"{version}\"\ncriteria = \"{criteria}\"\n"
            );
            if !notes.is_empty() {
                self.config += &format!("notes = \"{notes}\"\n");
            }
            self
        }

        fn audit(&mut self, name: &str, fields: &str) -> &mut Self {
            self.audits += &format!("\n[[audits.{name}]]\n{fields}\n");
            self
        }

        fn review(&mut self, name: &str, text: &str) -> &mut Self {
            fs::write(self.dir.join("reviews").join(name), text).unwrap();
            self
        }

        fn check(&self) -> Result<Summary, Vec<String>> {
            let store = self.dir.join("engine/supply-chain");
            fs::write(self.dir.join("engine/Cargo.lock"), &self.lock).unwrap();
            fs::write(store.join("config.toml"), &self.config).unwrap();
            fs::write(store.join("audits.toml"), &self.audits).unwrap();
            fs::write(store.join("imports.lock"), &self.imports).unwrap();
            fs::write(store.join("baseline.txt"), &self.baseline).unwrap();
            let hash = blake3::hash(BASELINE.as_bytes()).to_hex();
            check(&self.dir.join("engine"), &self.dir, hash.as_str())
        }

        #[track_caller]
        fn passes(&self) {
            if let Err(problems) = self.check() {
                panic!("{problems:#?}");
            }
        }

        /// The check finds one problem, which contains `why`.
        #[track_caller]
        fn refused(&self, why: &str) {
            let problems = self.check().unwrap_err();
            assert_eq!(problems.len(), 1, "{problems:#?}");
            assert!(problems[0].contains(why), "{problems:#?}");
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn engine() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    #[test]
    fn the_engine_store_passes_its_check() {
        let summary = check(&engine(), &engine().join(".."), BASELINE_HASH)
            .unwrap_or_else(|problems| panic!("{problems:#?}"));
        assert!(summary.locked > 0 && summary.baseline > 0, "{summary:?}");
    }

    #[test]
    fn the_baseline_is_pinned() {
        let baseline = fs::read(engine().join(STORE).join("baseline.txt")).unwrap();
        assert_eq!(blake3::hash(&baseline).to_hex().as_str(), BASELINE_HASH);

        let mut repo = Repo::new("pinned");
        repo.passes();
        // A crate cannot be let in by adding it to the baseline.
        repo.baseline += "gamma 1.0.0 safe-to-deploy\n";
        repo.lock("gamma", "1.0.0")
            .exempt("gamma", "1.0.0", DEPLOY, "");
        repo.refused("the baseline never changes");
    }

    #[test]
    fn a_patch_bump_needs_a_recorded_line() {
        for (name, version, criteria, ok) in [
            ("alpha", "1.2.4", DEPLOY, true),
            ("alpha", "1.2.10+build.7", DEPLOY, true),
            ("beta", "0.4.2", RUN, true),
            // Lower than the recorded version, another line, and a pre-release.
            ("alpha", "1.2.2", DEPLOY, false),
            ("alpha", "1.3.0", DEPLOY, false),
            ("alpha", "2.2.4", DEPLOY, false),
            ("alpha", "1.2.4-rc.1", DEPLOY, false),
            // Every 0.0.z is its own line.
            ("zero", "0.0.4", DEPLOY, false),
        ] {
            let mut repo = Repo::new("patch");
            repo.lock(name, version)
                .exempt(name, version, criteria, "patch: fixes a leak");
            if ok {
                repo.passes();
            } else {
                repo.refused("no lower version of its line");
            }
        }

        let mut repo = Repo::new("patch_no_reason");
        repo.exempt("alpha", "1.2.4", DEPLOY, "patch: ");
        repo.refused("gives no reason");

        // A `line:` exemption records its line for later patches; a `patch:` one does not.
        let mut repo = Repo::new("patch_of_line");
        repo.review("alpha.md", "Taken: alpha 1.3.0.")
            .exempt("alpha", "1.3.0", DEPLOY, "line: reviews/alpha.md")
            .exempt("alpha", "1.3.1", DEPLOY, "patch: a fix");
        repo.passes();
        let mut repo = Repo::new("patch_of_patch");
        repo.exempt("alpha", "1.3.1", DEPLOY, "patch: a fix")
            .exempt("alpha", "1.3.2", DEPLOY, "patch: a fix");
        assert_eq!(repo.check().unwrap_err().len(), 2);

        // So does an audit.
        let mut repo = Repo::new("patch_of_audit");
        repo.audit(
            "alpha",
            "who = \"A Person\"\ncriteria = \"safe-to-deploy\"\ndelta = \"1.2.3 -> 1.3.0\"\nnotes = \"Read the diff.\"",
        )
        .exempt("alpha", "1.3.1", DEPLOY, "patch: a fix");
        repo.passes();
    }

    #[test]
    fn a_new_line_needs_a_review_naming_it() {
        let line = |test: &str, review: &str, notes: &str| {
            let mut repo = Repo::new(test);
            repo.review("up.md", review)
                .lock("alpha", "1.3.0")
                .exempt("alpha", "1.3.0", DEPLOY, notes);
            repo
        };
        line("line", "- `alpha 1.3.0`: read", "line: reviews/up.md").passes();
        line("line_no_notes", "alpha 1.3.0", "").refused("not in the baseline");
        line("line_no_file", "alpha 1.3.0", "line: reviews/gone.md").refused("reviews/gone.md");
        line(
            "line_outside",
            "alpha 1.3.0",
            "line: reviews/../reviews/up.md",
        )
        .refused("is not a `reviews/<file>.md`");
        // The name and version are matched whole.
        for text in [
            "alpha 1.3",
            "alpha 1.3.01",
            "alpha 1.3.0-rc.1",
            "my-alpha 1.3.0",
        ] {
            line("line_unnamed", text, "line: reviews/up.md")
                .refused("does not contain `alpha 1.3.0`");
        }
    }

    #[test]
    fn a_new_crate_is_refused_without_a_ruling_or_an_audit() {
        let mut repo = Repo::new("new_unrecorded");
        repo.lock("gamma", "1.0.0");
        repo.refused(NEW_CRATE);

        // Not through any other form, even with a review that names it.
        for notes in ["", "patch: a fix", "line: reviews/gamma.md"] {
            let mut repo = Repo::new("new_other_form");
            repo.review("gamma.md", "gamma 1.0.0")
                .lock("gamma", "1.0.0")
                .exempt("gamma", "1.0.0", DEPLOY, notes);
            repo.refused(NEW_CRATE);
        }

        let mut repo = Repo::new("new_audited");
        repo.lock("gamma", "1.0.0").audit(
            "gamma",
            "who = \"A Person\"\ncriteria = \"safe-to-deploy\"\nversion = \"1.0.0\"\nnotes = \"Read it all.\"",
        );
        repo.passes();
    }

    #[test]
    fn a_new_crate_needs_a_review_naming_it() {
        let mut repo = Repo::new("new_ruled");
        repo.review("gamma.md", "| gamma 1.0.0 | MIT |")
            .lock("gamma", "1.0.0")
            .exempt("gamma", "1.0.0", DEPLOY, "new: reviews/gamma.md");
        repo.passes();
        // It records its line for later bumps.
        repo.lock("gamma", "1.0.1")
            .exempt("gamma", "1.0.1", DEPLOY, "patch: a fix");
        repo.passes();
        repo.review("gamma.md", "gamma 1.0.0, gamma 1.1.0").exempt(
            "gamma",
            "1.1.0",
            DEPLOY,
            "line: reviews/gamma.md",
        );
        repo.passes();
        repo.review("gamma.md", "gamma 1.1.0");
        repo.refused("does not contain `gamma 1.0.0`");
    }

    #[test]
    fn a_crypto_crate_is_never_a_patch_bump() {
        let mut repo = Repo::new("crypto");
        repo.lock("ml-kem", "0.3.9")
            .exempt("ml-kem", "0.3.9", DEPLOY, "patch: a fix");
        repo.refused("a crypto crate is never");
        let mut repo = Repo::new("crypto_line");
        repo.review("kem.md", "ml-kem 0.3.9")
            .lock("ml-kem", "0.3.9")
            .exempt("ml-kem", "0.3.9", DEPLOY, "line: reviews/kem.md");
        repo.passes();
    }

    #[test]
    fn stronger_criteria_need_a_review() {
        let mut repo = Repo::new("stronger_patch");
        repo.lock("beta", "0.4.2")
            .exempt("beta", "0.4.2", DEPLOY, "patch: a fix");
        repo.refused("recorded as safe-to-deploy");
        let mut repo = Repo::new("stronger_same");
        repo.exempt("beta", "0.4.1", DEPLOY, "");
        repo.refused("not in the baseline");
        let mut repo = Repo::new("stronger_ruled");
        repo.review("beta.md", "beta 0.4.1").exempt(
            "beta",
            "0.4.1",
            DEPLOY,
            "line: reviews/beta.md",
        );
        repo.passes();
    }

    #[test]
    fn imports_trust_and_policy_are_refused() {
        for (key, table) in [
            (
                "imports",
                "[imports.other]\nurl = \"https://example.invalid/audits.toml\"",
            ),
            ("policy", "[policy.alpha]\ncriteria = \"safe-to-run\""),
        ] {
            let mut repo = Repo::new("config_tables");
            repo.config += &format!("\n{table}\n");
            repo.refused(&format!("`{key}` is not allowed"));
        }
        for (key, table) in [
            ("criteria", "[criteria.fine]\ndescription = \"Fine.\""),
            (
                "trusted",
                "[[trusted.alpha]]\ncriteria = \"safe-to-deploy\"\nuser-id = 1",
            ),
            (
                "wildcard-audits",
                "[[wildcard-audits.alpha]]\nwho = \"A Person\"\nuser-id = 1",
            ),
        ] {
            let mut repo = Repo::new("audit_tables");
            repo.audits += &format!("\n{table}\n");
            repo.refused(&format!("`{key}` is not allowed"));
        }
        let mut repo = Repo::new("imports_lock");
        repo.imports += "\n[audits.other.audits]\n";
        repo.refused("supply-chain/imports.lock: `audits` is not allowed");
        let mut repo = Repo::new("vet_settings");
        repo.config = repo.config.replace(
            "version = \"0.10\"\n",
            "version = \"0.10\"\ndefault-criteria = \"x\"\n",
        );
        repo.refused("`default-criteria`");
        let mut repo = Repo::new("custom_criteria");
        repo.exempt("alpha", "1.2.4", "fine", "patch: a fix");
        let problems = repo.check().unwrap_err().join("\n");
        assert!(
            problems.contains("are not safe-to-deploy or safe-to-run"),
            "{problems}"
        );
    }

    #[test]
    fn an_audit_needs_who_and_notes() {
        let audit = |who: &str, notes: &str| {
            let mut repo = Repo::new("audit_fields");
            repo.audit(
                "alpha",
                &format!("{who}\ncriteria = \"safe-to-deploy\"\nversion = \"1.2.3\"\n{notes}"),
            );
            repo
        };
        audit("who = [\"A Person\", \"B Person\"]", "notes = \"Read it.\"").passes();
        for who in ["", "who = \" \"", "who = []", "who = [\"A Person\", \"\"]"] {
            audit(who, "notes = \"Read it.\"").refused("`who` is empty");
        }
        for notes in ["", "notes = \" \""] {
            audit("who = \"A Person\"", notes).refused("`notes` is empty");
        }
    }

    #[test]
    fn a_locked_package_with_no_record_is_refused() {
        // The crate is known, this version is not; a workspace crate needs no record.
        let mut repo = Repo::new("unrecorded");
        repo.lock("alpha", "1.2.4");
        repo.refused("alpha 1.2.4: no exemption or audit for this version");
        // Being in the baseline is not enough: cargo-vet reads only the exemption.
        let mut repo = Repo::new("baseline_only");
        repo.config = repo
            .config
            .replace("[[exemptions.zero]]", "[[exemptions.alpha]]");
        let problems = repo.check().unwrap_err().join("\n");
        assert!(problems.contains("Cargo.lock: zero 0.0.3"), "{problems}");
        // A violation says a version is bad, so it admits nothing.
        let mut repo = Repo::new("violation");
        repo.lock("alpha", "1.2.4").audit(
            "alpha",
            "who = \"A Person\"\ncriteria = \"safe-to-deploy\"\nviolation = \"1.2.4\"\nnotes = \"Bad.\"",
        );
        repo.refused("alpha 1.2.4: no exemption or audit for this version");
        // Every problem is listed, not only the first.
        let mut repo = Repo::new("all_problems");
        repo.lock("alpha", "1.2.4").lock("gamma", "1.0.0");
        assert_eq!(repo.check().unwrap_err().len(), 2);
    }
}
