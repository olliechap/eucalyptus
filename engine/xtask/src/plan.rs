//! The build plan: every work package in `docs/game-engine/build/`, read from the metadata row under
//! its heading (format: `docs/game-engine/build/README.md`, "Work package format").
//!
//! `check` refuses duplicate ids, unknown milestones, sizes or statuses, dependencies that do not
//! exist or sit in a later milestone, and cycles. `ready` lists the `todo` packages whose
//! dependencies are all `done`. `json` writes the plan for the Gantt chart.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The build specs, relative to the project root.
pub const BUILD_DIR: &str = "docs/game-engine/build";

/// Milestones in build order.
pub const MILESTONES: &[&str] = &["M0", "M1", "P3a", "P3b", "P4", "P5", "P6", "P7"];

/// Sizes and their agent-days.
pub const SIZES: &[(&str, f32)] = &[("XS", 0.5), ("S", 1.0), ("M", 2.0), ("L", 4.0), ("XL", 8.0)];

#[derive(Clone, Debug, PartialEq)]
pub struct WorkPackage {
    pub id: String,
    pub title: String,
    /// The build spec, relative to the build folder, such as `core/ecs.md`.
    pub spec: String,
    pub milestone: String,
    pub size: String,
    pub depends: Vec<String>,
    pub status: String,
    /// True when the package has only Scope and Spec (an outline to expand later).
    pub outline: bool,
}

impl WorkPackage {
    pub fn days(&self) -> f32 {
        SIZES
            .iter()
            .find(|(s, _)| *s == self.size)
            .map_or(0.0, |(_, d)| *d)
    }

    pub fn milestone_rank(&self) -> usize {
        MILESTONES
            .iter()
            .position(|m| *m == self.milestone)
            .unwrap_or(usize::MAX)
    }

    pub fn is_done(&self) -> bool {
        self.status == "done"
    }
}

/// Reads every build spec under `<root>/docs/game-engine/build`, in path order.
pub fn load(root: &Path) -> Result<Vec<WorkPackage>, String> {
    let dir = root.join(BUILD_DIR);
    let mut files = Vec::new();
    collect(&dir, &mut files).map_err(|err| format!("{}: {err}", dir.display()))?;
    files.sort();
    let mut packages = Vec::new();
    for file in files {
        if file.file_name().is_some_and(|name| name == "README.md") {
            continue;
        }
        let text = fs::read_to_string(&file).map_err(|err| format!("{}: {err}", file.display()))?;
        let spec = file
            .strip_prefix(&dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        packages.extend(parse(&spec, &text)?);
    }
    Ok(packages)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    Ok(())
}

/// Parses the work packages in one build spec. A package is a `### <ID> <title>` heading whose id
/// looks like `ECS-03`, followed by the metadata table.
pub fn parse(spec: &str, text: &str) -> Result<Vec<WorkPackage>, String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut packages: Vec<WorkPackage> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(rest) = lines[i].strip_prefix("### ") else {
            i += 1;
            continue;
        };
        let (id, title) = rest.split_once(' ').unwrap_or((rest, ""));
        if !is_id(id) {
            i += 1;
            continue;
        }
        let at = format!("{spec}:{}", i + 1);
        // The metadata table: header, separator, one row, within the next few lines.
        let header = (i + 1..lines.len().min(i + 4))
            .find(|&j| lines[j].trim_start().starts_with("| Milestone"))
            .ok_or_else(|| format!("{at}: {id} has no metadata table under its heading"))?;
        let row = lines
            .get(header + 2)
            .ok_or_else(|| format!("{at}: {id}'s metadata table has no row"))?;
        let cells: Vec<&str> = row
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cells.len() != 4 {
            return Err(format!(
                "{at}: {id}'s metadata row needs 4 cells (Milestone, Size, Depends on, Status)"
            ));
        }
        let depends = if cells[2] == "—" || cells[2] == "-" || cells[2].is_empty() {
            Vec::new()
        } else {
            cells[2].split(',').map(|d| d.trim().to_string()).collect()
        };
        // An outline has a **Scope.** paragraph before the next heading.
        let next_heading = (header + 3..lines.len())
            .find(|&j| lines[j].starts_with("#"))
            .unwrap_or(lines.len());
        let outline = lines[header + 3..next_heading]
            .iter()
            .any(|line| line.starts_with("**Scope.**"));
        packages.push(WorkPackage {
            id: id.to_string(),
            title: title.trim().to_string(),
            spec: spec.to_string(),
            milestone: cells[0].to_string(),
            size: cells[1].to_string(),
            depends,
            status: cells[3].to_string(),
            outline,
        });
        i = header + 3;
    }
    Ok(packages)
}

