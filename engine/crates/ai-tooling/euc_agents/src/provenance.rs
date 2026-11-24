//! Provenance trailers: the lines at the end of a commit message that name the board task or
//! build-plan work package a commit was made for, the harness that made it and the gates it
//! passed.
//!
//! ```text
//! Task: T-12
//! Harness: claude-code
//! Gates: ci, review
//! ```
//!
//! `Task:` takes a board task (`T-<number>`) or a work package id from the build plan
//! (`UI-01`, `AGENT-03`), for work done straight from the plan without a board task.
//!
//! Provenance is read from git and never rewritten. A commit with none of the three trailers
//! has no provenance, which is not an error: this repository has many commits made before the
//! trailers existed.

use crate::harness::Harness;

/// The trailer keys, in the order [`TaskTrailers::format`] writes them.
pub const TRAILER_KEYS: [&str; 3] = ["Task", "Harness", "Gates"];

/// What a commit was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskRef {
    /// A board task, `T-<id>` in the message.
    Board(u64),
    /// A work package from the build plan: upper-case letters, `-`, then digits (`UI-01`).
    WorkPackage(String),
}

impl TaskRef {
    /// Reads `T-12` or `UI-01`.
    pub fn parse(text: &str) -> Option<Self> {
        if let Some(id) = text.strip_prefix("T-").and_then(|n| n.parse::<u64>().ok()) {
            return Some(Self::Board(id));
        }
        let (prefix, number) = text.split_once('-')?;
        let prefix_ok = !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_uppercase());
        let number_ok = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
        (prefix_ok && number_ok && prefix != "T").then(|| Self::WorkPackage(text.to_string()))
    }
}

impl std::fmt::Display for TaskRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TaskRef::Board(id) => write!(f, "T-{id}"),
            TaskRef::WorkPackage(id) => f.write_str(id),
        }
    }
}

/// The trailers of a commit made for a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTrailers {
    /// The board task or work package.
    pub task: TaskRef,
    /// A harness id from [`crate::HARNESSES`].
    pub harness: String,
    /// The gates the change passed, such as `ci` or `review`; at least one.
    pub gates: Vec<String>,
}

impl TaskTrailers {
    /// The three trailer lines, to end a commit message with (after a blank line).
    pub fn format(&self) -> String {
        format!(
            "Task: {}\nHarness: {}\nGates: {}",
            self.task,
            self.harness,
            self.gates.join(", ")
        )
    }
}

/// What a commit message says about where the commit came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitProvenance {
    /// None of the trailers.
    None,
    Valid(TaskTrailers),
    /// Some trailers, with what is wrong with them.
    Malformed(Vec<String>),
}

/// What a misplaced trailer block is reported as (AGENT-17).
pub const MISPLACED: &str = "Task, Harness and Gates are in a paragraph before the last, where \
     git does not read them as trailers: put them in the last paragraph, with Co-Authored-By";

/// Reads the trailers from the last paragraph of a commit message. A block of them in an
/// earlier paragraph (AGENT-17) makes the commit's provenance malformed: git reads trailers only
/// from the last paragraph, so a `Co-Authored-By` paragraph after them hides them.
pub fn read_trailers(message: &str) -> CommitProvenance {
    let provenance = read_last_paragraph(message);
    if !has_misplaced_block(message) {
        return provenance;
    }
    let mut problems = match provenance {
        CommitProvenance::Malformed(problems) => problems,
        CommitProvenance::None | CommitProvenance::Valid(_) => Vec::new(),
    };
    problems.insert(0, MISPLACED.to_string());
    CommitProvenance::Malformed(problems)
}

