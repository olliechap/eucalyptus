//! Troy's animation: his graph (`content/anim/troy.magraph`), the round's parameters on top of
//! the gameplay framework's, and the foot rig.
//!
//! The session carries the graph instance, pose and foot IK on Troy's entity, and the engine's
//! animation plugin evaluates them each fixed tick after physics: `gameplay.anim_params` writes
//! his movement (speed, mode, grounded, hanging and the rest), [`RoundParams`] adds the round's
//! stage, tuck, spread and the beam, and the eased `pace` the blend spaces read
//! ([`ease_pace`]), and foot IK plants his feet on what is under them. After the tick the
//! session keeps his feet on a beam and out of the ground ([`Feet`]). The client only draws
//! the pose.

use mer_animation::{
    AnimError, AnimGraph, AnimGraphInstance, BoneFlag, FootIk, FootIkSettings, IkCtx, IkGoal,
    IkSolver, Placement, Pose, Skeleton, TwoBoneIk,
};
use mer_ecs::Component;
use mer_gameplay::camera::quat_mul;
use mer_math::{Quat, Transform, Vec3};

use crate::round::Phase;
use crate::scene::BeamTop;

/// The graph the game ships. The studio's Graphs page opens and edits the file.
pub const TROY_GRAPH_RON: &str = include_str!("../content/anim/troy.magraph");

/// Troy's model, under the content folder.
pub const TROY_RIG: &str = "meshes/troy/troy_standin.glb";

/// The graph's state machine.
pub const MACHINE: &str = "troy";

/// The drop's spread, built in code from the model's clips until it has one.
pub const SPREAD_POSE: &str = "Spread_Pose";

/// Clips the game builds in code instead of reading from the model.
pub const BUILT_CLIPS: [&str; 1] = [SPREAD_POSE];

/// Parameters the round writes; the gameplay framework writes the rest.
pub const ROUND_PARAMS: [&str; 5] = ["pace", "stage", "tuck", "spread", "on_beam"];

/// Seconds `pace` takes to close most of the gap to his speed (a time constant).
pub const PACE_EASE_S: f32 = 0.1;

/// The graph's `pace` after a tick of `dt`: his speed, eased. Movement starts and stops him
/// in a few ticks, and a grab or a landing zeroes his speed at once; the blend spaces follow
/// the eased pace so the stride never snaps, and a state fading out keeps its stride.
pub fn ease_pace(pace: f32, speed: f32, dt: f32) -> f32 {
    if !speed.is_finite() {
        return pace;
    }
    let k = 1.0 - (-dt.max(0.0) / PACE_EASE_S).exp();
    pace + (speed - pace) * k
}

/// The graph as shipped.
pub fn troy_graph() -> Result<AnimGraph, AnimError> {
    AnimGraph::from_ron(TROY_GRAPH_RON)
}

/// Every clip the graph plays, once each, in node order.
pub fn graph_clips(graph: &AnimGraph) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for node in &graph.nodes {
        if let mer_animation::GraphNode::Clip(c) = &node.node {
            if !out.contains(&c.clip) {
                out.push(c.clip.clone());
            }
        }
    }
    out
}

/// The round's stage as the graph's `stage` parameter.
pub fn stage(phase: Phase) -> u32 {
    match phase {
        Phase::Climbing | Phase::CameraBeat | Phase::Walking => 0,
        Phase::InCage | Phase::Riding => 1,
        Phase::Falling => 2,
        Phase::Slabbed { .. } => 3,
        Phase::Landed { .. } => 4,
        Phase::Over => 5,
    }
}

/// What the round tells the graph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoundParams {
    pub stage: u32,
    pub tuck: bool,
    pub spread: bool,
    pub on_beam: bool,
}

impl RoundParams {
    /// Writes the parameters a graph declares; others are left alone.
    pub fn write(&self, graph: &mut AnimGraphInstance) {
        let _ = graph.set_int("stage", self.stage);
        let _ = graph.set_bool("tuck", self.tuck);
        let _ = graph.set_bool("spread", self.spread);
        let _ = graph.set_bool("on_beam", self.on_beam);
    }

    /// Whether his feet stand on something the game moves him with: the hoist's floor. The
    /// gameplay framework turns foot IK off outside its own grounded modes; the round turns it
    /// back on here.
    pub fn feet_on_floor(&self) -> bool {
        self.stage == 1
    }
}

