//! The build plan: every work package in `docs/game-engine/build/`, read from the metadata row under
//! its heading (format: `docs/game-engine/build/README.md`, "Work package format").
//!
//! `check` refuses duplicate ids, unknown milestones, sizes or statuses, dependencies that do not
//! exist or sit in a later milestone, cycles, and a `done` package with a dependency that is not
//! `done`. `ready` lists the `todo` packages whose dependencies are all `done`; `ready_provisional`
//! also counts a dependency at `review` on `origin/main` (AGENT-15), and `accept_order` lists the
//! `review` packages for a person to mark `done`. `json` writes the plan for the Gantt chart.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The build specs, relative to the project root.
pub const BUILD_DIR: &str = "docs/game-engine/build";

/// Milestones in build order.
pub const MILESTONES: &[&str] = &[
    "M0", "M1", "P3a", "P3c", "P3b", "P4", "P4m", "P4w", "P5", "P6", "P7",
];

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
    /// The person-only checks in the package's `Still open:` list: its `- Person check:` bullets.
    pub person_checks: Vec<String>,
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
    let fenced = fences(spec, &lines)?;
    let mut packages: Vec<WorkPackage> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(rest) = lines[i].strip_prefix("### ").filter(|_| !fenced[i]) else {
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
        // The body runs to the next heading outside a code fence, so a `#[derive]` line in a
        // fenced block does not end it. An outline has a **Scope.** paragraph in it.
        let next_heading = (header + 3..lines.len())
            .find(|&j| !fenced[j] && lines[j].starts_with("#"))
            .unwrap_or(lines.len());
        let body = &lines[header + 3..next_heading];
        let outline = body.iter().any(|line| line.starts_with("**Scope.**"));
        packages.push(WorkPackage {
            id: id.to_string(),
            title: title.trim().to_string(),
            spec: spec.to_string(),
            milestone: cells[0].to_string(),
            size: cells[1].to_string(),
            depends,
            status: cells[3].to_string(),
            outline,
            person_checks: person_checks(body),
        });
        i = header + 3;
    }
    Ok(packages)
}

/// Which lines are part of a fenced code block, fence lines included. As in CommonMark, a fence
/// opens with three or more backticks or tildes (indented at most three spaces, with an optional
/// info string) and closes with a run of the same character at least as long and nothing after it.
/// A fence that runs into a work package heading, or to the end of the file, is an error, so a
/// missing close cannot swallow the rest of it.
fn fences(spec: &str, lines: &[&str]) -> Result<Vec<bool>, String> {
    let mut fenced = vec![false; lines.len()];
    // The open fence: its character, length and line.
    let mut open: Option<(char, usize, usize)> = None;
    for (j, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start_matches(' ');
        let run = |c: char| trimmed.chars().take_while(|&x| x == c).count();
        let indent_ok = line.len() - trimmed.len() <= 3;
        match open {
            None => {
                for c in ['`', '~'] {
                    let n = run(c);
                    // A backtick fence's info string has no backticks.
                    if indent_ok && n >= 3 && (c == '~' || !trimmed[n..].contains('`')) {
                        open = Some((c, n, j));
                        break;
                    }
                }
                fenced[j] = open.is_some();
            }
            Some((c, n, at)) => {
                fenced[j] = true;
                // A work package heading inside a fence means a fence was left open above it.
                if let Some(id) = line
                    .strip_prefix("### ")
                    .and_then(|rest| rest.split(' ').next())
                    .filter(|id| is_id(id))
                {
                    return Err(format!(
                        "{spec}:{}: the {} code fence opened here runs into {id}'s heading at line {}",
                        at + 1,
                        c.to_string().repeat(n),
                        j + 1
                    ));
                }
                let m = run(c);
                if indent_ok && m >= n && trimmed[m..].trim().is_empty() {
                    open = None;
                }
            }
        }
    }
    match open {
        Some((c, n, j)) => Err(format!(
            "{spec}:{}: the {} code fence opened here is never closed",
            j + 1,
            c.to_string().repeat(n)
        )),
        None => Ok(fenced),
    }
}

