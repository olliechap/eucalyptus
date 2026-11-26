//! The build's localisation key check (REFL-06): every id the sources, string tables and
//! settings catalogue name, hashed into one [`LocKeySet`]. Two ids with one key, or an id that
//! breaks the grammar of [`LocKey::check_id`], fail the check, and the report names both ids
//! of a collision and where each was seen.
//!
//! What is read:
//! - Rust sources: every string literal passed straight to `LocKey::from_id(` or
//!   `TextSource::key(`. Any other argument is a dynamic site: counted and listed, not hashed.
//!   Its ids are checked when they are in a string table. Comment lines are skipped, and so is
//!   a line that holds `loc-ids: ignore` (for tests of the hash itself, which name ids like
//!   `""` on purpose). A call whose literal starts on the next line counts as dynamic.
//! - String tables: every `*.ron` file under a folder named `strings`, read as a map whose keys
//!   are ids (the `{"menu.play": "Play"}` form `StringTable::from_ron` reads, or any richer
//!   entry under each id).
//! - The settings catalogue: the name, help and option ids of every setting with a player row,
//!   from [`Setting::loc_ids`], the builders the settings menu uses.
//!
//! A game's tools call [`LocIdScan::scan_tables`] and [`LocIdScan::scan_rust`] over the game's
//! own folders on top of [`scan_engine`], since the engine's and the game's ids share one key
//! space at run time.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::settings::{Catalogue, Setting};
use euc_reflect::{LocIdError, LocIdSite, LocKey, LocKeyCollision, LocKeySet};

/// Call forms whose literal argument is a localisation id.
const CALLS: [&str; 2] = ["LocKey::from_id(", "TextSource::key("]; // loc-ids: ignore

/// A line holding this is not scanned.
pub const IGNORE_MARKER: &str = "loc-ids: ignore";

/// Everything one check saw.
#[derive(Clone, Debug, Default)]
pub struct LocIdScan {
    /// Every id, by key, with where it was first seen.
    pub keys: LocKeySet,
    /// Different ids with one key.
    pub collisions: Vec<LocKeyCollision>,
    /// Ids that break the grammar.
    pub bad_ids: Vec<(LocIdSite, LocIdError)>,
    /// Tables that could not be read, with why.
    pub bad_tables: Vec<String>,
    /// `path:line` of each call whose id is not a literal.
    pub dynamic_sites: Vec<String>,
    /// Places an id was seen, counting repeats.
    pub sites: usize,
    pub rust_files: usize,
    pub tables: usize,
    pub settings: usize,
}

impl LocIdScan {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one id seen at `origin`.
    pub fn add(&mut self, id: &str, origin: &str) {
        self.sites += 1;
        if let Err(err) = LocKey::check_id(id) {
            self.bad_ids.push((
                LocIdSite {
                    id: id.to_string(),
                    origin: origin.to_string(),
                },
                err,
            ));
        }
        if let Err(collision) = self.keys.insert(id, origin) {
            self.collisions.push(collision);
        }
    }

    /// True when nothing collided, every id keeps the grammar and every table was read.
    pub fn is_ok(&self) -> bool {
        self.collisions.is_empty() && self.bad_ids.is_empty() && self.bad_tables.is_empty()
    }

    /// One line per problem.
    pub fn problems(&self) -> Vec<String> {
        let mut out: Vec<String> = self.collisions.iter().map(|c| c.to_string()).collect();
        out.extend(
            self.bad_ids
                .iter()
                .map(|(site, err)| format!("bad loc id {site}: {err}")),
        );
        out.extend(self.bad_tables.iter().cloned());
        out
    }

    /// Reads every `.rs` file under `root`, skipping `target` and hidden folders. Origins are
    /// paths relative to `base`.
    pub fn scan_rust(&mut self, root: &Path, base: &Path) -> io::Result<()> {
        for file in files_under(root, &|p| p.extension().is_some_and(|e| e == "rs"))? {
            let text = std::fs::read_to_string(&file)?;
            self.rust_files += 1;
            self.scan_rust_text(&text, &relative(&file, base));
        }
        Ok(())
    }

    /// Scans one Rust source's text; `path` names it in origins.
    pub fn scan_rust_text(&mut self, text: &str, path: &str) {
        for (number, line) in text.lines().enumerate() {
            // Comments name calls in prose; a marked line is skipped on purpose.
            if line.contains(IGNORE_MARKER) || line.trim_start().starts_with("//") {
                continue;
            }
            let origin = format!("{path}:{}", number + 1);
            for call in CALLS {
                let mut rest = line;
                while let Some(at) = rest.find(call) {
                    let before = &rest[..at];
                    rest = &rest[at + call.len()..];
                    // `fn from_id(` is the definition, not a call.
                    if before.trim_end().ends_with("fn") {
                        continue;
                    }
                    match string_literal(rest.trim_start()) {
                        Some(id) => self.add(&id, &origin),
                        None => self.dynamic_sites.push(origin.clone()),
                    }
                }
            }
        }
    }

