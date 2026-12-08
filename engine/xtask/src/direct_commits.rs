//! `xtask check-provenance` (BUILD-32): every commit on main since a recorded base came through
//! review or is accounted for. Read from `git log --first-parent`, each commit must be one of:
//! - a pull request's merge or squash: a merge parent, or a subject ending `(#N)`;
//! - a done-sweep marking commit: a subject starting `Done sweep` that changes only `docs/`,
//!   `progress.md` and `reviews/`;
//! - a commit listed in `reviews/direct-commits.ron`, with the retro-review that covers it.
//!
//! A listed commit with no retro-review yet is accounted for: `xtask ci` passes on it, and the
//! report names it. `--wp <ID>` is the done-sweep record generator's question: it fails when a
//! commit that builds the work package is bare or still waits for its retro-review, so the WP
//! cannot be listed for marking.

use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// The checked-in list, relative to the repository root.
pub const LIST: &str = "reviews/direct-commits.ron";

pub const USAGE: &str = "cargo run -p xtask -- check-provenance [--ref <ref>] [--wp <ID>]";

/// `reviews/direct-commits.ron`.
#[derive(Clone, Debug, Deserialize)]
pub struct DirectCommits {
    /// The commit the check starts after. Commits at or before it are not read.
    pub base: String,
    pub commits: Vec<Listed>,
}

/// A commit that reached main without a pull request.
#[derive(Clone, Debug, Deserialize)]
pub struct Listed {
    /// The full commit id.
    pub sha: String,
    /// Its subject, for a reader; not checked.
    #[serde(default)]
    pub subject: String,
    /// The retro-review that covers it (a path under `reviews/`), or `None` while it waits for one.
    #[serde(default)]
    pub review: Option<String>,
    /// Why it is listed, or where its retro-review was asked for.
    #[serde(default)]
    pub note: String,
}

/// How a commit on main is accounted for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// A merge parent or a `(#N)` subject.
    PullRequest,
    /// A docs-only done-sweep marking commit.
    DoneSweep,
    /// Listed, with the retro-review that covers it.
    Reviewed(String),
    /// Listed, waiting for its retro-review.
    Pending(String),
    /// None of the above: the check fails.
    Bare(String),
}

impl Route {
    /// Whether `xtask ci` passes on it.
    pub fn accounted(&self) -> bool {
        !matches!(self, Route::Bare(_))
    }

    /// Whether a work package built by it can be listed for marking.
    pub fn reviewed(&self) -> bool {
        matches!(
            self,
            Route::PullRequest | Route::DoneSweep | Route::Reviewed(_)
        )
    }
}

/// One first-parent commit after the base.
#[derive(Clone, Debug)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    /// The `Task:` trailer, when it has one.
    pub task: Option<String>,
    pub route: Route,
}

/// The check's result.
#[derive(Clone, Debug)]
pub struct Report {
    pub base: String,
    pub git_ref: String,
    /// Newest first.
    pub commits: Vec<Commit>,
    /// Listed commits that are not on the range: a typo, or a list that ran ahead of main.
    /// Each with its listed subject.
    pub stale: Vec<(String, String)>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.stale.is_empty() && self.commits.iter().all(|c| c.route.accounted())
    }

    /// The commits that build `wp`: its id as a word in the subject or the `Task:` trailer.
    pub fn building(&self, wp: &str) -> Vec<&Commit> {
        self.commits
            .iter()
            .filter(|c| names(&c.subject, wp) || c.task.as_deref().is_some_and(|t| names(t, wp)))
            .collect()
    }

    /// The report `xtask check-provenance` prints.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let short = |sha: &str| sha[..sha.len().min(10)].to_string();
        let count = |f: fn(&Route) -> bool| self.commits.iter().filter(|c| f(&c.route)).count();
        for c in &self.commits {
            match &c.route {
                Route::Bare(why) => out.push_str(&format!(
                    "{}  not reviewed or accounted for: {why}  ({})\n",
                    short(&c.sha),
                    c.subject
                )),
                Route::Pending(note) => out.push_str(&format!(
                    "{}  listed, waiting for a retro-review: {note}  ({})\n",
                    short(&c.sha),
                    c.subject
                )),
                _ => {}
            }
        }
        for (sha, subject) in &self.stale {
            out.push_str(&format!(
                "{}  listed in {LIST} but not on the first-parent history of {} after {}  ({subject})\n",
                short(sha),
                self.git_ref,
                short(&self.base)
            ));
        }
        out.push_str(&format!(
            "{} commits on {} after {}: {} by pull request, {} done-sweep, {} listed and reviewed, {} waiting for a retro-review, {} bare\n",
            self.commits.len(),
            self.git_ref,
            short(&self.base),
            count(|r| *r == Route::PullRequest),
            count(|r| *r == Route::DoneSweep),
            count(|r| matches!(r, Route::Reviewed(_))),
            count(|r| matches!(r, Route::Pending(_))),
            count(|r| matches!(r, Route::Bare(_))),
        ));
        out
    }
}