/// Whether a paragraph other than the subject and the last is a trailer block: every line a
/// `Key: value` trailer, and at least two of [`TRAILER_KEYS`] among them. One `Task:` line in
/// prose is not a block.
fn has_misplaced_block(message: &str) -> bool {
    let paragraphs: Vec<&str> = message
        .trim()
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let Some((_, body)) = paragraphs.split_last() else {
        return false;
    };
    body.iter().skip(1).any(|paragraph| {
        let mut keys = [false; 3];
        let all_trailers = paragraph.lines().all(|line| {
            let Some((key, value)) = line.split_once(':') else {
                return false;
            };
            let key = key.trim();
            if let Some(i) = TRAILER_KEYS.iter().position(|k| *k == key) {
                keys[i] = true;
            }
            !key.is_empty()
                && !value.trim().is_empty()
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
        all_trailers && keys.iter().filter(|k| **k).count() >= 2
    })
}

fn read_last_paragraph(message: &str) -> CommitProvenance {
    let last = message.trim_end().rsplit("\n\n").next().unwrap_or_default();
    let mut found: [Vec<&str>; 3] = Default::default();
    for line in last.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if let Some(i) = TRAILER_KEYS.iter().position(|k| *k == key.trim()) {
            found[i].push(value.trim());
        }
    }
    if found.iter().all(Vec::is_empty) {
        return CommitProvenance::None;
    }
    let mut problems = Vec::new();
    let mut one = |i: usize| -> Option<&str> {
        match found[i].as_slice() {
            [] => {
                problems.push(format!("no {} trailer", TRAILER_KEYS[i]));
                None
            }
            [value] => Some(value),
            _ => {
                problems.push(format!("{} trailer given more than once", TRAILER_KEYS[i]));
                None
            }
        }
    };
    let (task, harness, gates) = (one(0), one(1), one(2));
    let task = task.and_then(|t| {
        let id = TaskRef::parse(t);
        if id.is_none() {
            problems.push(format!(
                "Task `{t}` is not a board task (T-<number>) or a work package (UI-01)"
            ));
        }
        id
    });
    let harness = harness.and_then(|h| {
        if Harness::find(h).is_none() {
            problems.push(format!("Harness `{h}` is not a known harness"));
            return None;
        }
        Some(h.to_string())
    });
    let gates = gates.and_then(|g| {
        let list: Vec<String> = g.split(',').map(|s| s.trim().to_string()).collect();
        let bad = list.iter().find(|gate| {
            gate.is_empty()
                || !gate
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
        });
        if let Some(gate) = bad {
            problems.push(format!(
                "Gates `{g}` has `{gate}`, not a gate name (lower case, digits, - _ .)"
            ));
            return None;
        }
        Some(list)
    });
    match (task, harness, gates) {
        (Some(task), Some(harness), Some(gates)) if problems.is_empty() => {
            CommitProvenance::Valid(TaskTrailers {
                task,
                harness,
                gates,
            })
        }
        _ => CommitProvenance::Malformed(problems),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailers_round_trip() {
        let trailers = TaskTrailers {
            task: TaskRef::Board(12),
            harness: "claude-code".into(),
            gates: vec!["ci".into(), "review".into()],
        };
        let message = format!("Add a door\n\nThe body.\n\n{}\n", trailers.format());
        assert_eq!(read_trailers(&message), CommitProvenance::Valid(trailers));
        assert_eq!(
            read_trailers("Add a door\n\nNo trailers here."),
            CommitProvenance::None
        );
        // Other trailers sit beside them.
        let mixed = "Fix\n\nTask: T-3\nCo-Authored-By: someone\nHarness: codex\nGates: ci\n";
        assert!(
            matches!(read_trailers(mixed), CommitProvenance::Valid(t) if t.task == TaskRef::Board(3))
        );
        // A Task line in the body, not the last paragraph, is not a trailer.
        assert_eq!(
            read_trailers("Fix\n\nTask: T-3 was hard.\n\nSigned-off-by: a"),
            CommitProvenance::None
        );
    }

    #[test]
    fn malformed_task_trailer_reported() {
        let CommitProvenance::Malformed(problems) =
            read_trailers("Fix\n\nTask: 12\nHarness: claude-code\nGates: ci")
        else {
            panic!("malformed");
        };
        assert_eq!(
            problems,
            ["Task `12` is not a board task (T-<number>) or a work package (UI-01)"]
        );
        let CommitProvenance::Malformed(problems) =
            read_trailers("Fix\n\nTask: T-1\nTask: T-2\nHarness: nope\nGates: CI!")
        else {
            panic!("malformed");
        };
        assert_eq!(problems.len(), 3, "{problems:?}");
        let CommitProvenance::Malformed(problems) = read_trailers("Fix\n\nTask: T-1") else {
            panic!("partial");
        };
        assert_eq!(problems, ["no Harness trailer", "no Gates trailer"]);
    }

    /// AGENT-17: the October 2026 shape, trailers in a paragraph before `Co-Authored-By`.
    #[test]
    fn a_trailer_block_before_the_last_paragraph_is_misplaced() {
        let misplaced = "Add a door\n\nThe body.\n\nTask: T-7\nHarness: claude-code\nGates: ci\n\nCo-Authored-By: someone <a@example.invalid>\n";
        assert_eq!(
            read_trailers(misplaced),
            CommitProvenance::Malformed(vec![MISPLACED.to_string()])
        );
        // Also when the last paragraph has a set of its own.
        let twice = "Fix\n\nTask: T-1\nHarness: codex\n\nTask: T-1\nHarness: codex\nGates: ci";
        assert_eq!(
            read_trailers(twice),
            CommitProvenance::Malformed(vec![MISPLACED.to_string()])
        );
        // The fix: the same lines in the last paragraph.
        let fixed = "Add a door\n\nThe body.\n\nTask: T-7\nHarness: claude-code\nGates: ci\nCo-Authored-By: someone <a@example.invalid>\n";
        assert!(matches!(read_trailers(fixed), CommitProvenance::Valid(_)));
        // Prose that mentions a key, and a subject line, are not blocks.
        for fine in [
            "Fix\n\nTask: T-3 was hard.\n\nSigned-off-by: a",
            "Fix\n\nGates: ci, and Task: none, came up\nin review.\n\nSigned-off-by: a",
            "Task: T-1\n\nBody.",
        ] {
            assert_eq!(read_trailers(fine), CommitProvenance::None, "{fine}");
        }
    }

    #[test]
    fn work_package_ids_are_tasks() {
        let message = "IO-03: package signing\n\nBody.\n\nTask: IO-03\nHarness: claude-code\nGates: ci\nCo-Authored-By: someone\n";
        let CommitProvenance::Valid(t) = read_trailers(message) else {
            panic!("valid");
        };
        assert_eq!(t.task, TaskRef::WorkPackage("IO-03".into()));
        assert_eq!(t.task.to_string(), "IO-03");
        assert!(t.format().starts_with("Task: IO-03\n"));
        for good in ["UI-01", "AGENT-03", "T-4", "BUILD-108"] {
            assert!(TaskRef::parse(good).is_some(), "{good}");
        }
        for bad in [
            "ui-01", "UI-", "-01", "UI01", "T-x", "T-01a", "UI-1a", "U I-01", "T-",
        ] {
            assert_eq!(TaskRef::parse(bad), None, "{bad}");
        }
    }
}