    /// Reads every `.ron` file under a folder named `strings` below `root`.
    pub fn scan_tables(&mut self, root: &Path, base: &Path) -> io::Result<()> {
        let is_table = |p: &Path| {
            p.extension().is_some_and(|e| e == "ron")
                && p.ancestors()
                    .skip(1)
                    .any(|a| a.file_name().is_some_and(|n| n == "strings"))
        };
        for file in files_under(root, &is_table)? {
            let text = std::fs::read_to_string(&file)?;
            let origin = relative(&file, base);
            self.scan_table_text(&text, &origin);
        }
        Ok(())
    }

    /// Scans one string table's text; `origin` names it.
    pub fn scan_table_text(&mut self, text: &str, origin: &str) {
        self.tables += 1;
        match euc_reflect::from_ron::<BTreeMap<String, serde::de::IgnoredAny>>(text) {
            Ok(map) => {
                for id in map.keys() {
                    self.add(id, origin);
                }
            }
            Err(err) => self
                .bad_tables
                .push(format!("string table {origin} is not a map of ids: {err}")),
        }
    }

    /// Adds the menu ids of every setting with a player row.
    pub fn scan_catalogue(&mut self, catalogue: &Catalogue) {
        for (_, setting) in catalogue.settings().filter(|(_, s)| s.player.is_some()) {
            self.scan_setting(setting);
        }
    }

    fn scan_setting(&mut self, setting: &Setting) {
        self.settings += 1;
        let origin = format!("settings:{}", setting.key);
        for id in setting.loc_ids() {
            self.add(&id, &origin);
        }
    }
}

impl fmt::Display for LocIdScan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} loc ids ({} sites) from {} Rust files, {} string tables and {} player settings; {} dynamic sites not hashed",
            self.keys.len(),
            self.sites,
            self.rust_files,
            self.tables,
            self.settings,
            self.dynamic_sites.len()
        )
    }
}

/// The engine's own ids: `engine/crates/**/*.rs`, string tables under `engine/crates` and
/// `engine/content`, and the settings catalogue under `docs/`. `engine` is the workspace root
/// (the `engine/` folder of the repository).
pub fn scan_engine(engine: &Path) -> io::Result<LocIdScan> {
    let project = engine.join("..");
    let mut scan = LocIdScan::new();
    scan.scan_rust(&engine.join("crates"), engine)?;
    for dir in ["crates", "content"] {
        let dir = engine.join(dir);
        if dir.is_dir() {
            scan.scan_tables(&dir, engine)?;
        }
    }
    let loaded = crate::settings::load_catalogue(&project)?;
    scan.scan_catalogue(&loaded.catalogue);
    Ok(scan)
}

/// A plain `"..."` literal at the start of `text`, unescaped; `None` for anything else (a
/// variable, a call, a raw string). Escapes other than `\\`, `\"`, `\n` and `\t` are kept as
/// written, so the grammar check reports them.
fn string_literal(text: &str) -> Option<String> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                // `"a" ` followed by more than `)` or `,` is an expression, not a literal id.
                let after = chars.as_str().trim_start();
                return (after.is_empty() || after.starts_with(')') || after.starts_with(','))
                    .then_some(out);
            }
            '\\' => match chars.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            },
            c => out.push(c),
        }
    }
    None
}

