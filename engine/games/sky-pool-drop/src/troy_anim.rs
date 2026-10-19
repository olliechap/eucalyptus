//! Troy's animation: his graph (`content/anim/troy.magraph`), the round's parameters on top of
//! the gameplay framework's, and the foot rig.
//!
//! The session carries the graph instance, pose and foot IK on Troy's entity, and the engine's
//! animation plugin evaluates them each fixed tick after physics: `gameplay.anim_params` writes
//! his movement (speed, mode, grounded, hanging and the rest), [`RoundParams`] adds the round's
//! stage, tuck, spread and the beam, and foot IK plants his feet on what is under them. The
//! graph eases his speed for its blend spaces, and foot IK keeps his soles out of the ground
//! and his feet on the beam he walks ([`beam_support`]). The client only draws the pose.

use euc_animation::{
    AnimError, AnimGraph, AnimGraphInstance, FootIk, FootIkSettings, FootSupport, Skeleton,
    SoleClamp,
};
use euc_math::Vec3;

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
pub const ROUND_PARAMS: [&str; 4] = ["stage", "tuck", "spread", "on_beam"];

/// The graph as shipped.
pub fn troy_graph() -> Result<AnimGraph, AnimError> {
    AnimGraph::from_ron(TROY_GRAPH_RON)
}

/// Every clip the graph plays, once each, in node order.
pub fn graph_clips(graph: &AnimGraph) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for node in &graph.nodes {
        if let euc_animation::GraphNode::Clip(c) = &node.node {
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
/// under the capsule's floor; a foot rises at most 0.35 m onto a step and drops 0.25 m. A
/// planted ball of the foot sits on the ground, as in `Idle_Loop`, and the ankle at least
/// 7 cm over it, so a blend of clips never tips a toe or a heel into the deck. His feet take
/// [`BEAM_EASE_S`] to come in over a beam and to go back to the clip's stance.
pub fn foot_rig(skeleton: &Skeleton) -> Result<FootIk, AnimError> {
    let mut ik = FootIk::from_names(
        skeleton,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )?
    .with_balls(skeleton, ["ball_l", "ball_r"])?;
    ik.settings = FootIkSettings {
        probe_up: 0.5,
        probe_down: 0.3,
        max_raise: 0.35,
        max_drop: 0.25,
        follow_speed: 3.0,
        max_tilt: 0.35,
        // The glTF rig faces +Z.
        knee_forward: Vec3::Z,
        sole: Some(SoleClamp {
            ball: 0.0,
            ankle: 0.07,
            max_lift: 0.12,
            lift_speed: 3.0,
        }),
        support_ease_s: BEAM_EASE_S,
    };
    Ok(ik)
}

/// How far inside a beam's edge his feet stay, metres.
pub const BEAM_MARGIN_M: f32 = 0.07;
/// Seconds his feet take to come in over a beam, or to go back to the clip's stance.
pub const BEAM_EASE_S: f32 = 0.2;

/// The beam he walks as his feet's support. The stand-in's stance is wider than the 0.6 m top,
/// and he turns into the wind, so a foot would stand past the edge; foot IK brings each foot
/// in across the beam until it is [`BEAM_MARGIN_M`] inside the edge.
pub fn beam_support(beam: &BeamTop) -> FootSupport {
    FootSupport::new(
        beam.from,
        beam.to.relative_to(beam.from),
        (beam.half_width - BEAM_MARGIN_M).max(0.0),
    )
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
                    || euc_gameplay::anim::ANIM_PARAM_NAMES.contains(&p.name.as_str()),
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
        use euc_editor_graph::GraphDomainAdapter;
        use euc_editor_graph_domains::AnimationAdapter;
        use std::sync::Arc;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("content/anim/troy.magraph");
        let adapter = AnimationAdapter::new();
        if std::env::var_os("SPD_WRITE_GRAPH").is_some() {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut doc = adapter.import(&text).unwrap();
            euc_editor_graph::layout::place_unplaced(
                &mut doc,
                Arc::new(AnimationAdapter::new()),
                euc_editor_graph::layout::DEFAULT_SWEEPS,
            );
            std::fs::write(&path, adapter.export(&doc).unwrap()).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // The file on disk is the one the game builds in.
        assert_eq!(AnimGraph::from_ron(&text).unwrap(), troy_graph().unwrap());
        let doc = adapter.import(&text).unwrap();
        assert_eq!(adapter.validate(&doc), Vec::new());
        // Every node has a place on the page, and saving it again changes nothing.
        let laid = euc_editor_graph::layout::place_unplaced(
            &mut doc.clone(),
            Arc::new(AnimationAdapter::new()),
            euc_editor_graph::layout::DEFAULT_SWEEPS,
        );
        assert_eq!(
            laid, 0,
            "the file has no layout; run with SPD_WRITE_GRAPH=1"
        );
        assert_eq!(adapter.export(&doc).unwrap(), text);
    }
}
