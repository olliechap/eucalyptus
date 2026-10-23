//! Provenance trailers: the lines at the end of a commit message that name the board task a
//! commit was made for, the harness that made it and the gates it passed.
//!
//! ```text
//! Task: T-12
//! Harness: claude-code
//! Gates: ci, review
//! ```
//!
//! Provenance is read from git and never rewritten. A commit with none of the three trailers
//! has no provenance, which is not an error: this repository has many commits made before the
//! trailers existed.

use crate::harness::Harness;

/// The trailer keys, in the order [`TaskTrailers::format`] writes them.
pub const TRAILER_KEYS: [&str; 3] = ["Task", "Harness", "Gates"];

/// The trailers of a commit made for a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTrailers {
    /// The board task, `T-<id>` in the message.
    pub task: u64,
    /// A harness id from [`crate::HARNESSES`].
    pub harness: String,
    /// The gates the change passed, such as `ci` or `review`; at least one.
    pub gates: Vec<String>,
}

impl TaskTrailers {
    /// The three trailer lines, to end a commit message with (after a blank line).
    pub fn format(&self) -> String {
        format!(
            "Task: T-{}\nHarness: {}\nGates: {}",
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

/// Reads the trailers from the last paragraph of a commit message.
pub fn read_trailers(message: &str) -> CommitProvenance {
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
        let id = t.strip_prefix("T-").and_then(|n| n.parse::<u64>().ok());
        if id.is_none() {
            problems.push(format!("Task `{t}` is not a board task (T-<number>)"));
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
            task: 12,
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
        assert!(matches!(read_trailers(mixed), CommitProvenance::Valid(t) if t.task == 3));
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
        assert_eq!(problems, ["Task `12` is not a board task (T-<number>)"]);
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
}
