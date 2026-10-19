//! Provenance trailers: the `Eucalyptus-*` lines at the end of a commit message that say which
//! task, run, harness and approver a change came from. The names are agent orchestration's
//! (its "Provenance" section); this module writes and reads them as data.

use crate::CollabError;

/// The task a change answers, such as `T-12`.
pub const TASK: &str = "Eucalyptus-Task";
/// The harness run that made it, such as `R-12-01`.
pub const RUN: &str = "Eucalyptus-Run";
/// The harness, such as `claude-code`.
pub const HARNESS: &str = "Eucalyptus-Harness";
/// The audit-log range of the run's tool calls.
pub const AUDIT: &str = "Eucalyptus-Audit";
/// The gate report it passed.
pub const GATES: &str = "Eucalyptus-Gates";
/// The person who approved it, such as `human:alice (task T-12)`.
pub const APPROVED_BY: &str = "Eucalyptus-Approved-By";

/// Every trailer agent orchestration defines, in the order it writes them.
pub const ALL: [&str; 6] = [TASK, RUN, HARNESS, AUDIT, GATES, APPROVED_BY];

/// A task id as trailers write it: `12` gives `T-12`.
pub fn task_ref(task: &str) -> String {
    let task = task.trim().trim_start_matches('#');
    if task.starts_with("T-") {
        task.to_string()
    } else {
        format!("T-{task}")
    }
}

/// The `n`th run (from 1) of a task: `R-12-01`.
pub fn run_ref(task: &str, n: usize) -> String {
    let task = task_ref(task);
    format!("R-{}-{n:02}", task.trim_start_matches("T-"))
}

/// Where an agent's change came from, as orchestration's trailers record it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Provenance {
    /// The task id, such as `12`.
    pub task: String,
    pub run: Option<String>,
    pub harness: Option<String>,
    /// The person who marked the task done.
    pub approved_by: Option<String>,
}

impl Provenance {
    /// The trailers, in orchestration's order. Approval names the person and the task.
    pub fn trailers(&self) -> Vec<(String, String)> {
        let task = task_ref(&self.task);
        let mut out = vec![(TASK.to_string(), task.clone())];
        if let Some(run) = &self.run {
            out.push((RUN.to_string(), run.clone()));
        }
        if let Some(harness) = &self.harness {
            out.push((HARNESS.to_string(), harness.clone()));
        }
        if let Some(by) = &self.approved_by {
            out.push((
                APPROVED_BY.to_string(),
                format!("human:{} (task {task})", by.trim()),
            ));
        }
        out
    }
}

/// Why a trailer cannot go into a commit message, if it cannot.
pub fn check(key: &str, value: &str) -> Result<(), String> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!(
            "\"{key}\" is not a trailer name: use letters, digits and hyphens"
        ));
    }
    if value.trim().is_empty() {
        return Err(format!("{key} has no value"));
    }
    if value.contains(['\n', '\r']) {
        return Err(format!("{key} must fit on one line"));
    }
    Ok(())
}

/// A commit message: the description, a blank line, then one `Key: value` line per trailer.
pub fn compose(description: &str, trailers: &[(String, String)]) -> Result<String, CollabError> {
    let description = description.trim();
    if description.is_empty() {
        return Err(CollabError::Invalid(
            "a commit needs a description".to_string(),
        ));
    }
    for (key, value) in trailers {
        check(key, value).map_err(CollabError::Invalid)?;
    }
    let mut message = description.to_string();
    if !trailers.is_empty() {
        message.push_str("\n\n");
        let lines: Vec<String> = trailers
            .iter()
            .map(|(key, value)| format!("{key}: {}", value.trim()))
            .collect();
        message.push_str(&lines.join("\n"));
    }
    message.push('\n');
    Ok(message)
}

/// Splits a commit message into its body and its trailers: the last paragraph, when every line
/// in it is `Key: value`.
pub fn parse(message: &str) -> (String, Vec<(String, String)>) {
    let trimmed = message.trim_end();
    let (body, last) = match trimmed.rfind("\n\n") {
        Some(at) => (&trimmed[..at], &trimmed[at + 2..]),
        None => return (trimmed.to_string(), Vec::new()),
    };
    let mut trailers = Vec::new();
    for line in last.lines() {
        let Some((key, value)) = line.split_once(':') else {
            return (trimmed.to_string(), Vec::new());
        };
        if check(key, value).is_err() {
            return (trimmed.to_string(), Vec::new());
        }
        trailers.push((key.to_string(), value.trim().to_string()));
    }
    if trailers.is_empty() {
        return (trimmed.to_string(), Vec::new());
    }
    (body.trim_end().to_string(), trailers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_writes_orchestrations_trailers() {
        let provenance = Provenance {
            task: "12".into(),
            run: Some(run_ref("12", 2)),
            harness: Some("claude-code".into()),
            approved_by: Some("alice".into()),
        };
        let trailers = provenance.trailers();
        assert_eq!(
            trailers,
            [
                (TASK.to_string(), "T-12".to_string()),
                (RUN.to_string(), "R-12-02".to_string()),
                (HARNESS.to_string(), "claude-code".to_string()),
                (
                    APPROVED_BY.to_string(),
                    "human:alice (task T-12)".to_string()
                ),
            ]
        );
        let message = compose("Dress the crane base\n\nKit pieces only.", &trailers).unwrap();
        assert!(message.ends_with("Eucalyptus-Approved-By: human:alice (task T-12)\n"));
        let (body, read) = parse(&message);
        assert_eq!(body, "Dress the crane base\n\nKit pieces only.");
        assert_eq!(read, trailers);
        assert_eq!(task_ref("#7"), "T-7");
        assert_eq!(task_ref("T-7"), "T-7");
    }

    #[test]
    fn bad_trailers_and_empty_messages_are_refused() {
        assert!(compose("  ", &[]).is_err());
        assert!(compose("x", &[("Bad Key".into(), "v".into())]).is_err());
        assert!(compose("x", &[("K".into(), "two\nlines".into())]).is_err());
        assert!(compose("x", &[("K".into(), " ".into())]).is_err());
        assert_eq!(compose("x", &[]).unwrap(), "x\n");
    }

    #[test]
    fn a_last_paragraph_that_is_prose_is_not_trailers() {
        let (body, trailers) = parse("Fix it\n\nThis is: not a trailer line at all");
        assert!(trailers.is_empty());
        assert_eq!(body, "Fix it\n\nThis is: not a trailer line at all");
        let (_, trailers) = parse("One line only");
        assert!(trailers.is_empty());
    }
}
