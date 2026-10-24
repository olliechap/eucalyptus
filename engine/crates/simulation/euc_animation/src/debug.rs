//! What the inspector, agents and debug draw see of animation (ANIM-02): a reflected snapshot of
//! a graph instance's state (montages included), and skeleton and foot IK goal lines.
//!
//! The snapshot is made on request, outside evaluation, so reading it never slows a tick.

use euc_diagnostics::DebugDraw;
use euc_ecs::Component;
use euc_math::{Transform, Vec3, WorldPos};
use euc_reflect::Reflect;

use crate::pose::Placement;
use crate::{AnimGraphInstance, ParamValue, Pose, Skeleton};

/// Half the size of the cross drawn at a foot IK goal, in metres.
pub const IK_GOAL_SIZE: f32 = 0.05;

/// One parameter of a graph and its value as set.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct ParamState {
    pub name: String,
    pub value: ParamValue,
    /// What the graph reads, where it differs from `value` (an eased float).
    pub read: Option<f32>,
}

/// One state machine: where it is and how far through a crossfade.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct MachineState {
    pub name: String,
    pub state: String,
    pub time_in_state: f32,
    /// Weight of the incoming state, 1 when no crossfade runs.
    pub crossfade: f32,
}

/// A montage playing on a slot.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct MontageView {
    pub slot: String,
    pub montage: String,
    pub section: String,
    /// Clip time, seconds.
    pub time_s: f32,
    /// Its weight over the slot's input.
    pub weight: f32,
}

/// A graph instance's state as reflected data, for the inspector and the `anim.*` tools.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct AnimGraphState {
    pub graph: String,
    pub params: Vec<ParamState>,
    pub machines: Vec<MachineState>,
    /// The montages playing, by slot.
    pub montages: Vec<MontageView>,
}

impl AnimGraphInstance {
    /// The instance's parameters and machines as reflected data. It allocates, so call it
    /// from tools and views, not from evaluation.
    pub fn state_view(&self) -> AnimGraphState {
        let graph = self.graph();
        let params = graph
            .param_names()
            .zip(&self.params.values)
            .map(|(name, value)| {
                let read = self.read_float(name).filter(|r| match value {
                    ParamValue::Float(v) => r != v,
                    _ => false,
                });
                ParamState {
                    name: name.to_string(),
                    value: *value,
                    read,
                }
            })
            .collect();
        let machines = graph
            .machines
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let i = i as u16;
                MachineState {
                    name: m.name.clone(),
                    state: self
                        .state(i)
                        .and_then(|s| graph.state_name(i, s))
                        .unwrap_or_default()
                        .to_string(),
                    time_in_state: self.time_in_state(i),
                    crossfade: self.crossfade_weight(i),
                }
            })
            .collect();
        let montages = graph
            .slot_names()
            .filter_map(|slot| {
                let m = self.montage(slot)?;
                Some(MontageView {
                    slot: slot.to_string(),
                    montage: graph.montage_name(m.montage)?.to_string(),
                    section: graph
                        .section_name(m.montage, m.section)
                        .unwrap_or_default()
                        .to_string(),
                    time_s: m.time_s,
                    weight: self.montage_weight(slot),
                })
            })
            .collect();
        AnimGraphState {
            graph: graph.source.name.clone(),
            params,
            machines,
            montages,
        }
    }
}

/// The model-space ankle targets of the last foot IK solve, left then right. `anim.evaluate`
/// writes it beside each [`crate::FootIk`] it solves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IkGoals(pub [Vec3; 2]);

impl Component for IkGoals {}

/// A line from each joint to its parent, offset from `origin`. `scratch` holds the model-space
/// transforms and keeps its capacity between calls.
pub fn draw_skeleton(
    pose: &Pose,
    skeleton: &Skeleton,
    placement: Placement,
    origin: WorldPos,
    scratch: &mut Vec<Transform>,
    out: &mut DebugDraw,
) {
    let n = pose.len().min(skeleton.len());
    scratch.clear();
    scratch.resize(n, Transform::IDENTITY);
    pose.model_transforms(skeleton, scratch);
    let at = |p: Vec3| placement.to_world(p).relative_to(origin);
    for joint in 0..n {
        if let Some(parent) = skeleton.parent(joint as u16)
            && (parent as usize) < n
        {
            out.line(
                at(scratch[parent as usize].translation),
                at(scratch[joint].translation),
            );
        }
    }
}

/// A three-line cross at each foot IK goal, offset from `origin`.
pub fn draw_ik_goals(goals: &IkGoals, placement: Placement, origin: WorldPos, out: &mut DebugDraw) {
    for target in goals.0 {
        let centre = placement.to_world(target).relative_to(origin);
        for axis in [Vec3::new(1.0, 0.0, 0.0), Vec3::UP, Vec3::new(0.0, 0.0, 1.0)] {
            let d = axis * IK_GOAL_SIZE;
            out.line(centre - d, centre + d);
        }
    }
}