fn is_id(id: &str) -> bool {
    let Some((prefix, number)) = id.split_once('-') else {
        return false;
    };
    !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_uppercase())
        && number.len() == 2
        && number.chars().all(|c| c.is_ascii_digit())
}

fn status_ok(status: &str) -> bool {
    matches!(status, "todo" | "doing" | "review" | "done")
        || status
            .strip_prefix("blocked:")
            .is_some_and(|why| !why.trim().is_empty())
}

/// Every problem in the plan, or none.
pub fn check(packages: &[WorkPackage]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut by_id: BTreeMap<&str, &WorkPackage> = BTreeMap::new();
    let mut prefix_spec: BTreeMap<&str, &str> = BTreeMap::new();
    for wp in packages {
        if let Some(first) = by_id.insert(&wp.id, wp) {
            problems.push(format!(
                "{} is defined twice ({} and {})",
                wp.id, first.spec, wp.spec
            ));
        }
        let prefix = wp.id.split('-').next().unwrap_or_default();
        if let Some(spec) = prefix_spec.insert(prefix, &wp.spec) {
            if spec != wp.spec {
                problems.push(format!("prefix {prefix} is used in {spec} and {}", wp.spec));
            }
        }
        if wp.milestone_rank() == usize::MAX {
            problems.push(format!(
                "{} ({}): milestone {:?} is not one of {}",
                wp.id,
                wp.spec,
                wp.milestone,
                MILESTONES.join(", ")
            ));
        }
        if !SIZES.iter().any(|(s, _)| *s == wp.size) {
            problems.push(format!(
                "{} ({}): size {:?} is not XS, S, M, L or XL",
                wp.id, wp.spec, wp.size
            ));
        }
        if !status_ok(&wp.status) {
            problems.push(format!(
                "{} ({}): status {:?} is not todo, doing, review, done or blocked: <reason>",
                wp.id, wp.spec, wp.status
            ));
        }
    }
    for wp in packages {
        for dep in &wp.depends {
            match by_id.get(dep.as_str()) {
                None => problems.push(format!(
                    "{} ({}) depends on {dep}, which no build spec defines",
                    wp.id, wp.spec
                )),
                Some(other) if other.milestone_rank() > wp.milestone_rank() => {
                    problems.push(format!(
                        "{} ({}) is in {} but depends on {dep}, which is in the later {}",
                        wp.id, wp.spec, wp.milestone, other.milestone
                    ))
                }
                Some(_) => {}
            }
        }
    }
    if let Some(cycle) = find_cycle(packages) {
        problems.push(format!("dependency cycle: {}", cycle.join(" -> ")));
    }
    problems
}