/// Foot IK for the model's legs: probes start half a metre over each ankle and reach 0.3 m
/// under the capsule's floor; a foot rises at most 0.35 m onto a step and drops 0.25 m.
pub fn foot_rig(skeleton: &Skeleton) -> Result<FootIk, AnimError> {
    let mut ik = FootIk::from_names(
        skeleton,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )?;
    ik.settings = FootIkSettings {
        probe_up: 0.5,
        probe_down: 0.3,
        max_raise: 0.35,
        max_drop: 0.25,
        follow_speed: 3.0,
        max_tilt: 0.35,
        // The glTF rig faces +Z.
        knee_forward: Vec3::Z,
        ..FootIkSettings::default()
    };
    Ok(ik)
}

/// How far inside a beam's edge his feet stay, metres.
pub const BEAM_MARGIN_M: f32 = 0.07;
/// Seconds his feet take to come in over a beam, or to go back to the clip's stance.
pub const BEAM_EASE_S: f32 = 0.2;
/// Height of the ball of the foot over the ground when it is planted, as in `Idle_Loop`.
pub const BALL_FLOOR_M: f32 = 0.0;
/// Lowest the ankle goes over the ground; the heel is under it.
pub const ANKLE_FLOOR_M: f32 = 0.07;
/// Most a foot is lifted out of the ground, metres.
pub const MAX_LIFT_M: f32 = 0.12;
/// How fast a lift follows, metres per second.
pub const LIFT_SPEED_M_S: f32 = 3.0;

/// Troy's feet after the engine's foot IK, which keeps each foot at the clip's height over the
/// ground under it. On a beam the stand-in's stance is wider than the 0.6 m top, and he turns
/// into the wind, so a foot would stand past the edge; this pulls each foot in across the beam
/// until it is [`BEAM_MARGIN_M`] inside the edge, onto the top. Blending clips can also tip a
/// toe or a heel into the ground; this lifts it out. Both are two-bone IK on the legs, keeping
/// each foot's turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Feet {
    /// The ball-of-the-foot joints, left and right.
    pub balls: [u16; 2],
    /// How far in over the beam the feet are, 0 to 1.
    pub beam_weight: f32,
    /// The beam they come in over, kept while they ease back out.
    pub beam: Option<BeamTop>,
    /// Each foot's lift out of the ground, carried between ticks.
    pub lift: [f32; 2],
}

impl Component for Feet {}

impl Feet {
    pub fn new(skeleton: &Skeleton) -> Result<Self, AnimError> {
        let find = |n: &str| {
            skeleton
                .find(n)
                .ok_or_else(|| AnimError::Ik(format!("no joint named {n}")))
        };
        Ok(Self {
            balls: [find("ball_l")?, find("ball_r")?],
            beam_weight: 0.0,
            beam: None,
            lift: [0.0; 2],
        })
    }

    /// Adjusts `pose`, which the engine's foot IK `ik` has just solved, for one tick of `dt`.
    /// `beam` is the beam he walks on, if any; `placement` is the model's place in the world.
    pub fn apply(
        &mut self,
        pose: &mut Pose,
        skeleton: &Skeleton,
        ik: &FootIk,
        placement: Placement,
        beam: Option<BeamTop>,
        dt: f32,
    ) -> Result<(), AnimError> {
        let ease = dt / BEAM_EASE_S;
        match beam {
            Some(b) => {
                self.beam = Some(b);
                self.beam_weight = (self.beam_weight + ease).min(1.0);
            }
            None => {
                self.beam_weight = (self.beam_weight - ease).max(0.0);
                if self.beam_weight == 0.0 {
                    self.beam = None;
                }
            }
        }
        // Foot IK is on where his feet are on something.
        let planted = ik.weight.clamp(0.0, 1.0);
        let beam = self.beam.map(|b| {
            let centre = placement.to_model(b.from);
            let across = placement
                .rotation
                .inverse()
                .rotate(b.across())
                .normalize_or_zero();
            (centre, across, (b.half_width - BEAM_MARGIN_M).max(0.0))
        });
        let mut model = vec![Transform::default(); skeleton.len()];
        for (i, leg) in ik.legs.iter().enumerate() {
            pose.model_transforms(skeleton, &mut model);
            let ankle = model[leg.ankle as usize];
            let ball = model[self.balls[i] as usize].translation;
            let mut d = Vec3::ZERO;
            // The engine's offset is the height of the ground it found under the foot.
            let mut ground = ik.offsets[i];
            if let Some((centre, across, limit)) = beam {
                let off = |p: Vec3| (p - centre).dot(across);
                let (lo, hi) = (
                    off(ankle.translation).min(off(ball)),
                    off(ankle.translation).max(off(ball)),
                );
                let shift = if hi > limit {
                    limit - hi
                } else if lo < -limit {
                    -limit - lo
                } else {
                    0.0
                };
                d = d + across * (shift * self.beam_weight);
                // Onto the top, whatever the probe found beside it.
                let onto = (centre.y - ground) * self.beam_weight * planted;
                d.y += onto;
                ground += onto;
            }
            let want = if planted > 0.0 {
                (ground + BALL_FLOOR_M - (ball.y + d.y))
                    .max(ground + ANKLE_FLOOR_M - (ankle.translation.y + d.y))
                    .clamp(0.0, MAX_LIFT_M)
            } else {
                0.0
            };
            let step = LIFT_SPEED_M_S * dt;
            self.lift[i] += (want - self.lift[i]).clamp(-step, step);
            d.y += self.lift[i];
            if d.length() < 1e-5 {
                continue;
            }
            TwoBoneIk.solve(
                pose,
                &IkGoal {
                    chain: [leg.hip, leg.knee, leg.ankle],
                    target: ankle.translation + d,
                    pole: ik.settings.knee_forward,
                    weight: 1.0,
                },
                &IkCtx {
                    skeleton,
                    ground: &[],
                },
            )?;
            // The foot keeps its turn in model space.
            pose.model_transforms(skeleton, &mut model);
            let knee = model[leg.knee as usize].rotation;
            let a = leg.ankle as usize;
            pose.rotation[a] = unit(quat_mul(knee.inverse(), ankle.rotation));
            pose.flags[a] = BoneFlag::Ik;
        }
        Ok(())
    }
}