/// Files under `root` that `keep` accepts, in path order, skipping `target` and hidden folders.
fn files_under(root: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<io::Result<_>>()?;
        entries.sort();
        for path in entries {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    stack.push(path);
                }
            } else if keep(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn relative(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_finds_literal_ids_and_counts_dynamic_ones() {
        let mut scan = LocIdScan::new();
        let src = r#"
            const A: LocKey = LocKey::from_id("menu.play");
            let b = crate::LocKey::from_id( "menu.quit" );
            let t = TextSource::key("hud.ammo");
            let d = LocKey::from_id(&format!("setting.{key}.name"));
            let v = LocKey::from_id(id);
            pub const fn from_id(id: &str) -> LocKey {
            let x = MediaCodec::from_id(bytes[4]);
            let s = LocKey::from_id("a" ); let s2 = LocKey::from_id("menu.play");
            assert_eq!(LocKey::from_id("").0, 1); // loc-ids: ignore
        "#;
        scan.scan_rust_text(src, "src/x.rs");
        let ids: Vec<&str> = scan.keys.iter().map(|(_, s)| s.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(sorted, ["a", "hud.ammo", "menu.play", "menu.quit"]);
        assert_eq!(scan.dynamic_sites, ["src/x.rs:5", "src/x.rs:6"]);
        assert_eq!(scan.sites, 5);
        assert!(scan.is_ok(), "{:?}", scan.problems());
        let play = scan.keys.id_of(LocKey::from_id("menu.play"));
        assert_eq!(play, Some("menu.play"));
        let (_, site) = scan.keys.iter().find(|(_, s)| s.id == "menu.play").unwrap();
        assert_eq!(site.origin, "src/x.rs:2");
    }

    #[test]
    fn tables_are_read_as_maps_of_ids() {
        let mut scan = LocIdScan::new();
        scan.scan_table_text(
            r#"{"menu.play": "Play", "menu.quit": "Quit"}"#,
            "strings/menu.ron",
        );
        scan.scan_table_text(
            r#"{"hud.ammo": (text: "{n} rounds", comment: "ammo left")}"#,
            "strings/hud.ron",
        );
        scan.scan_table_text("not a map", "strings/bad.ron");
        assert_eq!(scan.keys.len(), 3);
        assert_eq!(scan.tables, 3);
        assert_eq!(scan.bad_tables.len(), 1);
        assert!(scan.bad_tables[0].contains("strings/bad.ron"));
        assert!(!scan.is_ok());
    }

    #[test]
    fn a_collision_across_a_table_and_code_names_both() {
        // A real FNV-1a 64 collision (euc_reflect/tests/loc_key_goldens.rs).
        let mut scan = LocIdScan::new();
        scan.scan_table_text(r#"{"c.8d3411ac41b40c8c": "One"}"#, "strings/menu.ron");
        scan.scan_rust_text(
            r#"let k = LocKey::from_id("c.521763bcf76ced5a");"#, // loc-ids: ignore
            "src/hud.rs",
        );
        assert!(!scan.is_ok());
        let problems = scan.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("\"c.8d3411ac41b40c8c\" (strings/menu.ron)"),
            "{}",
            problems[0]
        );
        assert!(
            problems[0].contains("\"c.521763bcf76ced5a\" (src/hud.rs:1)"),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn bad_ids_are_reported_with_where_they_were_seen() {
        let mut scan = LocIdScan::new();
        scan.scan_rust_text(r#"TextSource::key("Menu Play")"#, "src/m.rs"); // loc-ids: ignore
        assert_eq!(scan.bad_ids.len(), 1);
        assert_eq!(scan.bad_ids[0].1, LocIdError::BadChar('M'));
        assert!(scan.problems()[0].contains("src/m.rs:1"));
    }

    #[test]
    fn catalogue_ids_match_the_menu_builders() {
        let text = r#"(
            module: "demo",
            prefixes: ["demo."],
            settings: [
                (key: "demo.mode", name: "Mode", help: "Which mode.", section: "S",
                 kind: Choice([(value: "fast", name: "Fast"), (value: "slow", name: "Slow")]),
                 default: "fast", scope: Game, phase: 1, spec: "x", player: Some(Profile)),
                (key: "demo.hidden", name: "Hidden", help: "No row.", section: "S",
                 kind: Toggle, default: false, scope: Game, phase: 1, spec: "x"),
            ],
        )"#;
        let module: euc_reflect::settings::ModuleSettings = euc_reflect::from_ron(text).unwrap();
        let catalogue = Catalogue::new(vec![module]);
        let mut scan = LocIdScan::new();
        scan.scan_catalogue(&catalogue);
        let mut ids: Vec<&str> = scan.keys.iter().map(|(_, s)| s.id.as_str()).collect();
        ids.sort();
        assert_eq!(
            ids,
            [
                "setting.demo.mode.fast",
                "setting.demo.mode.help",
                "setting.demo.mode.name",
                "setting.demo.mode.slow",
            ]
        );
        assert_eq!(scan.settings, 1);
    }

    #[test]
    fn literals_are_read_only_when_whole() {
        assert_eq!(string_literal(r#""a.b")"#).as_deref(), Some("a.b"));
        assert_eq!(string_literal(r#""a\"b", x)"#).as_deref(), Some("a\"b"));
        assert_eq!(string_literal(r#""a" + b)"#), None);
        assert_eq!(string_literal("id)"), None);
        assert_eq!(string_literal(r#""unterminated"#), None);
    }
}