/// Whether `text` names `id` as a whole word (`VER-3` is not named by `VER-31`).
fn names(text: &str, id: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.match_indices(id).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + id.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// Whether a subject ends with a pull request number, `(#123)`.
fn pr_subject(subject: &str) -> bool {
    subject
        .trim_end()
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once("(#"))
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether a done-sweep commit may change `path`: the docs, the progress matrix and the reviews.
fn sweep_path(path: &str) -> bool {
    path.starts_with("docs/") || path == "progress.md" || path.starts_with("reviews/")
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// The ref to check when none is given: `origin/main` where it exists, so a branch's own
/// commits (which reach main as one squash) are never read, and `HEAD` otherwise.
pub fn default_ref(repo: &Path) -> String {
    match git(
        repo,
        &["rev-parse", "--verify", "--quiet", "origin/main^{commit}"],
    ) {
        Ok(_) => "origin/main".to_string(),
        Err(_) => "HEAD".to_string(),
    }
}

/// Reads the list at `repo/reviews/direct-commits.ron` and checks `git_ref`'s history after its
/// base.
pub fn check(repo: &Path, git_ref: &str) -> Result<Report, String> {
    let path = repo.join(LIST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let list: DirectCommits =
        ron::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    check_list(repo, git_ref, &list)
}

pub fn check_list(repo: &Path, git_ref: &str, list: &DirectCommits) -> Result<Report, String> {
    let base = &list.base;
    if git(repo, &["cat-file", "-e", &format!("{base}^{{commit}}")]).is_err()
        || git(repo, &["merge-base", "--is-ancestor", base, git_ref]).is_err()
    {
        let shallow =
            git(repo, &["rev-parse", "--is-shallow-repository"]).is_ok_and(|s| s.trim() == "true");
        return Err(if shallow {
            format!(
                "the base {base} in {LIST} is not in this shallow clone; run `git fetch --unshallow origin main` and check again"
            )
        } else {
            format!("the base {base} in {LIST} is not an ancestor of {git_ref}")
        });
    }
    let range = format!("{base}..{git_ref}");
    // sha, parents, subject, then the body for the Task trailer; records split by 0x1e.
    let log = git(
        repo,
        &[
            "log",
            "--first-parent",
            "--format=%H%x1f%P%x1f%s%x1f%B%x1e",
            &range,
            "--",
        ],
    )?;
    let mut commits = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for record in log.split('\x1e') {
        let record = record.trim_start_matches('\n');
        let mut fields = record.splitn(4, '\x1f');
        let (Some(sha), Some(parents), Some(subject), Some(body)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        seen.insert(sha.to_string());
        let task = body
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix("Task:"))
            .map(|t| t.trim().to_string());
        let listed = list.commits.iter().find(|l| l.sha == sha);
        let route = if parents.split_whitespace().count() > 1 || pr_subject(subject) {
            Route::PullRequest
        } else if let Some(listed) = listed {
            match &listed.review {
                Some(review) => Route::Reviewed(review.clone()),
                None => Route::Pending(if listed.note.is_empty() {
                    "no retro-review named".to_string()
                } else {
                    listed.note.clone()
                }),
            }
        } else if subject.starts_with("Done sweep") {
            let files = git(
                repo,
                &["show", "--format=", "--name-only", "--no-renames", sha],
            )?;
            let other: Vec<&str> = files
                .lines()
                .filter(|p| !p.is_empty() && !sweep_path(p))
                .collect();
            if other.is_empty() {
                Route::DoneSweep
            } else {
                Route::Bare(format!(
                    "a done-sweep commit that changes {} outside docs/, progress.md and reviews/",
                    other.join(", ")
                ))
            }
        } else {
            Route::Bare(format!("no pull request, and not listed in {LIST}"))
        };
        commits.push(Commit {
            sha: sha.to_string(),
            subject: subject.to_string(),
            task,
            route,
        });
    }
    let stale = list
        .commits
        .iter()
        .filter(|l| !seen.contains(&l.sha))
        .map(|l| (l.sha.clone(), l.subject.clone()))
        .collect();
    Ok(Report {
        base: base.clone(),
        git_ref: git_ref.to_string(),
        commits,
        stale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(repo: &Path, file: &str, message: &str) -> String {
        let path = repo.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::write(&path, format!("{old}{message}\n")).unwrap();
        run(repo, &["add", "-A"]);
        run(repo, &["commit", "-q", "-m", message]);
        run(repo, &["rev-parse", "HEAD"])
    }

    fn list(base: &str, commits: &[(&str, Option<&str>)]) -> DirectCommits {
        DirectCommits {
            base: base.to_string(),
            commits: commits
                .iter()
                .map(|(sha, review)| Listed {
                    sha: sha.to_string(),
                    subject: String::new(),
                    review: review.map(str::to_string),
                    note: "asked for in a ruling".to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_bare_commit_fails_and_listing_it_with_a_review_passes() {
        let dir = euc_verify_harness::scratch_dir("check_provenance");
        let repo = dir.path();
        run(repo, &["init", "-q"]);
        // Before the base: never read, whatever its route.
        commit(repo, "engine/a.rs", "An old direct commit");
        let base = commit(repo, "engine/a.rs", "Base (#1)");
        commit(repo, "engine/a.rs", "ECS-03 Typed queries (#2)");
        commit(
            repo,
            "docs/plan.md",
            "Done sweep: mark ECS-03 done\n\nTask: ECS-03",
        );
        // A merged branch: its first-parent merge counts, its own commits are not read.
        run(repo, &["checkout", "-q", "-b", "topic"]);
        commit(repo, "engine/b.rs", "WIP on a branch");
        run(repo, &["checkout", "-q", "main"]);
        run(
            repo,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "Merge pull request from topic",
                "topic",
            ],
        );
        let bare = commit(repo, "engine/c.rs", "PLAT-25 Gamepads in a browser");

        let report = check_list(repo, "HEAD", &list(&base, &[])).unwrap();
        assert!(!report.ok());
        assert_eq!(report.commits.len(), 4, "{report:?}");
        let text = report.text();
        assert!(
            text.contains("not reviewed or accounted for: no pull request, and not listed"),
            "{text}"
        );
        assert!(
            text.contains("4 commits on HEAD after") && text.contains("2 by pull request, 1 done-sweep, 0 listed and reviewed, 0 waiting for a retro-review, 1 bare"),
            "{text}"
        );
        // The record generator's question for the WP it builds.
        assert!(report
            .building("PLAT-25")
            .iter()
            .any(|c| !c.route.reviewed()));
        assert!(report.building("PLAT-2").is_empty());
        assert!(report.building("ECS-03").iter().all(|c| c.route.reviewed()));
        assert_eq!(
            report.building("ECS-03").len(),
            2,
            "the subject and the Task trailer"
        );

        // Listed while waiting for its retro-review: ci passes, the WP cannot be marked.
        let report = check_list(repo, "HEAD", &list(&base, &[(&bare, None)])).unwrap();
        assert!(report.ok(), "{}", report.text());
        assert!(report
            .building("PLAT-25")
            .iter()
            .any(|c| !c.route.reviewed()));
        assert!(report
            .text()
            .contains("listed, waiting for a retro-review: asked for in a ruling"));

        // Listed with its retro-review: both pass.
        let reviewed = list(
            &base,
            &[(&bare, Some("reviews/done-sweep/retro-PLAT-25.md"))],
        );
        let report = check_list(repo, "HEAD", &reviewed).unwrap();
        assert!(report.ok(), "{}", report.text());
        assert!(report
            .building("PLAT-25")
            .iter()
            .all(|c| c.route.reviewed()));

        // A done-sweep commit that changes code is bare unless listed.
        let sweep = commit(repo, "engine/d.rs", "Done sweep: mark PLAT-25 done");
        let report = check_list(repo, "HEAD", &reviewed).unwrap();
        assert!(!report.ok());
        assert!(
            report
                .text()
                .contains("a done-sweep commit that changes engine/d.rs outside docs/"),
            "{}",
            report.text()
        );
        let both = list(
            &base,
            &[
                (&bare, Some("reviews/done-sweep/retro-PLAT-25.md")),
                (&sweep, Some("reviews/done-sweep/batch1-ruling.md")),
            ],
        );
        assert!(check_list(repo, "HEAD", &both).unwrap().ok());

        // A listed commit that is not on the range is a problem, and so is a base off it.
        let typo = list(&base, &[(&"0".repeat(40), None)]);
        let report = check_list(repo, "HEAD~1", &typo).unwrap();
        assert!(!report.ok());
        assert!(report
            .text()
            .contains("listed in reviews/direct-commits.ron but not on"));
        assert!(check_list(repo, "HEAD", &list(&"1".repeat(40), &[])).is_err());
    }

    #[test]
    fn subjects_and_ids() {
        assert!(pr_subject("VER-42: web storage (#914)"));
        assert!(!pr_subject("VER-42: see (#914) later"));
        assert!(!pr_subject("Fix (#)"));
        assert!(names("MCP-23 PR 2b: docs", "MCP-23"));
        assert!(!names("VER-31 Browser smoke", "VER-3"));
        assert!(names("PHYS-21/22, ACHT-12: fixes", "ACHT-12"));
    }

    /// The repository's own list reads, and every entry names a full commit id.
    #[test]
    fn the_repository_list_reads() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let text = std::fs::read_to_string(repo.join(LIST)).unwrap();
        let list: DirectCommits = ron::from_str(&text).unwrap();
        assert_eq!(list.base.len(), 40);
        for c in &list.commits {
            assert_eq!(c.sha.len(), 40, "{}", c.sha);
            assert!(
                c.review
                    .as_deref()
                    .is_none_or(|r| r.starts_with("reviews/")),
                "{}",
                c.sha
            );
        }
    }
}