/// The person-only checks in a package's body, without their prefix, each with its indented
/// continuation lines. Three forms count (AGENT-23):
/// - the `- Person check: ` bullets of a `Still open:` list, which may start after a blank line
///   (`Still open:`, a blank line, then the bullets) or be a `- Still open:` bullet whose sibling
///   bullets carry on the list;
/// - every bullet of a bare `Person check:` list, up to the next blank line or heading.
///
/// A bullet whose leading parenthetical marks it met, decided or carried (`(Delegated, Decision
/// Maker, 2026-11-28: carried to VER-23, …)`) is closed and does not count. Nothing else counts,
/// whatever its words.
fn person_checks(body: &[&str]) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq)]
    enum List {
        None,
        /// A `Still open:` list: only its `- Person check:` bullets count.
        StillOpen,
        /// A bare `Person check:` list: every bullet counts.
        Checks,
    }
    let mut items: Vec<String> = Vec::new();
    let mut list = List::None;
    // Whether the list has had a bullet yet: blank lines before the first one keep it open.
    let mut started = false;
    let mut in_check = false;
    for line in body {
        if let Some(rest) = line.strip_prefix("Still open:") {
            list = List::StillOpen;
            started = !rest.trim().is_empty();
            in_check = false;
        } else if line.trim_end() == PERSON_CHECK {
            list = List::Checks;
            started = false;
            in_check = false;
        } else if let Some(item) = line.strip_prefix("- ") {
            in_check = false;
            if item.starts_with("Still open:") {
                list = List::StillOpen;
                started = true;
                continue;
            }
            let check = match list {
                List::None => None,
                List::StillOpen => item.strip_prefix(PERSON_CHECK),
                List::Checks => Some(item),
            };
            started |= list != List::None;
            if let Some(check) = check {
                items.push(check.trim().to_string());
                in_check = true;
            }
        } else if line.starts_with("  ") && list != List::None {
            if let Some(last) = items.last_mut().filter(|_| in_check) {
                last.push(' ');
                last.push_str(line.trim());
            }
        } else if line.trim().is_empty() && list != List::None && !started {
            // `Still open:` or `Person check:`, then a blank line, then the bullets.
        } else {
            list = List::None;
            in_check = false;
        }
    }
    items.retain(|check| !is_closed(check));
    items
}

