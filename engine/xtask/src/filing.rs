//! `xtask plan --file <ID>`: files a board task for a ready work package, with the build README's
//! handoff prompt as its brief, so a harness started from the studio works from the build spec.
//! Filing never changes a package's status; the implementer does that on its branch.

use euc_agents::{Task, TaskKind, TaskMeta, TaskStore};

use crate::plan::{self, Merged, ProvisionalReady, WorkPackage, BUILD_DIR};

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
/// With `merged` (the plan at `origin/main`, for `--allow-review`), readiness is
/// `plan::provisional_ready`, and the brief lists the provisional dependencies with the person
/// checks they carry.
pub fn file_task(
    store: &TaskStore,
    packages: &[WorkPackage],
    merged: Option<&Merged>,
    readme: &str,
    id: &str,
    author: &str,
) -> Result<Task, String> {
    let (wp, extra) = match merged {
        Some(merged) => {
            let ready = plan::provisional_ready(packages, merged, id)?;
            let extra = if ready.provisional.is_empty() {
                String::new()
            } else {
                provisional_brief(&ready, merged)
            };
            (ready.wp, extra)
        }
        None => {
            let wp = packages
                .iter()
                .find(|wp| wp.id == id)
                .ok_or_else(|| format!("{id} is not a work package"))?;
            if !plan::ready(packages).iter().any(|r| r.id == wp.id) {
                let waiting: Vec<&str> = wp
                    .depends
                    .iter()
                    .filter(|d| !packages.iter().any(|p| &p.id == *d && p.is_done()))
                    .map(String::as_str)
                    .collect();
                return Err(if wp.status != "todo" {
                    format!("{id} is `{}`, not ready to start", wp.status)
                } else {
                    format!("{id} waits on {}", waiting.join(", "))
                });
            }
            (wp, String::new())
        }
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
    brief.push_str(&extra);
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
pub fn provisional_brief(ready: &ProvisionalReady, merged: &Merged) -> String {
    let mut out = format!(
        "\n\nProvisional dependencies: these are merged at `review`, not `done`, on {}. \
         Follow step 1 of \"How to use a build spec\" in the build README: list them under \
         \"Provisional dependencies\" in the PR and as `Provisional on:` in the Built paragraph.",
        merged.describe()
    );
    for dep in &ready.provisional {
        out.push_str(&format!("\n- {} {}", dep.id, dep.title));
    }
    if !ready.checks.is_empty() {
        out.push_str(
            "\n\nPerson checks still open on them, to carry forward next to your own. Keep \
             your tests off the unverified path and make no claim about it:",
        );
        for (id, check) in &ready.checks {
            out.push_str(&format!("\n- {id}: {check}"));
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

    fn merged(packages: Vec<WorkPackage>) -> Merged {
        Merged {
            git_ref: "origin/main".into(),
            sha: "40d59d1f".into(),
            date: "2026-10-29".into(),
            packages,
        }
    }

    #[test]
    fn allow_review_files_with_provisional_dependencies() {
        let first = store("provisional");
        let mut packages = plan();
        packages.push(wp("ECS-05", "todo", &["ECS-04", "ECS-01"]));
        let mut on_main = packages.clone();
        on_main[3].person_checks = vec!["the 1 kHz check on Windows".into()];
        let on_main = merged(on_main);
        // Without the merged plan, ECS-05 waits on ECS-04.
        let waiting = file_task(&first, &packages, None, README, "ECS-05", "Ollie").unwrap_err();
        assert_eq!(waiting, "ECS-05 waits on ECS-04");
        let task = file_task(&first, &packages, Some(&on_main), README, "ECS-05", "Ollie").unwrap();
        assert!(
            task.intent
                .contains("Provisional dependencies: these are merged at `review`, not `done`, on origin/main at 40d59d1f (2026-10-29)."),
            "{}",
            task.intent
        );
        assert!(task.intent.contains("\n- ECS-04 ECS-04 work"));
        assert!(task
            .intent
            .contains("\n- ECS-04: the 1 kHz check on Windows"));
        // A dependency at review only on the branch does not count.
        let second = store("branch_only");
        let mut branch = plan();
        branch.push(wp("ECS-05", "todo", &["ECS-02"]));
        let on_main = merged(branch.clone());
        branch[1].status = "review".into();
        let refused =
            file_task(&second, &branch, Some(&on_main), README, "ECS-05", "Ollie").unwrap_err();
        assert_eq!(refused, "ECS-05 waits on ECS-02 (`todo` on origin/main)");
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
