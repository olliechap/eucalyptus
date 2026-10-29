//! `xtask plan --file <ID>`: files a board task for a ready work package, with the build README's
//! handoff prompt as its brief, so a harness started from the studio works from the build spec.
//! Filing never changes a package's status; the implementer does that on its branch.

use euc_agents::{Task, TaskKind, TaskMeta, TaskStore};

use crate::plan::{self, WorkPackage, BUILD_DIR};

/// The label every filed task carries; `wp:<ID>` names the package.
pub const WP_LABEL: &str = "wp";

/// The heading in the build README whose text block is the handoff prompt.
const HANDOFF_HEADING: &str = "## Handing a WP to a model";

/// The handoff prompt from the build README, filled in for `wp`.
pub fn handoff_prompt(readme: &str, wp: &WorkPackage) -> Result<String, String> {
    let section = readme
        .split_once(HANDOFF_HEADING)
        .map(|(_, rest)| rest)
        .ok_or_else(|| format!("the build README has no `{HANDOFF_HEADING}` section"))?;
    let block = section
        .split_once("```text\n")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(block, _)| block)
        .ok_or_else(|| "the handoff section has no ```text block".to_string())?;
    Ok(block
        .replace(
            "docs/game-engine/build/<group>/<module>.md",
            &format!("{BUILD_DIR}/{}", wp.spec),
        )
        .replace("<ID>", &wp.id)
        .replace("<title>", &wp.title)
        .trim_end()
        .to_string())
}

/// Files the task for package `id`: refused unless the package is ready and has no open task.
/// With `merged` (the plan on `origin/main`, for `--allow-review`), a dependency at `review` there
/// counts, and the brief lists it under "Provisional dependencies" with its open person checks.
pub fn file_task(
    store: &TaskStore,
    packages: &[WorkPackage],
    merged: Option<&[WorkPackage]>,
    readme: &str,
    id: &str,
    author: &str,
) -> Result<Task, String> {
    let wp = packages
        .iter()
        .find(|wp| wp.id == id)
        .ok_or_else(|| format!("{id} is not a work package"))?;
    let provisional = match merged {
        None => plan::ready(packages)
            .iter()
            .any(|r| r.id == wp.id)
            .then(Vec::new),
        Some(merged) => plan::ready_provisional(packages, merged)
            .into_iter()
            .find(|r| r.wp.id == wp.id)
            .map(|r| r.provisional),
    };
    let Some(provisional) = provisional else {
        let counts = |d: &str| {
            packages.iter().any(|p| p.id == d && p.is_done())
                || merged.is_some_and(|m| {
                    m.iter()
                        .any(|p| p.id == d && (p.is_done() || p.status == "review"))
                })
        };
        let waiting: Vec<&str> = wp
            .depends
            .iter()
            .filter(|d| !counts(d))
            .map(String::as_str)
            .collect();
        return Err(if wp.status != "todo" {
            format!("{id} is `{}`, not ready to start", wp.status)
        } else {
            format!("{id} waits on {}", waiting.join(", "))
        });
    };
    let label = format!("{WP_LABEL}:{id}");
    let tasks = store
        .list()
        .map_err(|e| format!("{}: {e}", store.dir().display()))?;
    if let Some(open) = tasks
        .iter()
        .find(|t| t.state.is_open() && t.meta.labels.contains(&label))
    {
        return Err(format!("{id} already has an open task, T-{}", open.id));
    }
    let meta = TaskMeta {
        milestone: wp.milestone.clone(),
        labels: vec![WP_LABEL.to_string(), label],
        origin: "build plan".into(),
        spec_refs: vec![format!("{BUILD_DIR}/{}", wp.spec)],
        ..TaskMeta::default()
    };
    let mut brief = handoff_prompt(readme, wp)?;
    if !provisional.is_empty() {
        brief.push_str(&provisional_brief(&provisional));
    }
    store
        .create_with(
            &format!("{} {}", wp.id, wp.title),
            &brief,
            TaskKind::Feature,
            author,
            meta,
        )
        .map_err(|e| format!("{}: {e}", store.dir().display()))
}

