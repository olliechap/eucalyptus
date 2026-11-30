//! `xtask check-det-math` (VER-41): no platform transcendentals in shared simulation code.
//!
//! Strict mode (`euc_math::det::set_strict`) makes a run the same bits on every platform only if
//! simulation code takes its `sin`, `cos`, `exp` and the rest from `euc_math::det`; an `f32` or
//! `f64` method calls the platform's libm, whose results differ between machines.
//!
//! The crates checked are every `shared` and `server` crate (`[package.metadata.euc] side`,
//! [`crate::sides::server_safe_crates`]), the crates a dedicated server links, less the
//! proc-macro crates and the ones `ci/det-math/allow.ron` names as off the tick. A new shared
//! crate is checked from its first commit. The check is clippy's `disallowed_methods` lint,
//! type-aware, in a pass of its own: `CLIPPY_CONF_DIR` points at `ci/det-math/clippy.toml`, which
//! lists only the transcendentals, so the workspace's own `clippy.toml` (the wall-clock and
//! hasher lints) and every crate's lint levels are left as they are. Rendering, audio, tools and
//! the editor are client or tool crates and are never checked.
//!
//! Each finding must be fixed (call `euc_math::det`), sit under a local
//! `#[allow(clippy::disallowed_methods, reason = "...")]` on an item that is off the tick, or be
//! counted in the allow file's `pending` list against a filed follow-up WP. A pending entry
//! holds an exact call count: a new call in the file fails, and so does a fixed one until the
//! count is lowered. A module- or crate-wide `#![allow(clippy::disallowed_methods)]` in a
//! checked crate's sources is refused, since it would hide every call beneath it; test module
//! files (`tests.rs`, `*_tests.rs`) are skipped, as the pass does not lint test code.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde_json::Value;

/// The folder holding the pass's `clippy.toml`, relative to the workspace root.
pub const CONF_DIR: &str = "ci/det-math";
/// The allow file, relative to the workspace root.
pub const ALLOW_FILE: &str = "ci/det-math/allow.ron";

/// `ci/det-math/allow.ron`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    /// Shared crates whose code never runs on the fixed tick, each with the reason. Not checked.
    pub off_tick: BTreeMap<String, String>,
    /// Files with calls still to move to `det`, each owned by a filed WP.
    #[serde(default)]
    pub pending: Vec<Pending>,
}

/// Calls in one file that a filed WP moves to `euc_math::det`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    /// The file, relative to the workspace root.
    pub file: String,
    /// The exact number of calls the check finds in it.
    pub calls: usize,
    /// The follow-up WP that removes them.
    pub wp: String,
    pub reason: String,
}

/// One call of a platform transcendental.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub file: String,
    pub line: u64,
    pub column: u64,
    /// The method, as clippy names it: `f32::sin`.
    pub method: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file, self.line, self.column, self.method
        )
    }
}

/// Runs the check on the workspace at `root`; `Ok` is the summary line.
pub fn check_det_math(root: &Path) -> Result<String, String> {
    let crates = crate::sides::server_safe_crates(root)?;
    let allow = read_allow(&root.join(ALLOW_FILE))?;
    check_with(root, &root.join(CONF_DIR), &crates, &allow, None)
}

/// The check over `crates` (name to folder, relative to `root`) with the pass's clippy config
/// in `conf` and `allow`, building in `target_dir` if given: the allow file is checked, the crate sources are scanned for wide
/// allows, clippy runs, and every finding is judged.
pub fn check_with(
    root: &Path,
    conf: &Path,
    crates: &BTreeMap<String, String>,
    allow: &Allow,
    target_dir: Option<&Path>,
) -> Result<String, String> {
    let checked = checked_crates(crates, allow)?;
    let mut errors = wide_allows(root, &checked);
    let output = run_clippy(root, conf, target_dir, checked.keys())?;
    // Clippy also lints the workspace crates the checked ones depend on, the off-tick ones
    // among them: only findings inside a checked crate count.
    let findings: Vec<Finding> = parse(&output)
        .into_iter()
        .filter(|f| {
            checked
                .values()
                .any(|dir| f.file.starts_with(&format!("{dir}/")))
        })
        .collect();
    errors.extend(judge(&findings, allow));
    if !errors.is_empty() {
        errors.push(format!(
            "det math check failed: shared simulation code calls euc_math::det, not the platform's \
             f32/f64 transcendentals (VER-41; {ALLOW_FILE} for off-tick crates and pending files)"
        ));
        return Err(errors.join("\n"));
    }
    let pending: usize = allow.pending.iter().map(|p| p.calls).sum();
    Ok(format!(
        "det math check ok: {} crates checked, {} off the tick, {pending} pending calls in {} files",
        checked.len(),
        allow.off_tick.len(),
        allow.pending.len()
    ))
}

