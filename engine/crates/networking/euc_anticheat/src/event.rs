//! Violation events: what a check found, about whom, and how much it matters.

use serde::{Deserialize, Serialize};

/// Who an event is about: the connection until online services binds an account to it, then
/// the account. Never an IP address or a device name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SubjectId {
    Connection(u32),
    Account(u64),
}

/// The check that raised an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ViolationKind {
    Movement,
    FireRate,
    LineOfSight,
    Input,
    Rpc,
    Integrity,
    Report,
}

impl ViolationKind {
    pub const ALL: [ViolationKind; 7] = [
        ViolationKind::Movement,
        ViolationKind::FireRate,
        ViolationKind::LineOfSight,
        ViolationKind::Input,
        ViolationKind::Rpc,
        ViolationKind::Integrity,
        ViolationKind::Report,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ViolationKind::Movement => "movement",
            ViolationKind::FireRate => "fire_rate",
            ViolationKind::LineOfSight => "line_of_sight",
            ViolationKind::Input => "input",
            ViolationKind::Rpc => "rpc",
            ViolationKind::Integrity => "integrity",
            ViolationKind::Report => "report",
        }
    }

    /// The rule checks with a measured false-positive rate under 0.1% on the clean bot set,
    /// which `anticheat.auto_restrict` may let restrict matchmaking without a person: speed and
    /// fire rate. Changing this list needs human review (spec, Human review required).
    pub fn auto_restrictable(self) -> bool {
        matches!(self, ViolationKind::Movement | ViolationKind::FireRate)
    }
}

/// How much an event matters. `Info` is counted only; `Review` opens or updates a case;
/// `Restrict` asks for a restriction, which only an auto-restrictable kind gets without a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    Info,
    Review,
    Restrict,
}

/// A small structured payload: a reason code the check defines, and what it measured against
/// what it allows (for a speed check, metres per second against the envelope). No screenshots,
/// no addresses, no free text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViolationDetail {
    pub code: u16,
    pub observed: f32,
    pub limit: f32,
}

/// One finding of a server check, a model, an integrity provider or a player report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViolationEvent {
    pub at_tick: u64,
    pub subject: SubjectId,
    pub kind: ViolationKind,
    pub severity: Severity,
    pub detail: ViolationDetail,
}

/// Gameplay may show it as a server log line.
impl euc_ecs::Event for ViolationEvent {}

/// A detection model's score for one feature row: `value` in 0..=1 and the model's reason code.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelScore {
    pub value: f32,
    pub reason: u16,
}