/// Whether a check's leading parenthetical marks it met, decided or carried, as a done ruling
/// writes it: `(Delegated, Decision Maker, 2026-11-28: met, …)`.
fn is_closed(check: &str) -> bool {
    let Some(rest) = check.strip_prefix('(') else {
        return false;
    };
    // The parenthetical, to its matching close.
    let mut depth = 1;
    let end = rest
        .char_indices()
        .find(|&(_, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map_or(rest.len(), |(i, _)| i);
    let Some((_, verdict)) = rest[..end].split_once(':') else {
        return false;
    };
    verdict
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| ["met", "decided", "carried"].contains(&word.to_lowercase().as_str()))
}

/// The marker that starts a person-only check's bullet in a `Still open:` list.
pub const PERSON_CHECK: &str = "Person check:";

/// The plan as merged at a ref: where `--allow-review` reads every status.
#[derive(Clone, Debug)]
pub struct Merged {
    pub git_ref: String,
    /// The ref's short commit id and commit date (`YYYY-MM-DD`).
    pub sha: String,
    pub date: String,
    pub packages: Vec<WorkPackage>,
}

impl Merged {
    /// "origin/main at 40d59d1f (2026-10-29)".
    pub fn describe(&self) -> String {
        format!("{} at {} ({})", self.git_ref, self.sha, self.date)
    }
}

/// Reads every build spec as it stands at `git_ref` (such as `origin/main`) in the repository at
/// `root`, through `git show`, so a status that exists only on an unmerged branch never counts.
pub fn load_at_ref(root: &Path, git_ref: &str) -> Result<Merged, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .map_err(|err| format!("could not run git: {err}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    };
    let commit = format!("{git_ref}^{{commit}}");
    if git(&["rev-parse", "--verify", "--quiet", &commit]).is_err() {
        let fetch = git_ref
            .strip_prefix("origin/")
            .map_or_else(String::new, |branch| {
                format!("; run `git fetch origin {branch}`")
            });
        return Err(format!("{git_ref} is not a commit here{fetch}"));
    }
    let stamp = git(&["log", "-1", "--format=%h %cs", "--abbrev=8", &commit])?;
    let (sha, date) = stamp.trim().split_once(' ').unwrap_or((stamp.trim(), ""));
    let listing = git(&["ls-tree", "-r", "--name-only", git_ref, "--", BUILD_DIR])?;
    let mut files: Vec<&str> = listing
        .lines()
        .filter(|path| path.ends_with(".md") && !path.ends_with("/README.md"))
        .collect();
    files.sort();
    let mut packages = Vec::new();
    for file in files {
        let text = git(&["show", &format!("{git_ref}:{file}")])?;
        let spec = file
            .strip_prefix(BUILD_DIR)
            .unwrap_or(file)
            .trim_start_matches('/');
        packages.extend(parse(spec, &text)?);
    }
    Ok(Merged {
        git_ref: git_ref.to_string(),
        sha: sha.to_string(),
        date: date.to_string(),
        packages,
    })
}

fn is_id(id: &str) -> bool {
    let Some((prefix, number)) = id.split_once('-') else {
        return false;
    };
    // Two digits, then an optional lowercase letter for a WP split in parts (ANIM-20a, ISO-07b).
    let digits = number
        .strip_suffix(|c: char| c.is_ascii_lowercase())
        .unwrap_or(number);
    !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_uppercase())
        && digits.len() == 2
        && digits.chars().all(|c| c.is_ascii_digit())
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
        if let Some(spec) = prefix_spec.insert(prefix, &wp.spec)
            && spec != wp.spec
        {
            problems.push(format!("prefix {prefix} is used in {spec} and {}", wp.spec));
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
            if wp.is_done()
                && let Some(other) = by_id.get(dep.as_str())
                && !other.is_done()
            {
                problems.push(format!(
                    "{} ({}) is done but depends on {dep}, which is `{}`",
                    wp.id, wp.spec, other.status
                ));
            }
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
            if deps.contains_key(dep)
                && let Some(cycle) = visit(dep, deps, state, stack)
            {
                return Some(cycle);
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

/// A package that can start on dependencies some of which are only at `review` on the ref.
#[derive(Clone, Debug)]
pub struct ProvisionalReady<'a> {
    pub wp: &'a WorkPackage,
    /// The dependencies at `review` on the ref.
    pub provisional: Vec<&'a WorkPackage>,
    /// The open person-only checks to carry forward: `(WP id, check)` from each provisional
    /// dependency and every ancestor of it that is not `done` on the ref.
    pub checks: Vec<(String, String)>,
}

/// Whether package `id` can start under `--allow-review`, with every status read from the ref
/// (`merged`): it must be `todo` there, and `todo` in the working tree (`packages`) if it is there,
/// so a branch that has started it drops it; every dependency must be `done` or `review` there.
/// `Err` says why not.
pub fn provisional_ready<'a>(
    packages: &[WorkPackage],
    merged: &'a Merged,
    id: &str,
) -> Result<ProvisionalReady<'a>, String> {
    let at = &merged.git_ref;
    let there: BTreeMap<&str, &WorkPackage> = merged
        .packages
        .iter()
        .map(|wp| (wp.id.as_str(), wp))
        .collect();
    let wp = *there
        .get(id)
        .ok_or_else(|| format!("{id} is not a work package on {at}"))?;
    if wp.status != "todo" {
        return Err(format!(
            "{id} is `{}` on {at}, not ready to start",
            wp.status
        ));
    }
    if let Some(here) = packages.iter().find(|p| p.id == id)
        && here.status != "todo"
    {
        return Err(format!(
            "{id} is `{}` here, not ready to start",
            here.status
        ));
    }
    let mut waiting = Vec::new();
    let mut provisional = Vec::new();
    for dep in &wp.depends {
        match there.get(dep.as_str()) {
            Some(d) if d.is_done() => {}
            Some(d) if d.status == "review" => provisional.push(*d),
            Some(d) => waiting.push(format!("{dep} (`{}` on {at})", d.status)),
            None => waiting.push(format!("{dep} (not on {at})")),
        }
    }
    if !waiting.is_empty() {
        return Err(format!("{id} waits on {}", waiting.join(", ")));
    }
    // Person checks from each provisional dependency and its ancestors that are not done.
    let mut checks = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut stack: Vec<&WorkPackage> = provisional.iter().rev().copied().collect();
    while let Some(next) = stack.pop() {
        if next.is_done() || !seen.insert(&next.id) {
            continue;
        }
        for check in &next.person_checks {
            checks.push((next.id.clone(), check.clone()));
        }
        for dep in next.depends.iter().rev() {
            if let Some(d) = there.get(dep.as_str()) {
                stack.push(d);
            }
        }
    }
    Ok(ProvisionalReady {
        wp,
        provisional,
        checks,
    })
}

/// Every package `provisional_ready` lets start, in milestone then id order.
pub fn ready_provisional<'a>(
    packages: &[WorkPackage],
    merged: &'a Merged,
) -> Vec<ProvisionalReady<'a>> {
    let mut out: Vec<ProvisionalReady> = merged
        .packages
        .iter()
        .filter(|wp| wp.status == "todo")
        .filter_map(|wp| provisional_ready(packages, merged, &wp.id).ok())
        .collect();
    out.sort_by(|a, b| (a.wp.milestone_rank(), &a.wp.id).cmp(&(b.wp.milestone_rank(), &b.wp.id)));
    out
}

