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

/// Every line that names `Command` as a word, outside a file's test modules. A test module is a
/// `#[cfg(test)]` line directly followed by `mod <name> {`, up to the `}` at that `mod` line's
/// indentation (the sources are rustfmt'd); `#[cfg(test)]` on any other item exempts nothing
/// (#446 review F1).
fn commands(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "#[cfg(test)]"
            && let Some(end) = test_module_end(&lines, i + 1)
        {
            i = end + 1;
            continue;
        }
        let line = lines[i];
        if line
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == "Command")
        {
            found.push((i + 1, line.trim().to_string()));
        }
        i += 1;
    }
    found
}

/// When `lines[at]` opens an inline module (`mod <name> {`, maybe `pub`), the index of its closing
/// `}`; `None`, so nothing is exempt, when the module's end is not a lone `}`.
fn test_module_end(lines: &[&str], at: usize) -> Option<usize> {
    let line = *lines.get(at)?;
    let indent = &line[..line.len() - line.trim_start().len()];
    let rest = line.trim_start();
    let rest = rest
        .strip_prefix("pub(crate) ")
        .or_else(|| rest.strip_prefix("pub "))
        .unwrap_or(rest);
    let name = rest.strip_prefix("mod ")?.strip_suffix(" {")?;
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    // The module ends at the first later non-blank line indented no deeper than its `mod` line;
    // it is a test module only if that line, without a `//` comment, is its closing brace
    // (#446 delta D1: `} // mod tests` must not run on to a later `}`).
    let end = (at + 1..lines.len()).find(|&j| {
        let l = lines[j];
        !l.trim().is_empty() && l.len() - l.trim_start().len() <= indent.len()
    })?;
    let code = lines[end].split("//").next().unwrap_or_default().trim_end();
    (code == format!("{indent}}}")).then_some(end)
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
    let text = "use std::process::Command;\nfn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() { Command::new(\"git\"); }\n}\n";
    assert_eq!(
        commands(text),
        [(1, "use std::process::Command;".to_string())]
    );
    assert!(commands("let c = CommandLine::new();").is_empty());
}

#[test]
fn a_cfg_test_on_one_item_exempts_only_a_test_module() {
    // #446 F1: a `#[cfg(test)]` on a `use` or a function exempts nothing after it.
    let on_a_use = "#[cfg(test)]\nuse std::fmt;\nfn f() { std::process::Command::new(\"x\"); }\n";
    assert_eq!(commands(on_a_use).len(), 1, "{:?}", commands(on_a_use));
    let on_a_fn = "#[cfg(test)]\nfn t() {}\nfn f() { Command::new(\"x\"); }\n";
    assert_eq!(commands(on_a_fn).len(), 1);
    // A test module ends at its own closing brace: code after it is read again.
    let after = "#[cfg(test)]\nmod tests {\n    fn g() { Command::new(\"a\"); }\n}\nfn f() { Command::new(\"b\"); }\n";
    assert_eq!(
        commands(after),
        [(5, "fn f() { Command::new(\"b\"); }".to_string())]
    );
    // A nested module's brace does not end it early.
    let nested = "#[cfg(test)]\nmod tests {\n    mod inner {\n    }\n    fn g() { Command::new(\"a\"); }\n}\n";
    assert!(commands(nested).is_empty(), "{:?}", commands(nested));
    // A comment after the closing brace still ends the module there (#446 delta D1).
    let commented = "#[cfg(test)]\nmod tests {\n    fn g() {}\n} // mod tests\n\nfn f() {\n    Command::new(\"x\");\n}\n";
    assert_eq!(
        commands(commented),
        [(7, "Command::new(\"x\");".to_string())]
    );
    // A test module kept in its own file (`mod tests;`) exempts nothing here.
    let out_of_line = "#[cfg(test)]\nmod tests;\nfn f() { Command::new(\"x\"); }\n";
    assert_eq!(commands(out_of_line).len(), 1);
}
