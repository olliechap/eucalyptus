//! NPC and bot behaviour. Brains decide on a schedule (BEH-01) through a state machine (BEH-08)
//! hosting behaviour trees (BEH-03) over a typed blackboard (BEH-02), and write action requests
//! that gameplay executes the way it executes a player's input. Also a crowd score shaped by
//! utility response curves.
//!
//! Behaviour is deterministic: brains think in entity order with random streams split from one
//! seed, and nothing in this crate reads the wall clock or iterates a hash map.

#![forbid(unsafe_code)]

mod actions;
#[cfg(feature = "tools")]
mod agent_surface;
mod asset;
mod blackboard;
mod combat;
mod cover;
mod debug;
mod eqs;
pub mod hsm;
mod perception;
mod runtime;
mod scheduler;
mod sight;
mod tasks;
mod tree;

pub use actions::{ActionOutcome, ActionResult, BrainActions};
#[cfg(feature = "tools")]
pub use agent_surface::AiSurface;
pub use asset::{BrainAsset, BrainAssetDef, BrainLibrary, BRAIN_FORMAT_VERSION};
pub use blackboard::{BbChangeMask, BbDyn, BbKey, BbKeyDef, BbLayout, BbType, BbValue, Blackboard};
pub use combat::{
    aim_with_error, coordinate_squads, AttackTokens, CombatTuning, Difficulty, DifficultyTier,
    Squad, SquadMember, SquadRole, KEY_ROLE, KEY_SHOOTERS, KEY_TARGET, KEY_TARGET_POS, KEY_TOKEN,
    SQUADS,
};
pub use cover::{
    cook_cover, CoverCandidate, CoverCookConfig, CoverHeight, CoverIndex, CoverPoint, CoverPointId,
    COVER_CELL_M, COVER_FORMAT_VERSION,
};
pub use debug::{
    debug_draw, inspect_brain, BrainInspection, BrainTrace, BrainTraceRecord, InspectedKey,
    KeyValue, TracedActions, TracedTarget, TRACE_RECORDS,
};
pub use eqs::{
    EqsCandidate, EqsContext, EqsContexts, EqsEnv, EqsGenerator, EqsLibrary, EqsMode, EqsQueryDef,
    EqsResult, EqsRun, EqsScheduler, EqsTest, EqsTestDef, EqsTicket, EQS_MAX_CANDIDATES,
    EQS_MAX_TESTS, EQS_PATH_MAX_NODES, EQS_SLICE,
};
pub use hsm::{Hsm, HsmDef, StateDef, TransitionDef, WhenDef};
pub use perception::{
    perceive, Awareness, Perceivable, Perceiver, Perception, PerceptionConfig, PerceptionMemory,
    PerceptionStats, SenseKind, Stimulus, StimulusKind, TargetMemory, PERCEIVE, SPAN_PERCEIVE,
};
pub use runtime::{
    run_brains, think, BehaviorPlugin, BrainClock, BrainRuntime, ThinkParts, AI_ACCESS, DECIDE,
    MAX_KEPT_TRANSITIONS,
};
pub use scheduler::{
    AiLod, Brain, BrainAssetId, BrainFlags, BrainScheduler, BrainSlot, FactionId, SchedulerStats,
    ThinkReason, WakeReason, SETTING_KEYS,
};
pub use sight::SightBlockers;
pub use tree::{
    AbortMode, BehaviorTree, BrainCtx, BtNode, BtNodeDef, BtRunner, BtState, BtStatus, BtTask,
    BtTaskRegistry, BtTrace, CmpOp, NodeState, Param, ParamDef, TaskParams, TREE_FORMAT_VERSION,
};

/// Why a brain asset or a request was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum BehaviorError {
    UnknownTask(String, String),
    MissingKey(String, String),
    InvalidAsset(String),
    BudgetExceeded,
}

impl std::fmt::Display for BehaviorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTask(t, tree) => write!(f, "unknown task {t} in tree {tree}"),
            Self::MissingKey(k, l) => write!(f, "blackboard key {k} missing in {l}"),
            Self::InvalidAsset(why) => write!(f, "brain asset invalid: {why}"),
            Self::BudgetExceeded => write!(f, "AI memory budget exceeded"),
        }
    }
}