/// The brief's "Provisional dependencies" section (build README, "How to use a build spec").
pub fn provisional_brief(provisional: &[&WorkPackage]) -> String {
    let mut out = String::from(
        "\n\nProvisional dependencies: these are merged to main at `review`, not `done`. List them \
         under \"Provisional dependencies\" in the PR and as `Provisional on:` in the Built \
         paragraph, and carry forward each person-only check they still have.",
    );
    for dep in provisional {
        out.push_str(&format!("\n- {} {}", dep.id, dep.title));
        for check in &dep.person_checks {
            out.push_str(&format!("\n  - still open (person): {check}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agents::{TaskChange, TaskState};

    const README: &str = "# Build\n\n## Handing a WP to a model\n\nPaste this:\n\n```text\nImplement <ID> from docs/game-engine/build/<group>/<module>.md, titled \"<ID> <title>\".\n```\n";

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

    fn store(name: &str) -> TaskStore {
        let dir = std::env::temp_dir().join(format!("xtask_filing_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        TaskStore::at(dir)
    }

    fn plan() -> Vec<WorkPackage> {
        vec![
            wp("ECS-01", "done", &[]),
            wp("ECS-02", "todo", &["ECS-01"]),
            wp("ECS-03", "todo", &["ECS-02"]),
            wp("ECS-04", "review", &[]),
        ]
    }

    #[test]
    fn filing_ready_wp_creates_task() {
        let store = store("ready");
        let task = file_task(&store, &plan(), None, README, "ECS-02", "Ollie").unwrap();
        assert_eq!(task.title, "ECS-02 ECS-02 work");
        assert_eq!(
            task.intent,
            "Implement ECS-02 from docs/game-engine/build/core/ecs.md, titled \"ECS-02 ECS-02 work\"."
        );
        assert_eq!(task.meta.labels, ["wp", "wp:ECS-02"]);
        assert_eq!(task.meta.milestone, "M1");
        assert_eq!(task.state, TaskState::Todo);
        assert_eq!(store.list().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(store.dir());
    }

    #[test]
    fn filing_twice_is_refused() {
        let store = store("twice");
        let first = file_task(&store, &plan(), None, README, "ECS-02", "Ollie").unwrap();
        let again = file_task(&store, &plan(), None, README, "ECS-02", "Ollie").unwrap_err();
        assert!(again.contains(&format!("T-{}", first.id)), "{again}");
        // Once the task is closed, the package can be filed again.
        store
            .apply(
                first.id,
                "Ollie",
                TaskChange {
                    state: Some(TaskState::Cancelled),
                    ..TaskChange::default()
                },
            )
            .unwrap();
        assert!(file_task(&store, &plan(), None, README, "ECS-02", "Ollie").is_ok());
        let _ = std::fs::remove_dir_all(store.dir());
    }

    #[test]
    fn blocked_wp_is_refused() {
        let store = store("blocked");
        let waiting = file_task(&store, &plan(), None, README, "ECS-03", "Ollie").unwrap_err();
        assert_eq!(waiting, "ECS-03 waits on ECS-02");
        let started = file_task(&store, &plan(), None, README, "ECS-04", "Ollie").unwrap_err();
        assert!(started.contains("`review`"), "{started}");
        assert!(file_task(&store, &plan(), None, README, "NOPE-1", "Ollie").is_err());
        assert!(store.list().unwrap_or_default().is_empty());
    }

    #[test]
    fn allow_review_files_with_provisional_dependencies() {
        let first = store("provisional");
        let mut merged = plan();
        merged[3].person_checks = vec!["the manual check on Windows".into()];
        let mut packages = plan();
        packages.push(wp("ECS-05", "todo", &["ECS-04", "ECS-01"]));
        // Without the merged plan, ECS-05 waits on ECS-04.
        let waiting = file_task(&first, &packages, None, README, "ECS-05", "Ollie").unwrap_err();
        assert_eq!(waiting, "ECS-05 waits on ECS-04");
        let task = file_task(&first, &packages, Some(&merged), README, "ECS-05", "Ollie").unwrap();
        assert!(
            task.intent.contains("Provisional dependencies"),
            "{}",
            task.intent
        );
        assert!(task.intent.contains("\n- ECS-04 ECS-04 work"));
        assert!(task
            .intent
            .contains("still open (person): the manual check on Windows"));
        // A dependency at review only on the branch does not count.
        let second = store("branch_only");
        let mut branch = plan();
        branch.push(wp("ECS-05", "todo", &["ECS-02"]));
        branch[1].status = "review".into();
        let refused =
            file_task(&second, &branch, Some(&plan()), README, "ECS-05", "Ollie").unwrap_err();
        assert_eq!(refused, "ECS-05 waits on ECS-02");
        let _ = std::fs::remove_dir_all(first.dir());
        let _ = std::fs::remove_dir_all(second.dir());
    }

    #[test]
    fn the_real_readme_has_a_handoff_prompt() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let readme = std::fs::read_to_string(root.join(BUILD_DIR).join("README.md")).unwrap();
        let prompt = handoff_prompt(&readme, &wp("ECS-02", "todo", &[])).unwrap();
        assert!(
            prompt.starts_with("You are implementing work package ECS-02"),
            "{prompt}"
        );
        assert!(prompt.contains("docs/game-engine/build/core/ecs.md"));
        assert!(!prompt.contains("<ID>"));
    }
}
