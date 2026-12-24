//! Animation v1: skeletons, clips, graphs, root motion, foot IK and the skinning palette.
//!
//! - [`Skeleton`] comes from the asset pipeline's imported skin ([`Skeleton::from_ir`],
//!   [`Skeleton::from_scene`]): names, parents, rest pose, inverse binds. A [`SkeletonRig`]
//!   adds named [`Socket`]s and a [`HumanoidMap`]; a [`Retarget`] between two mapped skeletons
//!   moves poses across, and [`AnimClip::retarget`] bakes a clip for another biped at cook time.
//! - [`AnimClip`] maps an imported clip ([`AnimClip::from_ir`], glTF step, linear and cubic
//!   keys) or the pipeline's compressed clip ([`AnimClip::from_compressed`]) onto a skeleton
//!   and samples per-joint TRS into a [`Pose`] without allocating. [`cook_clip`] cooks a clip
//!   with its notifies into a `.mclip` ([`AnimClip::from_mclip`] reads it back).
//! - [`AnimGraph`] is the `.magraph` RON asset: parameters, clip nodes, 1D and 2D blend
//!   spaces, lerp, additive and layered blends, and state machines with conditions and timed
//!   crossfades, and slot nodes where gameplay plays one-shot [`MontageDecl`] montages with
//!   sections, blend in and out ([`AnimGraphInstance::play_montage`]). [`AnimGraph::cook`]
//!   checks and canonicalises it; [`AnimGraph::bind`] resolves it against a skeleton and clips;
//!   [`AnimGraphInstance::hot_reload`] swaps an edited graph in, keeping state by name;
//!   [`AnimGraphInstance::evaluate`] advances it one fixed tick, a pure function of the graph,
//!   parameters, phases and `dt`, and emits [`AnimNotify`]s and a [`RootMotionDelta`].
//! - The capsule is authoritative. In-place clips follow it (speed-synced playback); clips
//!   marked `root_motion` hold their root joint in place and hand the motion to gameplay as a
//!   [`RootMotionDelta`], which gameplay applies inside its movement step.
//! - [`TwoBoneIk`] and [`FootIk`] plant feet on ground hits gathered from physics before the
//!   solve, lowering the pelvis when one foot is lower. A [`SoleClamp`] keeps the ball of each
//!   foot and its ankle out of the ground, and a [`FootSupport`] keeps the feet on a narrow
//!   support such as a beam.
//! - A float parameter can ease ([`ParamDecl::ease_s`]): the graph reads a value that follows
//!   the one set, so a speed zeroed in one tick slows the stride instead of snapping it.
//! - [`Pose::write_palette`] fills the [`SkinningPalette`]: `[Mat3x4]`, world times inverse
//!   bind, camera-relative, current and previous. It is the only skinning output.
//! - [`AnimGraphInstance::state_view`] is the instance's state as reflected data, and
//!   [`draw_skeleton`] and [`draw_ik_goals`] draw a pose and its foot IK goals as debug lines.
//! - [`AnimationPlugin`] runs `anim.evaluate` after physics on the fixed tick and
//!   `anim.palette` in extract. Far characters evaluate every 2nd or 4th tick and blend in
//!   between ([`AnimLod`]); crowds without a graph advance a [`PhaseOnly`] clip phase.
//!
//! - [`FabrikIk`] bends a chain of up to [`MAX_FABRIK_JOINTS`] joints to a target. A
//!   [`MotionWarp`] bends a root-motion montage so the character ends a window of it at a
//!   [`WarpTarget`] (vaults, doors, mounting). A [`RiderSeat`] puts a rider on a socket of its
//!   mount (`anim.mounts`), and a [`RiderLean`] tilts the rider into the mount's acceleration.
//!
//! - A [`RagdollRig`] binds a [`RagdollProfile`] to a skeleton, spawns physics' ragdoll from a
//!   pose with the pose's velocities, and reads the bodies back into a pose.
//!
//! - Motion matching (ANIM-10): a [`MotionDatabase`] of foot, hip and trajectory features built
//!   from clips, searched exactly through boxes of rows; a [`MotionMatcher`] that searches when
//!   due, switches only for a 10% gain or at a one-shot's end and crossfades; and
//!   `anim.motion_match`, which plays matched characters toward their [`MotionGoal`] with at
//!   most `anim.motion_queries_per_tick` searches a tick.
//!
//! The scalar [`Clip`], [`blend`], [`AnimMachine`] and [`foot_reach`] from phase 1 remain.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod aim;
mod aim_layers;
mod clip;
mod crowd;
mod debug;
mod ecs;
mod error;
mod fabrik;
pub mod fixture;
mod graph;
mod ik;
mod instance;
mod lod;
mod matcher;
mod math;
mod mclip;
mod motion;
mod mount;
mod net;
mod pose;
mod predict;
mod ragdoll;
mod rig;
mod settings;
mod skeleton;
mod socket;
mod tick_pose;
mod warp;