impl std::error::Error for BehaviorError {}

/// Maps a consideration input to a score in [0, 1].
#[derive(Clone, Debug, PartialEq)]
pub enum ResponseCurve {
    /// `m * x + b`.
    Linear { m: f32, b: f32 },
    /// `1 / (1 + e^(-k (x - x0)))`.
    Logistic { k: f32, x0: f32 },
    /// `x^k` for x in [0, 1].
    Exponential { k: f32 },
    /// Straight lines between `(x, y)` points sorted by x; flat outside them.
    Piecewise(Vec<(f32, f32)>),
}

impl ResponseCurve {
    /// The score for `x`, clamped to [0, 1]. Non-finite results score 0.
    pub fn eval(&self, x: f32) -> f32 {
        let y = match self {
            Self::Linear { m, b } => m * x + b,
            Self::Logistic { k, x0 } => 1.0 / (1.0 + euc_math::det::exp(-k * (x - x0))),
            Self::Exponential { k } => euc_math::det::pow(x.clamp(0.0, 1.0), k.max(0.0)),
            Self::Piecewise(points) => piecewise(points, x),
        };
        if y.is_finite() {
            y.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

fn piecewise(points: &[(f32, f32)], x: f32) -> f32 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    if x <= first.0 {
        return first.1;
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            if x1 <= x0 {
                return y1;
            }
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    points[points.len() - 1].1
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrowdScore {
    pub total: i32,
}

impl CrowdScore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds points; negative awards are ignored.
    pub fn award(&mut self, points: i32) {
        self.total = self.total.saturating_add(points.max(0));
    }

    /// Scores one moment, such as a landing: `curve(value)` of `max_points`, rounded.
    /// Returns the points awarded.
    pub fn judge(&mut self, curve: &ResponseCurve, value: f32, max_points: i32) -> i32 {
        let points = (curve.eval(value) * max_points.max(0) as f32).round() as i32;
        self.award(points);
        points
    }
}

pub fn combat_enabled() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_accumulates_and_combat_stays_off() {
        let mut score = CrowdScore::new();
        score.award(2);
        score.award(-5);
        assert_eq!(score.total, 2);
        assert!(!combat_enabled());
    }

    #[test]
    fn curves_shape_and_clamp() {
        let linear = ResponseCurve::Linear { m: 0.5, b: 0.25 };
        assert_eq!(linear.eval(1.0), 0.75);
        assert_eq!(linear.eval(10.0), 1.0);
        let logistic = ResponseCurve::Logistic { k: 10.0, x0: 0.5 };
        assert!((logistic.eval(0.5) - 0.5).abs() < 1e-6);
        assert!(logistic.eval(0.0) < 0.01 && logistic.eval(1.0) > 0.99);
        let exp = ResponseCurve::Exponential { k: 2.0 };
        assert!((exp.eval(0.5) - 0.25).abs() < 1e-6);
        let steps = ResponseCurve::Piecewise(vec![(0.0, 0.0), (1.0, 1.0), (2.0, 0.5)]);
        assert_eq!(steps.eval(1.5), 0.75);
        assert_eq!(steps.eval(-3.0), 0.0);
        assert_eq!(ResponseCurve::Piecewise(Vec::new()).eval(1.0), 0.0);
        assert_eq!(linear.eval(f32::NAN), 0.0);
    }

    #[test]
    fn crowd_judges_a_landing() {
        let mut crowd = CrowdScore::new();
        // Quality in [0, 1]: a clean landing scores high, a scrappy one little.
        let curve = ResponseCurve::Logistic { k: 12.0, x0: 0.5 };
        let clean = crowd.judge(&curve, 0.9, 100);
        let scrappy = crowd.judge(&curve, 0.2, 100);
        assert!(clean > 95 && scrappy < 5, "{clean} {scrappy}");
        assert_eq!(crowd.total, clean + scrappy);
        assert_eq!(crowd.judge(&curve, 0.9, -10), 0);
    }
}
