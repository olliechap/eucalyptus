//! REND-56 (ruling condition 2, and the PR 1084 review's grep): no render or compute pass in an
//! engine crate takes a label made each frame with `format!` or `to_string`. A pass description
//! borrows its label (`Cow<'a, str>`), so a pass named at run time borrows the graph's pass name
//! (`PassContext::pass_name`) or a kept string. Pipeline and bind group labels are made when
//! those are created, not each frame, and are not checked here.
//!
//! The check reads the sources of every crate under `crates/` (`src` only): each
//! `ComputePassDesc::new(...)` argument, and the `label:` field of each `RenderPassDesc {` or
//! `ComputePassDesc {` literal.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn made_each_time(text: &str) -> bool {
    text.contains("format!(") || text.contains(".to_string()") || text.contains(".to_owned()")
}

/// The offending lines of one source: `(line number, line)`.
fn offenders(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        if let Some(start) = line.find("ComputePassDesc::new(") {
            // The argument, over up to three lines.
            let rest: String = std::iter::once(&line[start..])
                .chain(lines[at + 1..].iter().take(2).copied())
                .collect::<Vec<_>>()
                .join(" ");
            let argument = rest.split(')').next().unwrap_or("");
            if made_each_time(argument) {
                out.push((at + 1, line.trim().to_string()));
            }
        }
        if line.contains("RenderPassDesc {") || line.contains("ComputePassDesc {") {
            if line.contains("struct ") || line.contains("impl") {
                continue;
            }
            if let Some((offset, label)) = lines[at..]
                .iter()
                .take(12)
                .enumerate()
                .find(|(_, l)| l.trim_start().starts_with("label:"))
                && made_each_time(label)
            {
                out.push((at + offset + 1, label.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn no_pass_label_is_made_each_frame() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for group in std::fs::read_dir(&crates).expect("crates") {
        let group = group.expect("group").path();
        if !group.is_dir() {
            continue;
        }
        for krate in std::fs::read_dir(&group).expect("group") {
            let src = krate.expect("crate").path().join("src");
            if src.is_dir() {
                sources(&src, &mut files);
            }
        }
    }
    assert!(
        files.len() > 100,
        "found the engine's sources: {}",
        files.len()
    );
    let mut found = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("source");
        // `euc_rhi`'s own tests and the test helpers inside `src` may label as they like.
        let text = text.split("#[cfg(test)]").next().unwrap_or("");
        for (line, code) in offenders(text) {
            found.push(format!("{}:{line}: {code}", file.display()));
        }
    }
    assert!(
        found.is_empty(),
        "pass labels made each frame (borrow the pass name or a kept string):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_check_finds_a_label_made_each_frame() {
    let made = "    encoder.begin_compute_pass(&ComputePassDesc::new(format!(\"a.{i}\")));\n\
                let d = RenderPassDesc {\n    label: name.to_string().into(),\n};";
    assert_eq!(offenders(made).len(), 2, "{:?}", offenders(made));
    let borrowed = "    encoder.begin_compute_pass(&ComputePassDesc::new(ctx.pass_name()));\n\
                    let d = RenderPassDesc {\n    label: ctx.pass_name().into(),\n};";
    assert!(offenders(borrowed).is_empty());
}