pub fn read_allow(path: &Path) -> Result<Allow, String> {
    let text = crate::layers::read(path)?;
    ron::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))
}

/// The crates to lint: every server-safe crate not named off the tick. Fails on an allow entry
/// that names no server-safe crate, or a pending file outside the checked crates.
fn checked_crates(
    crates: &BTreeMap<String, String>,
    allow: &Allow,
) -> Result<BTreeMap<String, String>, String> {
    let mut errors = Vec::new();
    for (name, reason) in &allow.off_tick {
        if !crates.contains_key(name) {
            errors.push(format!(
                "{ALLOW_FILE}: off_tick names {name}, which is not a shared or server crate"
            ));
        }
        if reason.trim().is_empty() {
            errors.push(format!("{ALLOW_FILE}: off_tick {name} gives no reason"));
        }
    }
    let checked: BTreeMap<String, String> = crates
        .iter()
        .filter(|(name, _)| !allow.off_tick.contains_key(*name))
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    let mut seen = BTreeSet::new();
    for p in &allow.pending {
        if !seen.insert(p.file.as_str()) {
            errors.push(format!("{ALLOW_FILE}: {} is listed twice", p.file));
        }
        if !checked
            .values()
            .any(|dir| p.file.starts_with(&format!("{dir}/src/")))
        {
            errors.push(format!(
                "{ALLOW_FILE}: pending {} is not in a checked crate's src/",
                p.file
            ));
        }
        if p.calls == 0 || p.wp.trim().is_empty() || p.reason.trim().is_empty() {
            errors.push(format!(
                "{ALLOW_FILE}: pending {} needs calls above 0, a wp and a reason",
                p.file
            ));
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

/// Inner `#![allow(...)]` attributes naming `disallowed_methods` in the checked crates' sources.
fn wide_allows(root: &Path, checked: &BTreeMap<String, String>) -> Vec<String> {
    let mut errors = Vec::new();
    for dir in checked.values() {
        let mut files = Vec::new();
        rust_files(&root.join(dir).join("src"), &mut files);
        files.sort();
        for path in files {
            // Test modules (`tests.rs`, `*_tests.rs`) build only under `cfg(test)`, which this
            // pass does not lint either.
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if stem == "tests" || stem.ends_with("_tests") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (n, line) in text.lines().enumerate() {
                if wide_allow(line) {
                    let file = path.strip_prefix(root).unwrap_or(&path);
                    errors.push(format!(
                        "{}:{}: a module-wide allow of disallowed_methods hides platform \
                         transcendentals; allow it on the one item, with a reason",
                        file.display(),
                        n + 1
                    ));
                }
            }
        }
    }
    errors
}

fn wide_allow(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or_default();
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    (compact.starts_with("#![allow(") || compact.starts_with("#![expect("))
        && compact.contains("disallowed_methods")
}

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `cargo clippy` over `packages` (libraries and binaries, default features, no tests) with the
/// pass's config, every lint allowed but `disallowed_methods`, which warns so that one crate's
/// findings never stop its dependents being checked. Returns the JSON message stream.
fn run_clippy<'a>(
    root: &Path,
    conf: &Path,
    target_dir: Option<&Path>,
    packages: impl Iterator<Item = &'a String>,
) -> Result<String, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    if let Some(dir) = target_dir {
        cmd.env("CARGO_TARGET_DIR", dir);
    }
    cmd.current_dir(root).env("CLIPPY_CONF_DIR", conf).args([
        "clippy",
        "--quiet",
        "--message-format=json",
    ]);
    let mut any = false;
    for p in packages {
        cmd.args(["-p", p]);
        any = true;
    }
    if !any {
        return Ok(String::new());
    }
    cmd.args([
        "--",
        "-A",
        "clippy::all",
        "-W",
        "clippy::disallowed_methods",
    ]);
    let output = cmd
        .output()
        .map_err(|err| format!("det math check: cargo clippy: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let rendered: Vec<String> = stdout
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|m| m["message"]["level"] == "error")
            .map(|m| {
                m["message"]["rendered"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        return Err(format!(
            "det math check: cargo clippy failed:\n{}\n{}",
            rendered.join(""),
            stderr.trim_end()
        ));
    }
    Ok(stdout)
}

/// The `disallowed_methods` findings in a `--message-format=json` stream, sorted, each span
/// once.
pub fn parse(stream: &str) -> Vec<Finding> {
    let mut out = BTreeSet::new();
    for line in stream.lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if msg["reason"] != "compiler-message"
            || msg["message"]["code"]["code"] != "clippy::disallowed_methods"
        {
            continue;
        }
        let text = msg["message"]["message"].as_str().unwrap_or_default();
        let method = text.split('`').nth(1).unwrap_or(text).to_string();
        let Some(spans) = msg["message"]["spans"].as_array() else {
            continue;
        };
        for span in spans.iter().filter(|s| s["is_primary"] == true) {
            out.insert(Finding {
                file: span["file_name"].as_str().unwrap_or_default().to_string(),
                line: span["line_start"].as_u64().unwrap_or(0),
                column: span["column_start"].as_u64().unwrap_or(0),
                method: method.clone(),
            });
        }
    }
    out.into_iter().collect()
}

/// Every finding outside a pending file, every pending file whose count is not exact, and
/// every pending file with nothing left in it.
pub fn judge(findings: &[Finding], allow: &Allow) -> Vec<String> {
    let mut by_file: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for f in findings {
        by_file.entry(f.file.as_str()).or_default().push(f);
    }
    let pending: BTreeMap<&str, &Pending> =
        allow.pending.iter().map(|p| (p.file.as_str(), p)).collect();
    let mut errors = Vec::new();
    for (file, found) in &by_file {
        match pending.get(file) {
            None => errors.extend(found.iter().map(|f| {
                format!(
                    "{f}: a platform transcendental in shared simulation code; call euc_math::det"
                )
            })),
            Some(p) if p.calls != found.len() => {
                let list: Vec<String> = found.iter().map(|f| f.to_string()).collect();
                errors.push(format!(
                    "{file}: {} calls, but {ALLOW_FILE} counts {} for {}; {}:\n  {}",
                    found.len(),
                    p.calls,
                    p.wp,
                    if found.len() > p.calls {
                        "a new call goes through euc_math::det"
                    } else {
                        "lower the count"
                    },
                    list.join("\n  ")
                ));
            }
            Some(_) => {}
        }
    }
    for p in &allow.pending {
        if !by_file.contains_key(p.file.as_str()) {
            errors.push(format!(
                "{ALLOW_FILE}: {} has no calls left; remove its entry ({})",
                p.file, p.wp
            ));
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(file: &str, line: u64) -> Finding {
        Finding {
            file: file.into(),
            line,
            column: 1,
            method: "f32::cos".into(),
        }
    }

    fn allow(pending: &[(&str, usize)]) -> Allow {
        Allow {
            off_tick: BTreeMap::new(),
            pending: pending
                .iter()
                .map(|(file, calls)| Pending {
                    file: (*file).into(),
                    calls: *calls,
                    wp: "X-1".into(),
                    reason: "r".into(),
                })
                .collect(),
        }
    }

    #[test]
    fn findings_are_read_from_clippys_json_once_per_span() {
        let msg = r#"{"reason":"compiler-message","target":{"name":"sim"},"message":{"message":"use of a disallowed method `f32::cos`","code":{"code":"clippy::disallowed_methods"},"level":"warning","spans":[{"file_name":"crates/sim/src/lib.rs","line_start":3,"column_start":9,"is_primary":true}]}}"#;
        let other = r#"{"reason":"compiler-message","message":{"message":"x","code":{"code":"unused"},"spans":[]}}"#;
        let stream = format!("{msg}\n{msg}\n{other}\nnot json\n");
        assert_eq!(
            parse(&stream),
            vec![Finding {
                file: "crates/sim/src/lib.rs".into(),
                line: 3,
                column: 9,
                method: "f32::cos".into()
            }]
        );
    }

    #[test]
    fn a_pending_file_holds_its_exact_count() {
        let found = [finding("a/src/x.rs", 1), finding("a/src/x.rs", 2)];
        assert!(judge(&found, &allow(&[("a/src/x.rs", 2)])).is_empty());
        let more = judge(&found, &allow(&[("a/src/x.rs", 1)]));
        assert!(
            more[0].contains("a new call goes through euc_math::det"),
            "{more:?}"
        );
        let fewer = judge(&found, &allow(&[("a/src/x.rs", 3)]));
        assert!(fewer[0].contains("lower the count"), "{fewer:?}");
        let gone = judge(&[], &allow(&[("a/src/x.rs", 2)]));
        assert!(gone[0].contains("no calls left"), "{gone:?}");
        let loose = judge(&[finding("a/src/y.rs", 4)], &allow(&[]));
        assert!(
            loose[0].starts_with("a/src/y.rs:4:1: f32::cos"),
            "{loose:?}"
        );
    }

    #[test]
    fn allow_entries_must_name_checked_crates() {
        let crates: BTreeMap<String, String> =
            [("sim".to_string(), "crates/sim".to_string())].into();
        let mut a = allow(&[("crates/other/src/x.rs", 1)]);
        a.off_tick.insert("gone".into(), "r".into());
        let err = checked_crates(&crates, &a).unwrap_err();
        assert!(err.contains("off_tick names gone"), "{err}");
        assert!(err.contains("not in a checked crate"), "{err}");
        let a = allow(&[("crates/sim/src/x.rs", 1)]);
        assert_eq!(checked_crates(&crates, &a).unwrap().len(), 1);
    }

    #[test]
    fn a_module_wide_allow_is_refused_and_an_item_allow_is_not() {
        assert!(wide_allow("#![allow(clippy::disallowed_methods)]"));
        assert!(wide_allow(
            "  #![allow(clippy::disallowed_types, clippy::disallowed_methods)] // x"
        ));
        assert!(!wide_allow(
            "#[allow(clippy::disallowed_methods, reason = \"x\")]"
        ));
        assert!(!wide_allow("// #![allow(clippy::disallowed_methods)]"));
    }

    #[test]
    fn the_allow_file_parses_and_names_only_checked_crates() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let allow = read_allow(&root.join(ALLOW_FILE)).unwrap();
        let crates = crate::sides::server_safe_crates(&root).unwrap();
        checked_crates(&crates, &allow).unwrap();
    }

    /// The check end to end on a one-crate fixture workspace: `f32::cos` in a shared crate
    /// fails it, and `det::cos` passes. The fixture's `det` is its own, so the build is small.
    #[test]
    fn the_check_fails_on_f32_cos_and_passes_on_det_cos() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let dir = std::env::temp_dir().join(format!("xtask_det_math_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crates/sim/src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/sim\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("crates/sim/Cargo.toml"),
            "[package]\nname = \"sim\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [package.metadata.euc]\nside = \"shared\"\nships = true\n",
        )
        .unwrap();
        let lib = |body: &str| {
            format!(
                "pub mod det {{ pub fn cos(x: f32) -> f32 {{ 1.0 - x * x / 2.0 }} }}\n\
                 pub fn turn(x: f32) -> f32 {{ {body} }}\n\
                 #[cfg(test)]\nmod tests {{ #[test] fn t() {{ assert!(1.0f32.sin() < 1.0); }} }}\n"
            )
        };
        let crates = crate::sides::server_safe_crates(&dir).unwrap();
        assert_eq!(crates.len(), 1);
        let conf = root.join(CONF_DIR);
        let none = allow(&[]);
        let target_dir = dir.join("target");
        let target = Some(target_dir.as_path());

        std::fs::write(dir.join("crates/sim/src/lib.rs"), lib("x.cos()")).unwrap();
        let err = check_with(&dir, &conf, &crates, &none, target).unwrap_err();
        assert!(
            err.contains("crates/sim/src/lib.rs:2:") && err.contains("f32::cos"),
            "{err}"
        );
        // Counted against a WP, the same call passes.
        check_with(
            &dir,
            &conf,
            &crates,
            &allow(&[("crates/sim/src/lib.rs", 1)]),
            target,
        )
        .unwrap();

        std::fs::write(dir.join("crates/sim/src/lib.rs"), lib("det::cos(x)")).unwrap();
        let ok = check_with(&dir, &conf, &crates, &none, target).unwrap();
        assert!(ok.contains("1 crates checked"), "{ok}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
