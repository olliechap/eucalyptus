//! `xtask check-deps`' bench guard check (VER-26): every benchmark takes
//! `euc_verify_harness::bench::exclusive()`, so no two benches time at once. `record` panics
//! without the guard, but only when a bench runs, and `xtask ci` never runs the ignored benches;
//! this check finds a missing guard from the source, before the nightly perf gate does.
//!
//! A benchmark is a `#[test]` function named `bench_*` or `measure_*`, or any `#[test]` whose
//! body calls `bench::measure` or `bench::record` or imports them. Its body must call
//! `bench::exclusive()` (or `exclusive()` inside the harness).

use std::path::Path;

/// Checks every `.rs` file under `crates`. Returns how many benchmarks take the guard, or every
/// one that does not, as `path:line name`.
pub fn check_bench_guards(crates: &Path) -> Result<usize, String> {
    let mut files = Vec::new();
    collect(crates, &mut files).map_err(|err| format!("bench guard check: {err}"))?;
    files.sort();
    let mut guarded = 0;
    let mut missing = Vec::new();
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|err| format!("{}: {err}", file.display()))?;
        for bench in benches(&text) {
            if bench.guarded {
                guarded += 1;
            } else {
                let shown = file.strip_prefix(crates).unwrap_or(&file);
                missing.push(format!(
                    "engine/crates/{}:{} {}",
                    shown.display(),
                    bench.line,
                    bench.name
                ));
            }
        }
    }
    if missing.is_empty() {
        Ok(guarded)
    } else {
        Err(format!(
            "bench guard check failed: these benchmarks do not take \
             euc_verify_harness::bench::exclusive() (VER-26); start each with \
             `let _alone = euc_verify_harness::bench::exclusive();`\n  {}",
            missing.join("\n  ")
        ))
    }
}

fn collect(dir: &Path, files: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if entry.file_type()?.is_dir() {
            if name != "target" && name != ".git" {
                collect(&path, files)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// One benchmark found in a file.
#[derive(Debug, PartialEq)]
struct Bench {
    name: String,
    /// 1-based line of its `fn`.
    line: usize,
    guarded: bool,
}

/// The benchmarks in one file's text.
fn benches(text: &str) -> Vec<Bench> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(name) = fn_name(line) else {
            continue;
        };
        if !is_test(&lines[..i]) {
            continue;
        }
        let body = body_from(&lines[i..]);
        let named = name.starts_with("bench_") || name.starts_with("measure_");
        let records = body.contains("bench::measure")
            || body.contains("bench::record")
            || body.contains("bench::{");
        if named || records {
            found.push(Bench {
                name: name.to_string(),
                line: i + 1,
                guarded: body.contains("exclusive()"),
            });
        }
    }
    found
}

/// The name of a function a line declares.
fn fn_name(line: &str) -> Option<&str> {
    let rest = line.trim_start();
    let rest = rest.strip_prefix("pub ").unwrap_or(rest);
    let rest = rest.strip_prefix("async ").unwrap_or(rest);
    let rest = rest.strip_prefix("fn ")?;
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    Some(&rest[..end])
}

/// Whether the attribute block just above a function holds `#[test]`.
fn is_test(above: &[&str]) -> bool {
    for line in above.iter().rev() {
        let line = line.trim();
        if line.starts_with("#[") || line.starts_with("//") || line.ends_with(")]") {
            if line == "#[test]" {
                return true;
            }
            continue;
        }
        return false;
    }
    false
}

/// The text from a `fn` line to the brace that closes its body.
fn body_from(lines: &[&str]) -> String {
    let mut depth = 0i32;
    let mut started = false;
    let mut body = String::new();
    for line in lines {
        body.push_str(line);
        body.push('\n');
        for c in line.chars() {
            match c {
                '{' => {
                    depth += 1;
                    started = true;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        if started && depth <= 0 {
            break;
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bench_without_the_guard_is_found() {
        let text = r#"
#[test]
#[ignore = "a benchmark"]
#[allow(clippy::disallowed_methods)] // wall clock
fn bench_missing() {
    bench::record("x", &[1.0]);
}

/// Has it.
#[test]
#[ignore = "a benchmark"]
fn bench_guarded() {
    let _alone = euc_verify_harness::bench::exclusive();
    work();
}

#[test]
#[ignore = "a benchmark"]
fn contact_cost() {
    use euc_verify_harness::bench::measure;
    measure("y", || {});
}

#[test]
fn measure_helper_test() {
    if true { inner(); }
}

#[test]
fn an_ordinary_test() {
    assert!(true);
}

fn bench_helper_not_a_test() {
    bench::record("z", &[]);
}
"#;
        let found = benches(text);
        let names: Vec<(&str, bool)> = found.iter().map(|b| (b.name.as_str(), b.guarded)).collect();
        assert_eq!(
            names,
            [
                ("bench_missing", false),
                ("bench_guarded", true),
                ("contact_cost", false),
                ("measure_helper_test", false),
            ]
        );
        assert_eq!(found[0].line, 5);
    }

    #[test]
    fn the_workspace_benches_all_take_the_guard() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates");
        match check_bench_guards(&crates) {
            Ok(count) => {
                println!("{count} benchmarks take the guard");
                assert!(count > 100, "only {count} benches found");
            }
            Err(err) => panic!("{err}"),
        }
    }
}