fn find_cycle(packages: &[WorkPackage]) -> Option<Vec<String>> {
    let deps: BTreeMap<&str, Vec<&str>> = packages
        .iter()
        .map(|wp| {
            (
                wp.id.as_str(),
                wp.depends.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    // 0 = unseen, 1 = on the stack, 2 = finished.
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack: Vec<&str> = Vec::new();
    fn visit<'a>(
        id: &'a str,
        deps: &BTreeMap<&'a str, Vec<&'a str>>,
        state: &mut BTreeMap<&'a str, u8>,
        stack: &mut Vec<&'a str>,
    ) -> Option<Vec<String>> {
        match state.get(id) {
            Some(2) => return None,
            Some(1) => {
                let start = stack.iter().position(|s| *s == id).unwrap_or(0);
                let mut cycle: Vec<String> = stack[start..].iter().map(|s| s.to_string()).collect();
                cycle.push(id.to_string());
                return Some(cycle);
            }
            _ => {}
        }
        state.insert(id, 1);
        stack.push(id);
        for dep in deps.get(id).into_iter().flatten() {
            if deps.contains_key(dep) {
                if let Some(cycle) = visit(dep, deps, state, stack) {
                    return Some(cycle);
                }
            }
        }
        stack.pop();
        state.insert(id, 2);
        None
    }
    for id in deps.keys() {
        if let Some(cycle) = visit(id, &deps, &mut state, &mut stack) {
            return Some(cycle);
        }
    }
    None
}

/// The `todo` packages whose dependencies are all `done`, in milestone then id order.
pub fn ready(packages: &[WorkPackage]) -> Vec<&WorkPackage> {
    let done: BTreeSet<&str> = packages
        .iter()
        .filter(|wp| wp.is_done())
        .map(|wp| wp.id.as_str())
        .collect();
    let mut out: Vec<&WorkPackage> = packages
        .iter()
        .filter(|wp| wp.status == "todo" && wp.depends.iter().all(|d| done.contains(d.as_str())))
        .collect();
    out.sort_by(|a, b| (a.milestone_rank(), &a.id).cmp(&(b.milestone_rank(), &b.id)));
    out
}

/// A table of packages and agent-days per milestone, by status.
pub fn summary(packages: &[WorkPackage]) -> String {
    let mut out =
        String::from("milestone   WPs  outline  days    todo  doing  review  done  blocked\n");
    let mut total_days = 0.0;
    for milestone in MILESTONES {
        let in_m: Vec<&WorkPackage> = packages
            .iter()
            .filter(|wp| wp.milestone == *milestone)
            .collect();
        let days: f32 = in_m.iter().map(|wp| wp.days()).sum::<f32>() + 0.0;
        total_days += days;
        let count = |s: &str| in_m.iter().filter(|wp| wp.status == s).count();
        let blocked = in_m
            .iter()
            .filter(|wp| wp.status.starts_with("blocked"))
            .count();
        let outline = in_m.iter().filter(|wp| wp.outline).count();
        out.push_str(&format!(
            "{milestone:<10} {:>4}  {outline:>7}  {days:>6.1}  {:>4}  {:>5}  {:>6}  {:>4}  {blocked:>7}\n",
            in_m.len(),
            count("todo"),
            count("doing"),
            count("review"),
            count("done"),
        ));
    }
    out.push_str(&format!(
        "total      {:>4}           {total_days:>6.1} agent-days\n",
        packages.len()
    ));
    out
}

/// The plan as JSON: one object per package.
pub fn to_json(packages: &[WorkPackage]) -> String {
    let mut out = String::from("[\n");
    for (i, wp) in packages.iter().enumerate() {
        let depends: Vec<String> = wp.depends.iter().map(|d| json_str(d)).collect();
        out.push_str(&format!(
            "  {{\"id\":{},\"title\":{},\"spec\":{},\"milestone\":{},\"size\":{},\"days\":{},\"depends\":[{}],\"status\":{},\"outline\":{}}}{}\n",
            json_str(&wp.id),
            json_str(&wp.title),
            json_str(&wp.spec),
            json_str(&wp.milestone),
            json_str(&wp.size),
            wp.days(),
            depends.join(","),
            json_str(&wp.status),
            wp.outline,
            if i + 1 < packages.len() { "," } else { "" }
        ));
    }
    out.push(']');
    out
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# X\n\n### ECS-01 First thing\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| M0 | S | — | done |\n\n**Goal.** Something.\n\n### ECS-02 Second `thing`\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| M1 | L | ECS-01 | todo |\n\n### ECS-03 Later\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P4 | XL | ECS-02, ECS-01 | todo |\n\n**Scope.** Later work.\n\n**Spec.** Somewhere.\n\n### Not a package\n";

    #[test]
    fn parses_packages_and_outlines() {
        let wps = parse("core/ecs.md", SPEC).unwrap();
        assert_eq!(wps.len(), 3);
        assert_eq!(wps[1].title, "Second `thing`");
        assert_eq!(wps[1].depends, vec!["ECS-01"]);
        assert_eq!(wps[2].depends, vec!["ECS-02", "ECS-01"]);
        assert!(!wps[0].outline);
        assert!(wps[2].outline);
        assert_eq!(wps[2].days(), 8.0);
        assert!(check(&wps).is_empty(), "{:?}", check(&wps));
    }

    #[test]
    fn ready_needs_done_dependencies() {
        let wps = parse("core/ecs.md", SPEC).unwrap();
        let ids: Vec<&str> = ready(&wps).iter().map(|wp| wp.id.as_str()).collect();
        assert_eq!(ids, vec!["ECS-02"]);
    }

    #[test]
    fn check_finds_problems() {
        let mut wps = parse("core/ecs.md", SPEC).unwrap();
        wps[0].depends = vec!["ECS-03".into(), "NOPE-01".into()];
        wps[1].status = "started".into();
        wps[2].size = "XXL".into();
        let problems = check(&wps).join("\n");
        assert!(problems.contains("NOPE-01, which no build spec defines"));
        assert!(problems.contains("depends on ECS-03, which is in the later P4"));
        assert!(problems.contains("status \"started\""));
        assert!(problems.contains("size \"XXL\""));
        assert!(problems.contains("dependency cycle"));
    }

    #[test]
    fn missing_table_is_an_error() {
        let err = parse("a.md", "### ABC-01 Title\n\nNo table here.\n").unwrap_err();
        assert!(err.contains("ABC-01 has no metadata table"));
    }

    #[test]
    fn json_escapes() {
        let wps = parse("core/ecs.md", SPEC).unwrap();
        let json = to_json(&wps);
        assert!(json.starts_with("[\n  {\"id\":\"ECS-01\""));
        assert!(json.contains("\"depends\":[\"ECS-02\",\"ECS-01\"]"));
        assert_eq!(json_str("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn the_repository_plan_is_valid() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let wps = load(&root).unwrap();
        assert!(!wps.is_empty());
        let problems = check(&wps);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