/// A `review` package in the order a person should mark them `done`.
#[derive(Clone, Debug)]
pub struct Acceptance<'a> {
    pub wp: &'a WorkPackage,
    /// Packages not yet `done` that wait on this one, directly or through others.
    pub dependents: usize,
}

/// The `review` packages a person can mark `done`, in order, and those held back.
#[derive(Clone, Debug)]
pub struct AcceptOrder<'a> {
    /// In dependency order: a package comes after every `review` package it depends on, and among
    /// those free to go next, the one with the most dependents first, then milestone and id.
    pub order: Vec<Acceptance<'a>>,
    /// `review` packages with a dependency that is neither `done` nor `review` (reopened), or that
    /// depend on a held package, each with why.
    pub held: Vec<(&'a WorkPackage, String)>,
}

pub fn accept_order(packages: &[WorkPackage]) -> AcceptOrder<'_> {
    let by_id: BTreeMap<&str, &WorkPackage> =
        packages.iter().map(|wp| (wp.id.as_str(), wp)).collect();
    let mut users: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for wp in packages.iter().filter(|wp| !wp.is_done()) {
        for dep in &wp.depends {
            users.entry(dep.as_str()).or_default().push(&wp.id);
        }
    }
    let dependents = |id: &str| {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut stack = vec![id];
        while let Some(next) = stack.pop() {
            for user in users.get(next).into_iter().flatten() {
                if *user != id && seen.insert(user) {
                    stack.push(user);
                }
            }
        }
        seen.len()
    };
    // Why a review package is held, if it is: its first dependency that is neither done nor
    // review, or that is held itself.
    let mut held: BTreeMap<&str, String> = BTreeMap::new();
    fn hold<'a>(
        wp: &'a WorkPackage,
        by_id: &BTreeMap<&'a str, &'a WorkPackage>,
        held: &mut BTreeMap<&'a str, String>,
        visiting: &mut BTreeSet<&'a str>,
    ) -> bool {
        if let Some(why) = held.get(wp.id.as_str()) {
            return !why.is_empty();
        }
        if !visiting.insert(&wp.id) {
            return false;
        }
        let mut why = String::new();
        for dep in &wp.depends {
            match by_id.get(dep.as_str()) {
                Some(d) if d.is_done() => {}
                Some(d) if d.status == "review" => {
                    if hold(d, by_id, held, visiting) {
                        why = format!("waits on {dep} (held)");
                        break;
                    }
                }
                Some(d) => {
                    why = format!("waits on {dep} (`{}`)", d.status);
                    break;
                }
                None => {}
            }
        }
        visiting.remove(wp.id.as_str());
        let is_held = !why.is_empty();
        held.insert(&wp.id, why);
        is_held
    }
    let review: Vec<&WorkPackage> = packages.iter().filter(|wp| wp.status == "review").collect();
    let mut visiting = BTreeSet::new();
    for wp in &review {
        hold(wp, &by_id, &mut held, &mut visiting);
    }
    let mut out = AcceptOrder {
        order: Vec::new(),
        held: Vec::new(),
    };
    let mut left: Vec<Acceptance> = Vec::new();
    for wp in review {
        match held.get(wp.id.as_str()).filter(|why| !why.is_empty()) {
            Some(why) => out.held.push((wp, why.clone())),
            None => left.push(Acceptance {
                wp,
                dependents: dependents(&wp.id),
            }),
        }
    }
    out.held
        .sort_by(|(a, _), (b, _)| (a.milestone_rank(), &a.id).cmp(&(b.milestone_rank(), &b.id)));
    let waiting: BTreeSet<&str> = left.iter().map(|a| a.wp.id.as_str()).collect();
    let mut placed: BTreeSet<&str> = BTreeSet::new();
    while !left.is_empty() {
        let free = |a: &Acceptance| {
            a.wp.depends
                .iter()
                .all(|d| !waiting.contains(d.as_str()) || placed.contains(d.as_str()))
        };
        // A cycle (which `check` reports) leaves nothing free; take the rest as they are.
        let pick = left
            .iter()
            .enumerate()
            .filter(|(_, a)| free(a))
            .min_by(|(_, a), (_, b)| {
                (
                    std::cmp::Reverse(a.dependents),
                    a.wp.milestone_rank(),
                    &a.wp.id,
                )
                    .cmp(&(
                        std::cmp::Reverse(b.dependents),
                        b.wp.milestone_rank(),
                        &b.wp.id,
                    ))
            })
            .map_or(0, |(i, _)| i);
        let next = left.remove(pick);
        placed.insert(&next.wp.id);
        out.order.push(next);
    }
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
    fn a_split_work_package_has_a_status_and_dependencies() {
        let text = "### ANIM-20a First part\n\n| Milestone | Size | Depends on | Status |\n\
                    |---|---|---|---|\n| P4m | M | ANIM-08 | done |\n\n**Goal.** A.\n\n\
                    ### ANIM-20b Second part\n\n| Milestone | Size | Depends on | Status |\n\
                    |---|---|---|---|\n| P4m | M | ANIM-20a | todo |\n\n**Goal.** B.\n\n\
                    ### ANIM-08 Base\n\n| Milestone | Size | Depends on | Status |\n\
                    |---|---|---|---|\n| P3b | M | — | done |\n\n**Goal.** C.\n";
        let wps = parse("simulation/animation.md", text).unwrap();
        let ids: Vec<&str> = wps.iter().map(|wp| wp.id.as_str()).collect();
        assert_eq!(ids, ["ANIM-20a", "ANIM-20b", "ANIM-08"]);
        assert_eq!(wps[1].status, "todo");
        assert_eq!(wps[1].depends, ["ANIM-20a"]);
        let ready: Vec<&str> = ready(&wps).iter().map(|wp| wp.id.as_str()).collect();
        assert_eq!(ready, ["ANIM-20b"]);
        assert!(is_id("ISO-07c"));
        assert!(!is_id("ISO-07C") && !is_id("ISO-7a") && !is_id("ISO-07ab"));
    }

    #[test]
    fn an_id_defined_twice_is_a_problem() {
        let problems = check(&[wp("BUILD-28", "todo", &[]), wp("BUILD-28", "review", &[])]);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("BUILD-28 is defined twice")),
            "{problems:?}"
        );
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

    fn wp(id: &str, status: &str, depends: &[&str]) -> WorkPackage {
        WorkPackage {
            id: id.into(),
            title: format!("{id} work"),
            spec: "core/ecs.md".into(),
            milestone: "M1".into(),
            size: "S".into(),
            depends: depends.iter().map(|d| d.to_string()).collect(),
            status: status.into(),
            outline: false,
            person_checks: Vec::new(),
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=xtask",
                "-c",
                "user.email=xtask@example.invalid",
            ])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn row(id: &str, depends: &str, status: &str) -> String {
        format!(
            "### {id} Thing\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| M1 | S | {depends} | {status} |\n\n"
        )
    }

    #[test]
    fn allow_review_counts_merged_review_only() {
        let dir = std::env::temp_dir().join(format!("xtask_plan_ref_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let build = dir.join(BUILD_DIR).join("core");
        fs::create_dir_all(&build).unwrap();
        // (id, depends, status on the ref, status on the branch).
        let rows = [
            ("ECS-01", "—", "review", "review"),
            // Review only on the branch: does not count.
            ("ECS-02", "—", "todo", "review"),
            ("ECS-03", "ECS-01", "todo", "todo"),
            ("ECS-04", "ECS-02", "todo", "todo"),
            ("ECS-05", "ECS-01, ECS-06", "todo", "todo"),
            ("ECS-06", "—", "done", "done"),
            // Done only on the branch: does not count.
            ("ECS-07", "—", "todo", "done"),
            ("ECS-08", "ECS-07", "todo", "todo"),
            // Merged at review, stale todo in the checkout: not listed again.
            ("ECS-09", "—", "review", "todo"),
            // Reopened on the ref, still review on the branch: does not count.
            ("ECS-10", "—", "doing", "review"),
            ("ECS-11", "ECS-10", "todo", "todo"),
            // A person check two levels up is carried forward.
            ("ECS-12", "—", "review", "review"),
            ("ECS-13", "ECS-12", "review", "review"),
            ("ECS-14", "ECS-13", "todo", "todo"),
        ];
        let spec = |branch: bool| -> String {
            rows.iter()
                .map(|(id, deps, there, here)| {
                    let mut text = row(id, deps, if branch { here } else { there });
                    if *id == "ECS-12" {
                        text.push_str("Still open:\n- Person check: the 1 kHz run on\n  Windows.\n- macOS.\n\n");
                    }
                    text
                })
                .collect()
        };
        fs::write(build.join("ecs.md"), spec(false)).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "fixture"]);
        git(&dir, &["tag", "fixture"]);
        fs::write(build.join("ecs.md"), spec(true)).unwrap();

        let here = load(&dir).unwrap();
        let there = load_at_ref(&dir, "fixture").unwrap();
        assert_eq!(there.git_ref, "fixture");
        assert_eq!(there.sha.len(), 8, "{}", there.sha);
        assert_eq!(there.date.len(), 10, "{}", there.date);
        assert_eq!(
            here.iter().find(|wp| wp.id == "ECS-02").unwrap().status,
            "review"
        );
        assert_eq!(
            there
                .packages
                .iter()
                .find(|wp| wp.id == "ECS-02")
                .unwrap()
                .status,
            "todo"
        );
        let listed: Vec<(&str, Vec<&str>)> = ready_provisional(&here, &there)
            .iter()
            .map(|r| {
                (
                    r.wp.id.as_str(),
                    r.provisional.iter().map(|d| d.id.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                ("ECS-03", vec!["ECS-01"]),
                ("ECS-05", vec!["ECS-01"]),
                ("ECS-14", vec!["ECS-13"]),
            ]
        );
        let ecs14 = provisional_ready(&here, &there, "ECS-14").unwrap();
        assert_eq!(
            ecs14.checks,
            vec![(
                "ECS-12".to_string(),
                "the 1 kHz run on Windows.".to_string()
            )]
        );
        let why = |id: &str| provisional_ready(&here, &there, id).unwrap_err();
        assert_eq!(why("ECS-04"), "ECS-04 waits on ECS-02 (`todo` on fixture)");
        assert_eq!(why("ECS-08"), "ECS-08 waits on ECS-07 (`todo` on fixture)");
        assert_eq!(
            why("ECS-09"),
            "ECS-09 is `review` on fixture, not ready to start"
        );
        assert_eq!(why("ECS-11"), "ECS-11 waits on ECS-10 (`doing` on fixture)");
        assert_eq!(why("ECS-07"), "ECS-07 is `done` here, not ready to start");
        // Plain --ready still needs every dependency done.
        assert!(ready(&here).iter().all(|wp| wp.id != "ECS-03"));

        let missing = load_at_ref(&dir, "origin/main").unwrap_err();
        assert!(missing.contains("run `git fetch origin main`"), "{missing}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn done_needs_done_dependencies() {
        let wps = vec![
            wp("ECS-01", "review", &[]),
            wp("ECS-02", "done", &["ECS-01"]),
        ];
        let problems = check(&wps);
        assert_eq!(
            problems,
            vec!["ECS-02 (core/ecs.md) is done but depends on ECS-01, which is `review`"]
        );
        let wps = vec![wp("ECS-01", "done", &[]), wp("ECS-02", "done", &["ECS-01"])];
        assert!(check(&wps).is_empty());
    }

    #[test]
    fn accept_order_is_topological() {
        // ECS-02 unblocks the most, but waits on ECS-01; ECS-05 is review with no dependents.
        let wps = vec![
            wp("ECS-01", "review", &[]),
            wp("ECS-02", "review", &["ECS-01"]),
            wp("ECS-03", "todo", &["ECS-02"]),
            wp("ECS-04", "todo", &["ECS-02"]),
            wp("ECS-05", "review", &[]),
            wp("ECS-06", "done", &[]),
            wp("ECS-07", "review", &["ECS-06"]),
            wp("ECS-08", "todo", &["ECS-07"]),
        ];
        let accept = accept_order(&wps);
        let order: Vec<(&str, usize)> = accept
            .order
            .iter()
            .map(|a| (a.wp.id.as_str(), a.dependents))
            .collect();
        assert_eq!(
            order,
            vec![("ECS-01", 3), ("ECS-02", 2), ("ECS-07", 1), ("ECS-05", 0)]
        );
        assert!(accept.held.is_empty());
    }

    #[test]
    fn accept_order_holds_reopened_dependencies() {
        // ECS-01 was reopened; ECS-02 waits on it and ECS-03 on ECS-02.
        let wps = vec![
            wp("ECS-01", "doing", &[]),
            wp("ECS-02", "review", &["ECS-01"]),
            wp("ECS-03", "review", &["ECS-02"]),
            wp("ECS-04", "review", &[]),
            wp("ECS-05", "blocked: decision", &[]),
            wp("ECS-06", "review", &["ECS-05"]),
        ];
        let accept = accept_order(&wps);
        let order: Vec<&str> = accept.order.iter().map(|a| a.wp.id.as_str()).collect();
        assert_eq!(order, vec!["ECS-04"]);
        let held: Vec<(&str, &str)> = accept
            .held
            .iter()
            .map(|(wp, why)| (wp.id.as_str(), why.as_str()))
            .collect();
        assert_eq!(
            held,
            vec![
                ("ECS-02", "waits on ECS-01 (`doing`)"),
                ("ECS-03", "waits on ECS-02 (held)"),
                ("ECS-06", "waits on ECS-05 (`blocked: decision`)"),
            ]
        );
    }

    #[test]
    fn still_open_person_checks() {
        let text = "### PLAT-05 Mouse\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\n**Built.** Things.\nStill open:\n- Person check: the 1 kHz check on a\n  Windows machine;\n- the manual exposure path, which a person picks;\n- third-person camera collision;\n- Person check: the IPv6 tests.\n\nMore text.\n- Person check: not in the list.\n\n### PLAT-06 Other\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\nStill open: a manual check by a person.\n";
        let wps = parse("core/platform.md", text).unwrap();
        assert_eq!(
            wps[0].person_checks,
            vec!["the 1 kHz check on a Windows machine;", "the IPv6 tests."]
        );
        assert!(wps[1].person_checks.is_empty());
    }

    /// The package heading and table the person-check fixtures share.
    fn review_wp(body: &str) -> Vec<WorkPackage> {
        let text = format!(
            "### PROC-10 Bake\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\n{body}"
        );
        parse("world/procedural-generation.md", &text).unwrap()
    }

    #[test]
    fn a_bare_person_check_list_counts_each_open_bullet() {
        // PROC-10's, GEOM-25's and LGT-08's shape: a `Still open:` list without checks, then a bare
        // `Person check:` heading whose bullets are all checks; met, decided or carried ones are closed.
        let wps = review_wp(
            "Still open:\n- PROC-21 (below).\n- Overrides on fields.\n\nPerson check:\n- (Delegated, Decision Maker, 2026-11-28: met, architect sign-off below.) `engine/layers.ron`\n  (protected).\n- (Delegated, Decision Maker, 2026-11-28: carried to VER-23, P1.) A run on real GPU\n  hardware.\n- (Delegated, Decision Maker, 2026-11-28: decided as built, P9.) The file formats.\n- The size budget: whether 2% stands\n  over content.\n- `cargo-deny` was not run.\n\n**Done.** Not a check.\n- Not a check either.\n",
        );
        assert_eq!(
            wps[0].person_checks,
            vec![
                "The size budget: whether 2% stands over content.",
                "`cargo-deny` was not run."
            ]
        );
        // Every bullet carried or met: none show.
        let wps = review_wp(
            "Person check:\n- (Delegated, Decision Maker, 2026-11-29: the look Carried to VER-23; the cost Carried to VER-20.) The look.\n",
        );
        assert!(wps[0].person_checks.is_empty());
        // A heading ends the list.
        let wps = review_wp("Person check:\n- One.\n## Next\n- Two.\n");
        assert_eq!(wps[0].person_checks, vec!["One."]);
    }

    #[test]
    fn a_still_open_list_after_a_blank_line_counts() {
        // LGT-22's shape: `Still open:`, a blank line, then `- Person check:` bullets.
        let wps = review_wp(
            "Still open:\n\n- Run-time blending\n  between keys.\n- Person check: the new peer edge in\n  `engine/layers.ron`.\n- Person check: the payload layout.\n\nArchitect sign-off: elsewhere.\n- Person check: not in the list.\n",
        );
        assert_eq!(
            wps[0].person_checks,
            vec![
                "the new peer edge in `engine/layers.ron`.",
                "the payload layout."
            ]
        );
    }

    #[test]
    fn still_open_bullets_under_a_bulleted_built_paragraph_count() {
        // NARR-16's shape: a bulleted Built paragraph with `- Still open:` and `- Person check:`
        // siblings.
        let wps = review_wp(
            "**Built.**\n- `euc_narrative` gains ghosts.\n- Person check: not yet in a list.\n- Still open: a cylinder gate\n  misses a racer.\n- Still open: ghost orientation.\n- Person check: the result golden\n  written again.\n- Person check: the versions go to 2.\n- (Delegated, Decision Maker, 2026-11-29: moot.) The board.\n\n**Done.** Later.\n",
        );
        assert_eq!(
            wps[0].person_checks,
            vec!["the result golden written again.", "the versions go to 2."]
        );
    }

    #[test]
    fn code_fences_do_not_end_a_body() {
        let text = "### RHI-22 Ring\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\n**API.**\n\n```rust\n#[derive(Clone, Debug)]\npub struct Ring;\n# hidden doc line\n```\n\nStill open:\n- Person check: the readback on a real GPU.\n\n### RHI-23 Next\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | S | RHI-22 | todo |\n\n**Scope.** Later.\n";
        let wps = parse("rendering/rhi.md", text).unwrap();
        assert_eq!(wps.len(), 2);
        assert_eq!(wps[0].person_checks, vec!["the readback on a real GPU."]);
        assert!(!wps[0].outline);
        assert!(wps[1].outline);
        // A fence with an info string only opens; `~~~` fences count; a heading inside one is text.
        let text = "### RHI-22 Ring\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\n~~~markdown\n```rust\n## Not a package\n```\n~~~\n\nStill open:\n- Person check: a GPU run.\n";
        let wps = parse("rendering/rhi.md", text).unwrap();
        assert_eq!(wps.len(), 1);
        assert_eq!(wps[0].person_checks, vec!["a GPU run."]);
    }

    #[test]
    fn an_unclosed_fence_is_an_error() {
        let text = "### PLAT-03 Thing\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | review |\n\n```text\nnever closed\n```rust\n\n### PLAT-04 Next\n\n| Milestone | Size | Depends on | Status |\n|---|---|---|---|\n| P3b | M | — | todo |\n";
        let err = parse("core/platform.md", text).unwrap_err();
        assert_eq!(
            err,
            "core/platform.md:7: the ``` code fence opened here runs into PLAT-04's heading at line 11"
        );
        let err = parse("core/platform.md", "# X\n\n~~~~\ntext\n~~~\n").unwrap_err();
        assert_eq!(
            err,
            "core/platform.md:3: the ~~~~ code fence opened here is never closed"
        );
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