#[cfg(feature = "tools")]
pub use agent_surface::AnimSurface;
pub use aim::{AimOffset, HandIk, LookAt, LookAtReport, MAX_AIM_POINTS};
pub use aim_layers::{AimGrip, AimLayers, AimSpine, AimTarget, ArmAim, ArmLimits, HeadLook, AIM};
pub use clip::{
    notifies_crossed, AnimClip, AnimNotify, AnimTag, ClipNotify, RootMotionDelta, MAX_CLIP_SECONDS,
    MAX_LOOPS_PER_TICK, MAX_MORPH_FLOATS,
};
pub use crowd::CrowdAnim;
pub use debug::{
    draw_ik_goals, draw_skeleton, AnimGraphState, IkGoals, MachineState, MontageView, ParamState,
    IK_GOAL_SIZE,
};
pub use ecs::{
    cast_foot_probes, drawn_placement_of, model_placement_of, placement_of, AnimGraphReload,
    AnimHotReloaded, AnimNotifies, AnimNotifyEvent, AnimStats, AnimationPlugin, ModelFacing,
    PaletteCamera, ANIM_ACCESS, EVALUATE, PALETTE, SPAN_EVALUATE, SPAN_FOOT_PROBES, SPAN_IK,
};
pub use error::AnimError;
pub use fabrik::{FabrikIk, FabrikReport, MAX_FABRIK_JOINTS};
pub use graph::{
    AnimGraph, BoundGraph, ClipNode, Condition, CookedGraph, GraphCheck, GraphNode, MontageDecl,
    NodeDecl, NotifyDecl, NotifyKind, ParamDecl, ParamKind, SectionDecl, SectionNext, SpeedSync,
    StateDecl, StateMachine, TransitionDecl, Weight, GRAPH_VERSION, MAX_BLEND_POINTS, MAX_SECTIONS,
    MAX_SYNC_RATE,
};
pub use ik::{
    FootIk, FootIkReport, FootIkSettings, FootProbe, FootSupport, GroundHit, IkCtx, IkGoal,
    IkSolver, LegChain, SoleClamp, TwoBoneIk,
};
pub use instance::{AnimGraphInstance, HotReloadReport, MontageState, ParamBlock, ParamValue};
pub use lod::{
    advance_phase_only, crowd_clip_key, AnimLod, AnimLodClock, AnimLodDistances, AnimLodPin,
    AnimLodState, AnimLodViewer, DrawnClipFade, PhaseOnly,
};
pub use matcher::{
    MatchDecision, MotionGoal, MotionMatchConfig, MotionMatcher, MotionSearchNeed, MOTION_MATCH,
};
pub use math::Mat3x4;
pub use mclip::{
    cook_clip, cook_clip_with, ClipCookOptions, Mclip, MclipHeader, RetargetBake,
    MCLIP_HEADER_BYTES, MCLIP_MAGIC, MCLIP_NOTIFIES, MCLIP_RANGE_QUANTISED, MCLIP_ROOT_TRACK,
    MCLIP_VERSION,
};
pub use motion::{
    MatchHit, MotionClip, MotionClipId, MotionDatabase, MotionDbDesc, MotionQuery,
    MotionSearchStats, MotionWeights, MAX_MOTION_ROWS, MOTION_FEATURES, MOTION_FUTURE_S,
    MOTION_PAST_S,
};
pub use mount::{seat_placement, RiderLean, RiderSeat, MAX_LEAN_JOINTS, MOUNTS};
pub use net::{AnimNetState, NetMachine, NetMontage, NET_MACHINES, NET_PARAMS};
pub use pose::{BoneFlag, Placement, Pose, SkinningPalette};
pub use predict::{
    AnimExternalStep, AnimNetMotion, NetMachineMotion, NetMontageMotion, NetRootDelta,
    MAX_NET_STATES, MAX_NET_TRANSITIONS, ROOT_TRANSLATION_STEP_M, ROOT_YAW_STEP_RAD,
};
pub use ragdoll::{
    BonePose, BoneVelocity, CapsuleEnd, RagdollBoneDecl, RagdollProfile, RagdollRig,
};
pub use rig::{
    mskel_path, HumanoidMap, Retarget, SkeletonRig, Socket, SocketDecl, HUMANOID_SLOTS,
    MSKEL_EXTENSION,
};
pub use settings::{AnimConfig, SETTING_KEYS};
pub use skeleton::{Skeleton, MAX_JOINTS, NO_NODE};
pub use socket::{SocketAttach, SocketFollower, SOCKETS};
pub use tick_pose::{drawn_pose, record_poses, register_previous_pose, PreviousPose};
pub use warp::{warp_delta, MotionWarp, WarpStep, WarpTarget};

