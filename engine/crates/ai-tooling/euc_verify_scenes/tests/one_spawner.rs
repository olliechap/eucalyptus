//! MCP-23, C4 as amended by the PR 2 layering addendum (L3): `euc_verify_scenes::process` is the
//! one launcher of session children. Outside it, no source of `euc_engine_mcp`,
//! `euc_verify_bots` or `euc_verify_scenes` names `std::process::Command`, tests excepted (a
//! file's `#[cfg(test)]` module and the crates' `tests/` directories, which start helper hosts and
//! kill children to test cleanup).

use std::path::{Path, PathBuf};

/// The crates whose sources must not build a `Command`, from this crate's directory.
const CRATES: [&str; 3] = ["euc_engine_mcp", "euc_verify_bots", "euc_verify_scenes"];

/// The one file allowed to.
const LAUNCHER: &str = "euc_verify_scenes/src/process.rs";

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every line, before the file's `#[cfg(test)]`, that names `Command` as a word.
fn commands(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .take_while(|line| line.trim() != "#[cfg(test)]")
        .enumerate()
        .filter(|(_, line)| {
            line.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|word| word == "Command")
        })
        .map(|(i, line)| (i + 1, line.trim().to_string()))
        .collect()
}

#[test]
fn no_session_child_is_started_outside_the_launcher() {
    let ai_tooling = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    let mut files = 0;
    for krate in CRATES {
        let mut paths = Vec::new();
        sources(&ai_tooling.join(krate).join("src"), &mut paths);
        for path in paths {
            let shown = path
                .strip_prefix(&ai_tooling)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if shown == LAUNCHER {
                assert!(
                    !commands(&std::fs::read_to_string(&path).unwrap()).is_empty(),
                    "the launcher no longer builds a Command: is this check still looking at it?"
                );
                continue;
            }
            files += 1;
            for (line, text) in commands(&std::fs::read_to_string(&path).unwrap()) {
                found.push(format!("{shown}:{line}: {text}"));
            }
        }
    }
    assert!(files > 20, "only {files} source files were read");
    assert!(
        found.is_empty(),
        "a std::process::Command outside {LAUNCHER} (MCP-23 C4, L3):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_check_sees_a_command_and_skips_test_modules() {
    let text = "use std::process::Command;\nfn f() {}\n#[cfg(test)]\nmod tests { fn g() { Command::new(\"git\"); } }\n";
    assert_eq!(
        commands(text),
        [(1, "use std::process::Command;".to_string())]
    );
    assert!(commands("let c = CommandLine::new();").is_empty());
}