fn unit(q: Quat) -> Quat {
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if n > 1e-8 && n.is_finite() {
        Quat {
            x: q.x / n,
            y: q.y / n,
            z: q.z / n,
            w: q.w / n,
        }
    } else {
        Quat::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_graph_reads_and_names_the_round_parameters() {
        let graph = troy_graph().unwrap();
        assert_eq!(graph.root, "main");
        for name in ROUND_PARAMS {
            assert!(
                graph.parameters.iter().any(|p| p.name == name),
                "the graph does not declare {name}"
            );
        }
        // The gameplay framework's parameters the graph reads are ones it writes.
        for p in &graph.parameters {
            assert!(
                ROUND_PARAMS.contains(&p.name.as_str())
                    || mer_gameplay::anim::ANIM_PARAM_NAMES.contains(&p.name.as_str()),
                "nothing writes {}",
                p.name
            );
        }
        let clips = graph_clips(&graph);
        assert!(clips.contains(&SPREAD_POSE.to_string()));
        assert!(clips.contains(&"Idle_Rail_Loop".to_string()));
        assert_eq!(stage(Phase::Riding), 1);
        assert_eq!(stage(Phase::Landed { left_s: 1.0 }), 4);
    }

    /// The file opens in the studio's Graphs page with no diagnostics: the animation domain's
    /// checks, then binding to the test biped. `SPD_WRITE_GRAPH=1` lays out the nodes the file
    /// has no place for and writes it again, keeping its comments.
    #[test]
    fn the_graph_opens_and_validates_in_the_graphs_page() {
        use mer_editor_graph::GraphDomainAdapter;
        use mer_editor_graph_domains::AnimationAdapter;
        use std::sync::Arc;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("content/anim/troy.magraph");
        let adapter = AnimationAdapter::new();
        if std::env::var_os("SPD_WRITE_GRAPH").is_some() {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut doc = adapter.import(&text).unwrap();
            mer_editor_graph::layout::place_unplaced(
                &mut doc,
                Arc::new(AnimationAdapter::new()),
                mer_editor_graph::layout::DEFAULT_SWEEPS,
            );
            std::fs::write(&path, adapter.export(&doc).unwrap()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // The file on disk is the one the game builds in.
        assert_eq!(AnimGraph::from_ron(&text).unwrap(), troy_graph().unwrap());
        let doc = adapter.import(&text).unwrap();
        assert_eq!(adapter.validate(&doc), Vec::new());
        // Every node has a place on the page, and saving it again changes nothing.
        let laid = mer_editor_graph::layout::place_unplaced(
            &mut doc.clone(),
            Arc::new(AnimationAdapter::new()),
            mer_editor_graph::layout::DEFAULT_SWEEPS,
        );
        assert_eq!(
            laid, 0,
            "the file has no layout; run with SPD_WRITE_GRAPH=1"
        );
        assert_eq!(adapter.export(&doc).unwrap(), text);
    }
}