/// A scalar keyframe curve with linear sampling (phase 1).
#[derive(Clone, Debug)]
pub struct Clip {
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}

impl Clip {
    pub fn sample(&self, time: f32) -> f32 {
        if self.times.is_empty() || self.values.is_empty() {
            return 0.0;
        }
        if time <= self.times[0] {
            return self.values[0];
        }
        for index in 1..self.times.len().min(self.values.len()) {
            if time <= self.times[index] {
                let span = (self.times[index] - self.times[index - 1]).max(f32::EPSILON);
                let t = (time - self.times[index - 1]) / span;
                return self.values[index - 1] + (self.values[index] - self.values[index - 1]) * t;
            }
        }
        *self.values.last().unwrap_or(&0.0)
    }
}

/// `a` toward `b` by `t`, clamped to 0..=1 (phase 1).
pub fn blend(a: f32, b: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    a + (b - a) * t
}

/// A state list switched by index (phase 1). Graphs use [`StateMachine`].
#[derive(Clone, Debug)]
pub struct AnimMachine {
    pub states: Vec<&'static str>,
    pub current: usize,
}

impl AnimMachine {
    pub fn transition(&mut self, to: usize) -> bool {
        if to >= self.states.len() {
            return false;
        }
        self.current = to;
        true
    }
}

/// Clamps a 1D reach from `hip` toward `target` to `leg_length` (phase 1). Use [`FootIk`].
pub fn foot_reach(hip: f32, target: f32, leg_length: f32) -> f32 {
    let delta = target - hip;
    let limit = leg_length.abs();
    hip + delta.clamp(-limit, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_blend_state_and_ik() {
        let clip = Clip {
            times: vec![0.0, 1.0],
            values: vec![0.0, 10.0],
        };
        assert!((clip.sample(0.5) - 5.0).abs() < 1e-4);
        assert!((blend(0.0, 10.0, 0.25) - 2.5).abs() < 1e-4);
        let mut machine = AnimMachine {
            states: vec!["idle", "move"],
            current: 0,
        };
        assert!(machine.transition(1));
        assert_eq!(machine.states[machine.current], "move");
        assert!((foot_reach(1.0, 5.0, 1.5) - 2.5).abs() < 1e-4);
    }
}
