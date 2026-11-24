//! `xtask provenance verify <range>`: the provenance trailers of each commit on a range, read
//! from `git log` and never rewritten.

use std::path::Path;
use std::process::Command;

use euc_agents::{read_trailers, CommitProvenance};

/// One commit on the range.
#[derive(Debug)]
pub struct CommitReport {
    pub sha: String,
    pub subject: String,
    pub provenance: CommitProvenance,
}

/// The commits on `range` in the repository at `repo`, newest first.
pub fn verify(repo: &Path, range: &str) -> Result<Vec<CommitReport>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--format=%H%x1f%B%x1e", range, "--"])
        .output()
        .map_err(|e| format!("git log: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git log {range}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .split('\x1e')
        .filter_map(|record| {
            let (sha, message) = record.trim_start_matches('\n').split_once('\x1f')?;
            Some(CommitReport {
                sha: sha.to_string(),
                subject: message.lines().next().unwrap_or_default().to_string(),
                provenance: read_trailers(message),
            })
        })
        .collect())
}

/// One line per commit, and whether every commit with trailers has well-formed ones.
pub fn report(commits: &[CommitReport]) -> (String, bool) {
    let mut out = String::new();
    let mut ok = true;
    for c in commits {
        let short = &c.sha[..c.sha.len().min(10)];
        let what = match &c.provenance {
            CommitProvenance::None => "no provenance".to_string(),
            CommitProvenance::Valid(t) => format!(
                "task {}, harness {}, gates {}",
                t.task,
                t.harness,
                t.gates.join(", ")
            ),
            CommitProvenance::Malformed(problems) => {
                ok = false;
                format!("malformed: {}", problems.join("; "))
            }
        };
        out.push_str(&format!("{short} {what}  ({})\n", c.subject));
    }
    let with = commits
        .iter()
        .filter(|c| !matches!(c.provenance, CommitProvenance::None))
        .count();
    out.push_str(&format!(
        "{} commits, {with} with provenance trailers, {}\n",
        commits.len(),
        if ok {
            "none malformed"
        } else {
            "some malformed"
        }
    ));
    (out, ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(repo: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[test]
    fn a_fixture_repo_with_three_commits() {
        let repo = std::env::temp_dir().join(format!("xtask_provenance_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        for message in [
            "Before trailers\n\nAn old commit.",
            "Add a door\n\nTask: T-7\nHarness: claude-code\nGates: ci, review",
            "Fix the door\n\nTask: door\nHarness: claude-code\nGates: ci",
            // AGENT-17: the trailers in a paragraph before Co-Authored-By.
            "Paint the door\n\nTask: T-8\nHarness: claude-code\nGates: ci\n\nCo-Authored-By: Test <test@example.invalid>",
        ] {
            git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        }
        let misplaced = verify(&repo, "HEAD~1..HEAD").unwrap();
        assert_eq!(misplaced.len(), 1);
        assert!(matches!(&misplaced[0].provenance,
            CommitProvenance::Malformed(p) if p == &[euc_agents::MISPLACED.to_string()]));
        let (text, ok) = report(&misplaced);
        assert!(!ok);
        assert!(
            text.contains("malformed: Task, Harness and Gates are in a paragraph before the last"),
            "{text}"
        );
        let commits = verify(&repo, "HEAD~3..HEAD~1").unwrap();
        assert_eq!(commits.len(), 2, "the range, newest first");
        assert!(matches!(
            commits[0].provenance,
            CommitProvenance::Malformed(_)
        ));
        assert!(matches!(&commits[1].provenance,
            CommitProvenance::Valid(t) if t.task == euc_agents::TaskRef::Board(7)));
        let all = verify(&repo, "HEAD~1").unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].provenance, CommitProvenance::None);
        let (text, ok) = report(&all);
        assert!(!ok);
        assert!(text.contains("no provenance  (Before trailers)"), "{text}");
        assert!(text.contains("3 commits, 2 with provenance trailers, some malformed"));
        assert!(!report(&all[..1]).1 && report(&all[1..]).1);
        assert!(verify(&repo, "nope..HEAD").is_err());
        let _ = std::fs::remove_dir_all(&repo);
    }
}
