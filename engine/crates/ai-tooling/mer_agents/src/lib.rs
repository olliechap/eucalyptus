//! Milestone 1 stub of `mer_agents`.
//!
//! Intake, planning, the sandbox note, and the approval line are recorded locally.
//! This crate does not open a socket and does not call a model.

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentKind {
    Ask,
    Task,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskRequest {
    pub id: u64,
    pub prompt: String,
    pub kind: IntentKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedTask {
    pub id: u64,
    pub intent: String,
    pub kind: IntentKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPlan {
    pub tasks: Vec<RecordedTask>,
    pub rationale: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxNote {
    pub provisioned: bool,
    pub network: bool,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalLine {
    pub gate: &'static str,
    pub approved: bool,
    pub line: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Planner,
    Implementer,
    Reviewer,
    Tester,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleNote {
    pub role: Role,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentNote {
    pub kind: &'static str,
    pub suggestion: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StubTurn {
    pub intake: TaskRequest,
    pub plan: TaskPlan,
    pub roles: Vec<RoleNote>,
    pub sandbox: SandboxNote,
    pub approval: ApprovalLine,
    pub reply: String,
}

#[derive(Default)]
pub struct Orchestrator {
    next_id: u64,
    turns: Vec<StubTurn>,
    content: Vec<ContentNote>,
}

impl Orchestrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn submit(&mut self, prompt: &str, kind: IntentKind) -> StubTurn {
        let turn = self.record(prompt, kind);
        self.turns.push(turn.clone());
        turn
    }

    pub fn turns(&self) -> &[StubTurn] {
        &self.turns
    }

    /// Always zero. The stub has no model gateway.
    pub fn network_calls(&self) -> usize {
        0
    }

    /// Records a content suggestion. Nothing is generated and nothing is sent.
    pub fn suggest_content(
        &mut self,
        kind: &'static str,
        suggestion: impl Into<String>,
    ) -> ContentNote {
        let note = ContentNote {
            kind,
            suggestion: suggestion.into(),
        };
        self.content.push(note.clone());
        note
    }

    pub fn content(&self) -> &[ContentNote] {
        &self.content
    }

    fn record(&mut self, prompt: &str, kind: IntentKind) -> StubTurn {
        self.next_id += 1;
        let id = self.next_id;
        let prompt = prompt.trim().to_string();
        let intake = TaskRequest {
            id,
            prompt: prompt.clone(),
            kind,
        };
        let task = RecordedTask {
            id,
            intent: prompt.clone(),
            kind,
        };
        let plan = TaskPlan {
            rationale: format!(
                "Planner recorded task {id} ({kind:?}). The text is stored here. It was not sent to a model."
            ),
            tasks: vec![task],
        };
        let sandbox = SandboxNote {
            provisioned: false,
            network: false,
            note: "Sandbox note: no workspace was created. No network call was made.".to_string(),
        };
        let approval = match kind {
            IntentKind::Ask => ApprovalLine {
                gate: "none",
                approved: false,
                line: "Approval: Ask is read-only. There is no gate, and nothing is written."
                    .to_string(),
            },
            IntentKind::Task => ApprovalLine {
                gate: "human-required",
                approved: false,
                line: "Approval: human required before anything can land. Nothing is approved."
                    .to_string(),
            },
        };
        let roles = match kind {
            IntentKind::Ask => vec![RoleNote {
                role: Role::Planner,
                note: "Planner recorded the question. No model was called.".into(),
            }],
            IntentKind::Task => vec![
                RoleNote {
                    role: Role::Planner,
                    note: "Planner recorded the task.".into(),
                },
                RoleNote {
                    role: Role::Implementer,
                    note: "Implementer is recorded. No edit was made.".into(),
                },
                RoleNote {
                    role: Role::Reviewer,
                    note: "Reviewer is recorded. No diff was sent.".into(),
                },
                RoleNote {
                    role: Role::Tester,
                    note: "Tester is recorded. No suite was launched.".into(),
                },
            ],
        };
        let reply = format!(
            "Intake accepted prompt {id} from the intent pane.\n{}\n{}\n{}",
            plan.rationale, sandbox.note, approval.line
        );
        StubTurn {
            intake,
            plan,
            roles,
            sandbox,
            approval,
            reply,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_records_intake_plan_sandbox_and_approval_without_network() {
        let mut agents = Orchestrator::new();
        let turn = agents.submit("  draw a coin that follows the pointer  ", IntentKind::Task);
        assert_eq!(turn.intake.prompt, "draw a coin that follows the pointer");
        assert_eq!(turn.plan.tasks.len(), 1);
        assert_eq!(turn.plan.tasks[0].intent, turn.intake.prompt);
        assert!(!turn.sandbox.provisioned);
        assert!(!turn.sandbox.network);
        assert!(turn.sandbox.note.contains("No network"));
        assert_eq!(turn.approval.gate, "human-required");
        assert!(!turn.approval.approved);
        assert!(turn.roles.iter().any(|role| role.role == Role::Tester));
        let note = agents.suggest_content("placement", "move the prop");
        assert_eq!(note.kind, "placement");
        assert_eq!(agents.network_calls(), 0);
        assert_eq!(agents.network_calls(), 0);
        assert_eq!(agents.turns().len(), 1);
        assert!(turn.reply.contains("Intake"));
        assert!(!turn.reply.to_lowercase().contains("http"));
    }

    #[test]
    fn ask_does_not_open_a_write_gate() {
        let mut agents = Orchestrator::new();
        let turn = agents.submit("what is the kernel?", IntentKind::Ask);
        assert_eq!(turn.approval.gate, "none");
        assert!(turn.approval.line.contains("read-only"));
    }
}
