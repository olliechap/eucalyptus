//! `AnimGraphInstance`: one character's graph state, evaluated once per fixed tick.
//!
//! Evaluation has two passes. `advance` moves time: it fires transitions, steps phases and
//! crossfades, and gathers notifies and root motion. `eval` then builds the pose from the new
//! phases without changing any state. Both follow node indices in a fixed order, so the result
//! is a pure function of the graph, the parameters, the phases and `dt`.

use std::sync::Arc;

use euc_ecs::Component;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::clip::{notifies_crossed, AnimNotify, AnimTag, RootMotionDelta};
use crate::graph::{
    BCond, BMontage, BNode, BWeight, BoundGraph, ParamKind, MAX_BLEND_POINTS, MAX_SECTIONS,
    MAX_SYNC_RATE,
};
use crate::net::{
    dequant_param, dequant_unit, quant_param, quant_unit, snap_param, snap_unit, AnimNetState,
    NetMachine, NetMontage, NET_MACHINES, NET_PARAMS,
};
use crate::predict::{
    seconds, snap_ticks, ticks, AnimNetMotion, NetMachineMotion, NetMontageMotion, NetRootDelta,
};
use crate::{AnimError, Pose};

/// A parameter's current value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub enum ParamValue {
    Float(f32),
    Bool(bool),
    Int(u32),
    /// Fired this tick.
    Event(bool),
}

impl ParamValue {
    fn kind(&self) -> &'static str {
        match self {
            Self::Float(_) => "float",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Event(_) => "event",
        }
    }

    fn as_f32(&self) -> f32 {
        match *self {
            Self::Float(v) => v,
            Self::Int(v) => v as f32,
            Self::Bool(v) | Self::Event(v) => v as u8 as f32,
        }
    }
}

/// The graph's parameters, in declaration order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParamBlock {
    pub values: Vec<ParamValue>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct NodeRt {
    /// Normalised time, 0..=1.
    phase: f32,
    started: bool,
    /// Tick the node last advanced on, so a node shared by two parents advances once.
    stamp: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MachineRt {
    current: u16,
    /// The state fading out, if any.
    previous: Option<u16>,
    /// Fading out of a frozen pose (a transition interrupted a crossfade).
    from_frozen: bool,
    fade: f32,
    fade_len: f32,
    time_in_state: f32,
    /// The transition the running fade began with, when a fired transition began it (a
    /// predicted instance carries it, so the fade's length is the graph's exact value).
    via: Option<u16>,
}

impl MachineRt {
    fn alpha(&self) -> f32 {
        if (self.previous.is_none() && !self.from_frozen) || self.fade_len <= 0.0 {
            1.0
        } else {
            (self.fade / self.fade_len).clamp(0.0, 1.0)
        }
    }
}

/// A montage playing on a slot: part of the evaluated state, so a snapshot of it (with the
/// parameters and phases) restores the same pose.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
pub struct MontageState {
    /// Index of the montage in the graph ([`BoundGraph::montage_index`]).
    pub montage: u16,
    pub section: u16,
    /// Clip time, seconds.
    pub time_s: f32,
    /// Seconds since it started, for the blend in.
    pub elapsed_s: f32,
    /// Length of the blend out once it has begun, else 0.
    pub out_len_s: f32,
    /// Seconds into the blend out.
    pub out_elapsed_s: f32,
    /// Blending in from the slot's last pose (it replaced another montage) rather than from
    /// the slot's input.
    pub from_frozen: bool,
    /// False until its first tick, so a marker at its start fires.
    pub started: bool,
    /// Gameplay stopped it ([`AnimGraphInstance::stop_montage`]); a section jump does not undo
    /// that blend out.
    pub stopped: bool,
}

impl MontageState {
    fn blend_in(&self, m: &BMontage) -> f32 {
        if m.blend_in <= 0.0 {
            1.0
        } else {
            (self.elapsed_s / m.blend_in).clamp(0.0, 1.0)
        }
    }

    fn blend_out(&self) -> f32 {
        if self.out_len_s <= 0.0 {
            1.0
        } else {
            (1.0 - self.out_elapsed_s / self.out_len_s).clamp(0.0, 1.0)
        }
    }
}

/// A clip in the pose an instance last evaluated ([`AnimGraphInstance::playing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayingClip {
    /// Its index in [`BoundGraph::clips`].
    pub clip: u16,
    /// Normalised time, 0..=1.
    pub phase: f32,
    /// Its share of the whole body's pose; the shares of one call sum to 1.
    pub weight: f32,
    pub looping: bool,
    /// Its root is held, and its motion went to gameplay.
    pub root_held: bool,
}

/// What [`AnimGraphInstance::hot_reload`] could not carry over to the edited graph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotReloadReport {
    /// Parameters the edited graph no longer has, or has with another kind.
    pub params_dropped: Vec<String>,
    /// Machines the edited graph no longer has.
    pub machines_dropped: Vec<String>,
    /// States that were current and are gone, as `machine/state`; the machine went back to
    /// its default.
    pub states_lost: Vec<String>,
    /// Montages that were playing and are gone (or moved slot, or lost their section).
    pub montages_dropped: Vec<String>,
    /// Nodes whose phase carried over.
    pub nodes_kept: u32,
    /// The skeleton changed, so the poses fades start from began again at rest.
    pub skeleton_changed: bool,
}

/// Per-entity graph runtime. Parameters are its only input from gameplay and behaviour.
#[derive(Clone, Debug)]
pub struct AnimGraphInstance {
    graph: Arc<BoundGraph>,
    /// The parameters as set. An eased float's value here is where its eased value is going.
    pub params: ParamBlock,
    /// What the graph reads for each eased float parameter, carried between ticks.
    eased: Vec<f32>,
    /// Extract root motion from root-motion clips (`anim.root_motion`). Off leaves the root
    /// joint animated and the delta zero.
    pub root_motion_enabled: bool,
    nodes: Vec<NodeRt>,
    machines: Vec<MachineRt>,
    /// The montage on each slot.
    montages: Vec<Option<MontageState>>,
    /// Montages cut off by another, reported as finished on the next evaluation.
    cut: Vec<AnimTag>,
    scratch: Vec<Pose>,
    /// Per machine, then per slot: the pose a fade starts from.
    frozen: Vec<Pose>,
    /// Per machine, then per slot: the last evaluated output.
    last: Vec<Pose>,
    root_motion: RootMotionDelta,
    tick: u32,
    /// After a [`Self::restore`]: the instance as it was before, still animating, and its
    /// pose, which the drawn pose fades from.
    ghost: Option<Box<(AnimGraphInstance, Pose)>>,
    /// The restore fade's progress and length, seconds.
    restore_t: f32,
    restore_len: f32,
    /// Notifies of replayed ticks, dropped.
    muted: Vec<AnimNotify>,
    /// The net state [`Self::follow`] pins the next tick's phases to.
    followed: Option<AnimNetState>,
    /// Driven from the network ([`Self::follow`]) until [`Self::release`]: transitions do not
    /// run, even on a tick with no new state.
    driven: bool,
    /// Set on a fade copy whose own restore fade was running when another restore began: its
    /// blend holds where it was, so only one fade moves the drawn pose at a time.
    fade_held: bool,
    /// In predicted mode ([`Self::load_predicted`]): the tick's length, which the fade, time in
    /// state and montage blends are counted in.
    predicted_dt: Option<f32>,
    /// The last [`Self::advance_logic`] in predicted mode clamped its root motion to the grid's
    /// range.
    root_clamped: bool,
}

impl Component for AnimGraphInstance {}

impl AnimGraphInstance {
    /// A fresh instance: parameters at their declared values, machines in their default states.
    pub fn new(graph: Arc<BoundGraph>) -> Self {
        let params = ParamBlock {
            values: graph
                .params
                .iter()
                .map(|(_, k)| match *k {
                    ParamKind::Float(v) => ParamValue::Float(v),
                    ParamKind::Bool(v) => ParamValue::Bool(v),
                    ParamKind::Int(v) => ParamValue::Int(v),
                    ParamKind::Event => ParamValue::Event(false),
                })
                .collect(),
        };
        let eased = params.values.iter().map(ParamValue::as_f32).collect();
        let rest = Pose::rest(&graph.skeleton);
        let machines = graph
            .machines
            .iter()
            .map(|m| MachineRt {
                current: m.default,
                previous: None,
                from_frozen: false,
                fade: 0.0,
                fade_len: 0.0,
                time_in_state: 0.0,
                via: None,
            })
            .collect();
        Self {
            params,
            eased,
            root_motion_enabled: true,
            nodes: vec![NodeRt::default(); graph.nodes.len()],
            machines,
            montages: vec![None; graph.slots.len()],
            cut: Vec::new(),
            scratch: vec![rest.clone(); graph.scratch],
            frozen: vec![rest.clone(); graph.machines.len() + graph.slots.len()],
            last: vec![rest; graph.machines.len() + graph.slots.len()],
            root_motion: RootMotionDelta::default(),
            tick: 0,
            ghost: None,
            restore_t: 0.0,
            restore_len: 0.0,
            muted: Vec::new(),
            followed: None,
            driven: false,
            fade_held: false,
            predicted_dt: None,
            root_clamped: false,
            graph,
        }
    }

    pub fn graph(&self) -> &Arc<BoundGraph> {
        &self.graph
    }

    /// Swaps in an edited graph between evaluations, keeping what still matches by name: the
    /// parameters (by name and kind, eased values too), each machine's state (with its time
    /// in state and any crossfade), node phases, montages (by slot, montage and section) and
    /// the poses fades start from, and the tick and root motion. A machine whose state is gone
    /// goes back to its default state, cut from the pose it last showed. Poses start again
    /// from rest when the skeleton changed. The report says what was dropped.
    pub fn hot_reload(&mut self, graph: Arc<BoundGraph>) -> HotReloadReport {
        let old = std::mem::replace(self, Self::new(graph));
        let (og, ng) = (old.graph.clone(), self.graph.clone());
        let mut report = HotReloadReport {
            skeleton_changed: og.skeleton.hash != ng.skeleton.hash,
            ..HotReloadReport::default()
        };
        self.root_motion_enabled = old.root_motion_enabled;
        self.root_motion = old.root_motion;
        self.tick = old.tick;
        self.cut = old.cut.clone();
        for (i, (name, _)) in og.params.iter().enumerate() {
            let value = old.params.values[i];
            match ng.param_index(name) {
                Some(j) if self.params.values[j as usize].kind() == value.kind() => {
                    self.params.values[j as usize] = value;
                    self.eased[j as usize] = old.eased[i];
                }
                _ => report.params_dropped.push(name.clone()),
            }
        }
        let mut kept_nodes = vec![false; ng.nodes.len()];
        for (i, name) in og.node_names.iter().enumerate() {
            if let Some(j) = ng.node_names.iter().position(|n| n == name) {
                self.nodes[j] = old.nodes[i];
                kept_nodes[j] = true;
            }
        }
        let poses = !report.skeleton_changed;
        let (old_machines, new_machines) = (og.machines.len(), ng.machines.len());
        for (i, m) in og.machines.iter().enumerate() {
            let Some(j) = ng.machine_index(&m.name) else {
                report.machines_dropped.push(m.name.clone());
                continue;
            };
            let j = j as usize;
            let rt = old.machines[i];
            let state = |s: u16| ng.state_index(j as u16, &m.states[s as usize].name);
            if poses {
                self.frozen[j].copy_from(&old.frozen[i]);
                self.last[j].copy_from(&old.last[i]);
            }
            let Some(current) = state(rt.current) else {
                report
                    .states_lost
                    .push(format!("{}/{}", m.name, m.states[rt.current as usize].name));
                // Back to the default, cut from the pose it last showed.
                let k = &mut self.machines[j];
                k.from_frozen = poses;
                if poses {
                    self.frozen[j].copy_from(&old.last[i]);
                }
                for n in &ng.machines[j].states[k.current as usize].subtree {
                    self.nodes[*n as usize] = NodeRt::default();
                }
                continue;
            };
            let previous = rt.previous.and_then(state);
            let k = &mut self.machines[j];
            k.current = current;
            k.time_in_state = rt.time_in_state;
            k.fade = rt.fade;
            k.fade_len = rt.fade_len;
            k.previous = previous;
            k.from_frozen = rt.from_frozen;
            if rt.previous.is_some() && previous.is_none() {
                // The state it faded from is gone: finish the fade from the last pose.
                k.from_frozen = poses;
                k.fade_len = (rt.fade_len - rt.fade).max(0.0);
                k.fade = 0.0;
                if poses {
                    self.frozen[j].copy_from(&old.last[i]);
                }
            }
            if !poses && k.from_frozen {
                k.from_frozen = false;
            }
        }
        for (i, slot) in og.slots.iter().enumerate() {
            let Some(j) = ng.slot_index(slot) else {
                if let Some(m) = old.montages[i] {
                    report
                        .montages_dropped
                        .push(og.montages[m.montage as usize].name.clone());
                }
                continue;
            };
            let j = j as usize;
            if poses {
                self.frozen[new_machines + j].copy_from(&old.frozen[old_machines + i]);
                self.last[new_machines + j].copy_from(&old.last[old_machines + i]);
            }
            let Some(mut m) = old.montages[i] else {
                continue;
            };
            let decl = &og.montages[m.montage as usize];
            let section = &decl.sections[m.section as usize].name;
            let found = ng.montage_index(&decl.name).and_then(|k| {
                let nm = &ng.montages[k as usize];
                let s = nm.sections.iter().position(|s| s.name == *section)?;
                (nm.slot as usize == j).then_some((k, s as u16))
            });
            match found {
                Some((k, s)) => {
                    m.montage = k;
                    m.section = s;
                    m.from_frozen &= poses;
                    self.montages[j] = Some(m);
                }
                None => report.montages_dropped.push(decl.name.clone()),
            }
        }
        report.nodes_kept = kept_nodes.iter().filter(|k| **k).count() as u32;
        report
    }

    // ----- Parameters -----

    fn slot(&mut self, name: &str) -> Result<&mut ParamValue, AnimError> {
        let i = self
            .graph
            .param_index(name)
            .ok_or_else(|| AnimError::UnknownParam(name.to_string()))?;
        Ok(&mut self.params.values[i as usize])
    }

    fn set(&mut self, name: &str, value: ParamValue) -> Result<(), AnimError> {
        let slot = self.slot(name)?;
        if slot.kind() != value.kind() {
            return Err(AnimError::ParamKind {
                name: name.to_string(),
                expected: slot.kind(),
                found: value.kind(),
            });
        }
        *slot = value;
        Ok(())
    }

    /// Sets a float parameter. Non-finite values are refused.
    pub fn set_float(&mut self, name: &str, value: f32) -> Result<(), AnimError> {
        if !value.is_finite() {
            return Err(AnimError::Graph(format!("{name} cannot be {value}")));
        }
        self.set(name, ParamValue::Float(value))
    }

    pub fn set_bool(&mut self, name: &str, value: bool) -> Result<(), AnimError> {
        self.set(name, ParamValue::Bool(value))
    }

    pub fn set_int(&mut self, name: &str, value: u32) -> Result<(), AnimError> {
        self.set(name, ParamValue::Int(value))
    }

    /// Fires an event parameter for the next evaluation.
    pub fn fire(&mut self, name: &str) -> Result<(), AnimError> {
        self.set(name, ParamValue::Event(true))
    }

    /// A parameter's value as set.
    pub fn param(&self, name: &str) -> Option<ParamValue> {
        self.graph
            .param_index(name)
            .map(|i| self.params.values[i as usize])
    }

    /// What the graph reads for a float or int parameter: an eased float's eased value
    /// ([`crate::ParamDecl::ease_s`]), otherwise the value as set.
    pub fn read_float(&self, name: &str) -> Option<f32> {
        let i = self.graph.param_index(name)?;
        match self.params.values[i as usize] {
            ParamValue::Float(_) | ParamValue::Int(_) => Some(self.read(i)),
            _ => None,
        }
    }

    // ----- State -----

    /// The current state of machine `machine` (by index).
    pub fn state(&self, machine: u16) -> Option<u16> {
        self.machines.get(machine as usize).map(|m| m.current)
    }

    /// The name of the current state of the named machine.
    pub fn state_name(&self, machine: &str) -> Option<&str> {
        let m = self.graph.machine_index(machine)?;
        self.graph.state_name(m, self.state(m)?)
    }

    /// Weight of the incoming state of machine `machine`: 1 when no crossfade is running.
    pub fn crossfade_weight(&self, machine: u16) -> f32 {
        self.machines
            .get(machine as usize)
            .map_or(1.0, |m| m.alpha())
    }

    /// Seconds machine `machine` has been in its current state.
    pub fn time_in_state(&self, machine: u16) -> f32 {
        self.machines
            .get(machine as usize)
            .map_or(0.0, |m| m.time_in_state)
    }

    /// Normalised time (0..=1) of the named node.
    pub fn node_phase(&self, node: &str) -> Option<f32> {
        let i = self.graph.node_names.iter().position(|n| n == node)?;
        Some(self.nodes[i].phase)
    }

    /// Root motion from the last evaluation.
    pub fn root_motion(&self) -> RootMotionDelta {
        self.root_motion
    }

    // ----- Montages -----

    fn slot_of(&self, slot: &str) -> Result<u16, AnimError> {
        self.graph
            .slot_index(slot)
            .ok_or_else(|| AnimError::Graph(format!("no slot named {slot}")))
    }

    /// Starts a montage on its slot from its first section; it plays from the next
    /// evaluation. A montage already on the slot is cut off: the new one blends in from the
    /// slot's last pose, and the old one is reported finished.
    pub fn play_montage(&mut self, name: &str) -> Result<(), AnimError> {
        let i = self
            .graph
            .montage_index(name)
            .ok_or_else(|| AnimError::Graph(format!("no montage named {name}")))?;
        let slot = self.graph.montages[i as usize].slot as usize;
        let from_frozen = match self.montages[slot] {
            Some(old) => {
                let k = self.graph.machines.len() + slot;
                let (frozen, last) = (&mut self.frozen, &self.last);
                frozen[k].copy_from(&last[k]);
                self.cut.push(AnimTag::from_name(
                    &self.graph.montages[old.montage as usize].name,
                ));
                true
            }
            None => false,
        };
        self.montages[slot] = Some(MontageState {
            montage: i,
            section: 0,
            time_s: 0.0,
            elapsed_s: 0.0,
            out_len_s: 0.0,
            out_elapsed_s: 0.0,
            from_frozen,
            started: false,
            stopped: false,
        });
        Ok(())
    }

    /// Blends the slot's montage out over `blend_out_s` (at once for 0). Nothing on the slot is
    /// not an error.
    pub fn stop_montage(&mut self, slot: &str, blend_out_s: f32) -> Result<(), AnimError> {
        let slot = self.slot_of(slot)?;
        if let Some(m) = &mut self.montages[slot as usize] {
            let len = if blend_out_s.is_finite() {
                blend_out_s.max(0.0)
            } else {
                0.0
            };
            let left = if m.out_len_s > 0.0 {
                (m.out_len_s - m.out_elapsed_s).max(0.0)
            } else {
                f32::INFINITY
            };
            if len < left {
                m.out_len_s = len.max(f32::MIN_POSITIVE);
                m.out_elapsed_s = 0.0;
            }
            m.stopped = true;
        }
        Ok(())
    }

    /// Moves the slot's montage to the start of the named section.
    pub fn jump_to_section(&mut self, slot: &str, section: &str) -> Result<(), AnimError> {
        let slot = self.slot_of(slot)?;
        let Some(m) = &mut self.montages[slot as usize] else {
            return Err(AnimError::Graph("no montage is playing".into()));
        };
        let montage = &self.graph.montages[m.montage as usize];
        let Some(i) = montage.sections.iter().position(|s| s.name == section) else {
            return Err(AnimError::Graph(format!(
                "montage {} has no section {section}",
                montage.name
            )));
        };
        m.section = i as u16;
        m.time_s = montage.sections[i].start;
        // A blend out that began because the end was near is undone; a stop stays.
        if !m.stopped {
            m.out_len_s = 0.0;
            m.out_elapsed_s = 0.0;
        }
        Ok(())
    }

    /// The montage on a slot, if one is playing.
    pub fn montage(&self, slot: &str) -> Option<MontageState> {
        self.montages[self.graph.slot_index(slot)? as usize]
    }

    /// Replaces the montage state of a slot, as from a snapshot of [`Self::montage`].
    pub fn set_montage(
        &mut self,
        slot: &str,
        state: Option<MontageState>,
    ) -> Result<(), AnimError> {
        let slot = self.slot_of(slot)?;
        if let Some(s) = &state {
            let ok = self
                .graph
                .montages
                .get(s.montage as usize)
                .is_some_and(|m| m.slot == slot && (s.section as usize) < m.sections.len());
            if !ok {
                return Err(AnimError::Graph(
                    "the montage state does not fit the slot".into(),
                ));
            }
        }
        self.montages[slot as usize] = state;
        Ok(())
    }

    /// The montage's weight on a slot: 0 with none playing.
    pub fn montage_weight(&self, slot: &str) -> f32 {
        self.montage(slot).map_or(0.0, |m| {
            let decl = &self.graph.montages[m.montage as usize];
            if m.from_frozen {
                m.blend_out()
            } else {
                m.blend_in(decl) * m.blend_out()
            }
        })
    }

    /// The clip time of the named montage, if it is playing (ANIM-09).
    pub fn montage_time(&self, montage: &str) -> Option<f32> {
        let i = self.graph.montage_index(montage)?;
        let slot = self.graph.montages[i as usize].slot as usize;
        self.montages[slot]
            .filter(|m| m.montage == i)
            .map(|m| m.time_s)
    }

    /// The clip time of the montage with index `montage` in the graph, if it is playing
    /// (ANIM-26: [`crate::WarpStep`] names its montage by index).
    pub fn montage_time_of(&self, montage: u16) -> Option<f32> {
        let decl = self.graph.montages.get(usize::from(montage))?;
        self.montages
            .get(decl.slot as usize)
            .copied()
            .flatten()
            .filter(|m| m.montage == montage)
            .map(|m| m.time_s)
    }

    /// Bends this tick's root motion by a [`crate::MotionWarp`] (ANIM-09), given the montage's
    /// clip time before the tick (`before_s`, from [`Self::montage_time`]) and the target in the
    /// entity's current model frame ([`crate::MotionWarp::in_frame`]). Returns the share of the
    /// window's remaining time the tick covered when it warped; `None` (and the root motion
    /// unchanged) when the montage is not playing or the tick is outside the window.
    pub fn warp_root_motion(
        &mut self,
        warp: &crate::MotionWarp,
        before_s: Option<f32>,
        target: euc_math::Vec3,
        target_yaw: Option<f32>,
    ) -> Option<f32> {
        let i = self.graph.montage_index(&warp.montage)?;
        self.warp_root_motion_of(
            &crate::WarpStep {
                montage: i,
                window_s: warp.window_s,
                target,
                target_yaw,
                max_scale: warp.max_scale,
            },
            before_s,
        )
    }

    /// [`Self::warp_root_motion`] for a warp whose montage is named by index.
    fn warp_root_motion_of(
        &mut self,
        warp: &crate::WarpStep,
        before_s: Option<f32>,
    ) -> Option<f32> {
        let (target, target_yaw) = (warp.target, warp.target_yaw);
        let [w0, w1] = warp.window_s;
        if !(w0.is_finite() && w1.is_finite() && w1 > w0) || !self.root_motion_enabled {
            return None;
        }
        let i = warp.montage;
        let decl = self.graph.montages.get(usize::from(i))?;
        if !decl.root_motion {
            return None;
        }
        let clip = &self.graph.clips[decl.clip as usize];
        // The tick's span of clip time. A montage that ended this tick is at its clip's end,
        // and lands now if its window had begun.
        let (after, ended) = match self.montage_time_of(i) {
            Some(t) => (t, false),
            None => (clip.duration_s, true),
        };
        let before = before_s.unwrap_or(0.0).min(after);
        if before >= w1 || after <= w0 {
            return None;
        }
        let start = before.max(w0);
        let left = w1 - start;
        let share = if ended || left <= 0.0 {
            1.0
        } else {
            ((after.min(w1) - start) / left).clamp(0.0, 1.0)
        };
        let rest = if !ended && after < w1 {
            clip.root_delta(&self.graph.skeleton, after, w1.min(clip.duration_s))
        } else {
            RootMotionDelta::default()
        };
        self.root_motion = crate::warp::warp_delta(
            self.root_motion,
            rest,
            target,
            target_yaw,
            share,
            warp.max_scale,
        );
        Some(share)
    }

    /// The name of the section the slot's montage is in.
    pub fn montage_section(&self, slot: &str) -> Option<&str> {
        let m = self.montage(slot)?;
        self.graph.section_name(m.montage, m.section)
    }

    // ----- Evaluation -----

    /// Advances the graph by `dt_s` and writes the pose into `out`. Notifies whose markers fall
    /// in `(previous, now]` are pushed to `notifies`. Allocates nothing once `out` has the
    /// skeleton's size and `notifies` has room.
    pub fn evaluate(
        &mut self,
        dt_s: f32,
        out: &mut Pose,
        notifies: &mut Vec<AnimNotify>,
    ) -> Result<(), AnimError> {
        let dt = Self::tick_length(dt_s);
        let result = self.step(dt, out, notifies);
        self.blend_ghost(dt, out);
        result
    }

    /// A restore crossfades from the instance as it was, which keeps animating with the same
    /// parameters (and fires nothing), so the drawn pose neither cuts nor stalls. The copy
    /// draws as it would have, its own restore's fade included.
    fn blend_ghost(&mut self, dt: f32, out: &mut Pose) {
        let Some(mut ghost) = self.ghost.take() else {
            return;
        };
        let (g, pose) = &mut *ghost;
        g.params.values.clone_from(&self.params.values);
        g.root_motion_enabled = self.root_motion_enabled;
        let mut muted = std::mem::take(&mut g.muted);
        let ghosted = g.step(dt, pose, &mut muted);
        muted.clear();
        g.muted = muted;
        g.blend_ghost(dt, pose);
        if !self.fade_held {
            self.restore_t += dt;
        }
        let alpha = (self.restore_t / self.restore_len).clamp(0.0, 1.0);
        if ghosted.is_ok() && alpha < 1.0 {
            out.blend_toward(pose, 1.0 - alpha);
            self.ghost = Some(ghost);
        }
    }

    /// Drives a remote instance (one another peer simulates) to the net state drawn for it
    /// this tick, for the next [`Self::evaluate`], which then shows that state. From the first
    /// call until [`Self::release`] its transitions do not run, also on a tick with no new state: a machine whose state changed crossfades into the new one locally over the
    /// graph's transition time between the two (or the first one into it), its phases are
    /// pinned to the drawn ones after they advance (so its notifies fire as it plays, from
    /// where it was), the networked parameters read the drawn values, and a montage that
    /// appears blends in, one that goes blends out and one replaced by another cuts from the
    /// slot's pose. Refuses, changing nothing, what [`Self::restore`] refuses.
    pub fn follow(&mut self, state: &AnimNetState, graph_hash: u64) -> Result<(), AnimError> {
        let graph = Arc::clone(&self.graph);
        let net = Self::check_net(&graph, state, graph_hash)?;
        for (m, slot) in state.machines.iter().enumerate().take(NET_MACHINES) {
            let Some(s) = slot else { continue };
            let rt = self.machines[m];
            if rt.current == s.state {
                continue;
            }
            let fade = graph.transition_duration(m as u16, rt.current, s.state);
            let fading = (rt.previous.is_some() || rt.from_frozen) && rt.alpha() < 1.0;
            let mut next = MachineRt {
                current: s.state,
                previous: None,
                from_frozen: false,
                fade: 0.0,
                fade_len: fade,
                time_in_state: 0.0,
                via: None,
            };
            if fade > 0.0 {
                if fading {
                    self.frozen[m].copy_from(&self.last[m]);
                    next.from_frozen = true;
                } else {
                    next.previous = Some(rt.current);
                }
            }
            self.machines[m] = next;
            for n in &graph.machines[m].states[s.state as usize].subtree {
                self.nodes[*n as usize] = NodeRt::default();
            }
        }
        for (k, &(p, lo, hi)) in net.params.iter().enumerate().take(NET_PARAMS) {
            let Some(q) = state.params[k] else { continue };
            let v = dequant_param(q, lo, hi);
            self.eased[p as usize] = v;
            self.params.values[p as usize] = ParamValue::Float(v);
        }
        if !graph.slots.is_empty() {
            let k = graph.machines.len();
            match (self.montages[0], state.montage) {
                (Some(st), Some(mt)) if st.montage == mt.montage => {}
                (None, None) => {}
                (Some(mut st), None) => {
                    if !st.stopped {
                        let m = &graph.montages[st.montage as usize];
                        st.stopped = true;
                        st.out_len_s = m.blend_out.max(f32::MIN_POSITIVE);
                        st.out_elapsed_s = 0.0;
                        self.montages[0] = Some(st);
                    }
                }
                (old, Some(mt)) => {
                    if old.is_some() {
                        self.frozen[k].copy_from(&self.last[k]);
                    }
                    self.montages[0] = Some(MontageState {
                        montage: mt.montage,
                        section: mt.section,
                        time_s: 0.0,
                        elapsed_s: 0.0,
                        out_len_s: 0.0,
                        out_elapsed_s: 0.0,
                        from_frozen: old.is_some(),
                        started: true,
                        stopped: false,
                    });
                }
            }
        }
        self.followed = Some(*state);
        self.driven = true;
        Ok(())
    }

    /// Ends [`Self::follow`]'s driving: the instance runs its own transitions again.
    pub fn release(&mut self) {
        self.followed = None;
        self.driven = false;
    }

    /// Whether [`Self::follow`] drives the instance.
    pub fn is_driven(&self) -> bool {
        self.driven
    }

    /// Sets the phases and montage time a followed state carries, after they advanced.
    fn pin(&mut self, graph: &BoundGraph, state: &AnimNetState) {
        for (m, slot) in state.machines.iter().enumerate().take(graph.machines.len()) {
            let Some(s) = slot else { continue };
            if self.machines[m].current != s.state {
                continue;
            }
            if let Some(n) = Self::phased_node(graph, m, s.state) {
                self.nodes[n as usize].phase = dequant_unit(s.phase);
            }
        }
        if let (Some(st), Some(mt)) = (
            self.montages.first_mut().and_then(Option::as_mut),
            state.montage,
        ) && st.montage == mt.montage
        {
            let m = &graph.montages[mt.montage as usize];
            st.section = mt.section;
            st.time_s = dequant_unit(mt.time) * graph.clips[m.clip as usize].duration_s;
        }
    }

    /// A tick re-simulated after a [`Self::restore`], on the way back to the present: the
    /// same as [`Self::evaluate`] except that it fires no notifies (the ticks fired theirs
    /// when they were first predicted, so no second footstep or `ActionFinished`), and the
    /// pose it writes is not drawn, so a restore's fade neither advances nor applies (the
    /// instance it fades from is already at the present).
    pub fn evaluate_replay(&mut self, dt_s: f32, out: &mut Pose) -> Result<(), AnimError> {
        let mut muted = std::mem::take(&mut self.muted);
        let result = self.step(Self::tick_length(dt_s), out, &mut muted);
        muted.clear();
        self.muted = muted;
        result
    }

    fn tick_length(dt_s: f32) -> f32 {
        if dt_s.is_finite() {
            dt_s.max(0.0)
        } else {
            0.0
        }
    }

    /// One tick: [`Self::advance_logic`], then [`Self::pose`]. (Nothing the pose reads is an
    /// event, so clearing events before it changes no bit.)
    fn step(
        &mut self,
        dt: f32,
        out: &mut Pose,
        notifies: &mut Vec<AnimNotify>,
    ) -> Result<(), AnimError> {
        self.logic(dt, notifies);
        self.pose(out)
    }

    /// The logic half of a tick (ANIM-20a, R12): eases the parameters, fires transitions,
    /// advances phases, crossfades and montages, puts what the net state carries on its grid
    /// and gathers notifies and root motion, which it returns (also [`Self::root_motion`]).
    /// Root motion comes from the same walk of the blend weights, which samples only the root
    /// tracks of root-motion clips. Builds no pose: [`Self::pose`] does, from the state this
    /// leaves. [`Self::evaluate`] is the two in sequence.
    ///
    /// In predicted mode ([`Self::load_predicted`]) it also puts everything
    /// [`Self::predicted_state`] carries on its grid (whole ticks of `dt_s`, the unit phase
    /// grid, the root delta's grid), so the stored state reloads exactly.
    pub fn advance_logic(&mut self, dt_s: f32, notifies: &mut Vec<AnimNotify>) -> RootMotionDelta {
        self.advance_logic_warped(dt_s, notifies, None)
    }

    /// [`Self::advance_logic`] with a warp (ANIM-26): `warp` bends the tick's root motion after
    /// the logic step and before a predicted instance puts it on the root delta's grid, as
    /// `anim.evaluate` bends an evaluated one's. Its target is in the entity's model frame at the
    /// tick's start ([`crate::WarpTarget::in_frame`]). `None` is [`Self::advance_logic`].
    pub fn advance_logic_warped(
        &mut self,
        dt_s: f32,
        notifies: &mut Vec<AnimNotify>,
        warp: Option<&crate::WarpStep>,
    ) -> RootMotionDelta {
        let dt = Self::tick_length(dt_s);
        let before = warp.and_then(|w| self.montage_time_of(w.montage));
        self.logic(dt, notifies);
        // Only a montage that was playing at the tick's start is warped.
        if let (Some(w), Some(_)) = (warp, before) {
            self.warp_root_motion_of(w, before);
        }
        if self.predicted_dt.is_some() {
            self.predicted_dt = Some(dt);
            self.snap_predicted(dt);
        }
        self.root_motion
    }

    fn logic(&mut self, dt: f32, notifies: &mut Vec<AnimNotify>) {
        let graph = Arc::clone(&self.graph);
        self.tick = self.tick.wrapping_add(1);
        self.root_motion = RootMotionDelta::default();
        self.root_clamped = false;
        self.ease_params(&graph, dt);
        self.advance(&graph, graph.root, dt, 1.0, true, notifies);
        self.advance_montages(&graph, dt, notifies);
        if let Some(state) = self.followed.take() {
            self.pin(&graph, &state);
        }
        self.snap_to_net_grid(&graph);
        for v in &mut self.params.values {
            if let ParamValue::Event(fired) = v {
                *fired = false;
            }
        }
    }

    /// The pose half of a tick (ANIM-20a, R12): writes the pose of the current logic state
    /// into `out`, changing no logic state. It keeps the poses later crossfades start from.
    pub fn pose(&mut self, out: &mut Pose) -> Result<(), AnimError> {
        let graph = Arc::clone(&self.graph);
        out.set_rest(&graph.skeleton);
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut last = std::mem::take(&mut self.last);
        let result = self.eval(&graph, graph.root, out, &mut scratch, &mut last);
        self.scratch = scratch;
        self.last = last;
        result
    }

    /// How many times the logic has advanced, wrapping: a change means new phases.
    pub fn evaluations(&self) -> u32 {
        self.tick
    }

    /// Writes the clips the last evaluated pose is blended from into `out`, for a renderer that
    /// plays baked clips instead of the pose. It says what the whole body plays:
    ///
    /// - a masked layer or montage counts for the least it takes of any joint, so one that
    ///   leaves a joint alone (an upper-body reload) counts for nothing;
    /// - an additive node counts as its base;
    /// - a fade from a frozen pose counts as what it fades to, and so does the fade after a
    ///   [`Self::restore`].
    pub fn playing(&self, out: &mut Vec<PlayingClip>) {
        out.clear();
        self.playing_at(self.graph.root, 1.0, out);
    }

    fn playing_at(&self, node: u16, share: f32, out: &mut Vec<PlayingClip>) {
        if share <= 0.0 {
            return;
        }
        let graph = &*self.graph;
        let whole = |mask: &[f32]| mask.iter().copied().fold(1.0, f32::min).max(0.0);
        let clip_at = |node: u16, phase: f32, weight: f32| match &graph.nodes[node as usize] {
            BNode::Clip {
                clip,
                root_motion,
                looping,
                ..
            } => Some(PlayingClip {
                clip: *clip,
                phase,
                weight,
                looping: *looping,
                root_held: *root_motion && self.root_motion_enabled,
            }),
            _ => None,
        };
        let phase = self.nodes[node as usize].phase;
        match &graph.nodes[node as usize] {
            BNode::Clip { .. } => out.extend(clip_at(node, phase, share)),
            b @ (BNode::Blend1D { .. } | BNode::Blend2D { .. }) => {
                let mut w = [0.0; MAX_BLEND_POINTS];
                let (n, _) = self.blend_weights(b, &mut w);
                for (i, w) in w.iter().enumerate().take(n).filter(|(_, w)| **w > 0.0) {
                    let member = match b {
                        BNode::Blend1D { points, .. } => points[i].1,
                        BNode::Blend2D { points, .. } => points[i].1,
                        _ => continue,
                    };
                    out.extend(clip_at(member, phase, share * w));
                }
            }
            BNode::Lerp { a, b, weight } => {
                let alpha = self.weight(*weight).clamp(0.0, 1.0);
                self.playing_at(*a, share * (1.0 - alpha), out);
                self.playing_at(*b, share * alpha, out);
            }
            BNode::Additive { base, .. } => self.playing_at(*base, share, out),
            BNode::Layered {
                base,
                layer,
                weight,
                mask,
            } => {
                let alpha = (self.weight(*weight) * whole(mask)).clamp(0.0, 1.0);
                self.playing_at(*base, share * (1.0 - alpha), out);
                self.playing_at(*layer, share * alpha, out);
            }
            BNode::Machine(m) => {
                let rt = &self.machines[*m as usize];
                let states = &graph.machines[*m as usize].states;
                let alpha = rt.previous.map_or(1.0, |_| rt.alpha());
                self.playing_at(states[rt.current as usize].node, share * alpha, out);
                if let Some(p) = rt.previous {
                    self.playing_at(states[p as usize].node, share * (1.0 - alpha), out);
                }
            }
            BNode::Slot { slot, input, mask } => {
                let mut alpha = 0.0;
                if let Some(st) = self.montages[*slot as usize] {
                    let m = &graph.montages[st.montage as usize];
                    let fade_in = if st.from_frozen { 1.0 } else { st.blend_in(m) };
                    alpha = (fade_in * st.blend_out() * whole(mask)).clamp(0.0, 1.0);
                    if alpha > 0.0 {
                        let duration = graph.clips[m.clip as usize].duration_s.max(1e-6);
                        out.push(PlayingClip {
                            clip: m.clip,
                            phase: (st.time_s / duration).clamp(0.0, 1.0),
                            weight: share * alpha,
                            looping: false,
                            root_held: m.root_motion && self.root_motion_enabled,
                        });
                    }
                }
                self.playing_at(*input, share * (1.0 - alpha), out);
            }
        }
    }

    /// [`Self::pose`] for a drawn tick of an instance whose logic steps elsewhere
    /// ([`crate::AnimExternalStep`]): the pose, then a running correction fade
    /// ([`Self::fade_from`]) blended over it, which advances by `dt_s`.
    pub fn pose_drawn(&mut self, dt_s: f32, out: &mut Pose) -> Result<(), AnimError> {
        let result = self.pose(out);
        self.blend_ghost(Self::tick_length(dt_s), out);
        result
    }

    // ----- Prediction (ANIM-20a) -----

    /// True once [`Self::load_predicted`] or [`Self::begin_predicting`] put the instance in
    /// predicted mode.
    pub fn is_predicted(&self) -> bool {
        self.predicted_dt.is_some()
    }

    /// Puts the instance in predicted mode from its own state, with ticks of `dt_s`, when no
    /// stored state is at hand (a pawn that starts being predicted: a bot handed to a player,
    /// ANIM-20b). Its carried fields go on their grids at once, as after a predicted tick, so
    /// [`Self::predicted_state`] reloads exactly; a fade no transition began ends. Does nothing
    /// to an instance already in predicted mode, or to a graph not bound for the network.
    pub fn begin_predicting(&mut self, dt_s: f32) {
        if self.predicted_dt.is_some() || !self.graph.is_networked() {
            return;
        }
        let dt = Self::tick_length(dt_s);
        self.followed = None;
        self.driven = false;
        self.predicted_dt = Some(dt);
        // The net state is on its grid already: every tick of a net-bound graph ends there.
        self.snap_predicted(dt);
        self.root_clamped = false;
    }

    /// Leaves predicted mode: [`Self::advance_logic`] no longer counts in ticks. The logic
    /// state stays as it is.
    pub fn stop_predicting(&mut self) {
        self.predicted_dt = None;
    }

    /// Whether the last [`Self::advance_logic`] in predicted mode clamped its root motion to
    /// the grid's range (`anim.root_motion_clamped`).
    pub fn root_motion_clamped(&self) -> bool {
        self.root_clamped
    }

    /// The phase of `node` on the unit grid, for a phase-keeping node.
    fn phase_q(&self, node: Option<u16>) -> u16 {
        node.map_or(0, |n| quant_unit(self.nodes[n as usize].phase))
    }

    /// Puts everything [`Self::predicted_state`] carries on its grid, after a predicted tick.
    fn snap_predicted(&mut self, dt: f32) {
        let graph = Arc::clone(&self.graph);
        for m in 0..graph.machines.len().min(NET_MACHINES) {
            let rt = &mut self.machines[m];
            rt.time_in_state = snap_ticks(rt.time_in_state, dt);
            let fading = rt.previous.is_some() || rt.from_frozen;
            match (fading, rt.via) {
                (true, Some(t)) => {
                    rt.fade = snap_ticks(rt.fade, dt);
                    rt.fade_len = graph.machines[m].transitions[t as usize].duration;
                }
                // A fade no transition began (a restore's or a hot reload's) cannot be carried:
                // it ends here.
                (true, None) => {
                    rt.previous = None;
                    rt.from_frozen = false;
                    rt.fade = 0.0;
                    rt.fade_len = 0.0;
                }
                (false, _) => {
                    rt.via = None;
                    rt.fade = 0.0;
                    rt.fade_len = 0.0;
                }
            }
            if let Some(p) = self.machines[m].previous
                && let Some(n) = Self::phased_node(&graph, m, p)
            {
                let rt = &mut self.nodes[n as usize];
                rt.phase = snap_unit(rt.phase);
            }
        }
        if let Some(st) = self.montages.first_mut().and_then(Option::as_mut) {
            st.elapsed_s = snap_ticks(st.elapsed_s, dt);
            if st.out_len_s > 0.0 {
                st.out_len_s = seconds(ticks(st.out_len_s, dt).max(1), dt);
                st.out_elapsed_s = snap_ticks(st.out_elapsed_s, dt);
            } else {
                st.out_len_s = 0.0;
                st.out_elapsed_s = 0.0;
            }
        }
        let (root, clamped) = NetRootDelta::quantise(&self.root_motion);
        self.root_motion = root.delta();
        self.root_clamped = clamped;
    }

    /// What a predicted instance stores after its tick (ANIM-20a, R13): its net state and the
    /// rest of its logic state, with the tick's root delta. `None` for a graph not bound for
    /// the network or an instance not in predicted mode. Loading it with
    /// [`Self::load_predicted`] changes nothing.
    pub fn predicted_state(&self) -> Option<(AnimNetState, AnimNetMotion)> {
        let dt = self.predicted_dt?;
        let state = self.net_state()?;
        let graph = &self.graph;
        let mut motion = AnimNetMotion::default();
        for (m, slot) in motion
            .machines
            .iter_mut()
            .enumerate()
            .take(graph.machines.len())
        {
            let rt = &self.machines[m];
            let fading = rt.previous.is_some() || rt.from_frozen;
            if fading && rt.via.is_some() {
                slot.previous = rt.previous;
                slot.previous_phase =
                    self.phase_q(rt.previous.and_then(|p| Self::phased_node(graph, m, p)));
                slot.transition = rt.via;
                slot.from_frozen = rt.from_frozen;
                slot.fade_ticks = ticks(rt.fade, dt);
            }
            slot.state_ticks = ticks(rt.time_in_state, dt);
        }
        if let Some(st) = self.montages.first().copied().flatten() {
            motion.montage = NetMontageMotion {
                blend_in_ticks: ticks(st.elapsed_s, dt),
                out_len_ticks: if st.out_len_s > 0.0 {
                    ticks(st.out_len_s, dt).max(1)
                } else {
                    0
                },
                out_ticks: if st.out_len_s > 0.0 {
                    ticks(st.out_elapsed_s, dt)
                } else {
                    0
                },
                stopped: st.stopped,
                from_frozen: st.from_frozen,
            };
        }
        motion.root = NetRootDelta::quantise(&self.root_motion).0;
        Some((state, motion))
    }

    /// Checks a predicted state against the graph: what [`Self::restore`] refuses, plus
    /// anything [`Self::predicted_state`] never stores.
    fn check_motion(
        graph: &BoundGraph,
        state: &AnimNetState,
        motion: &AnimNetMotion,
    ) -> Result<(), AnimError> {
        let bad = |what: String| Err(AnimError::NetState(what));
        for (m, mm) in motion.machines.iter().enumerate() {
            let Some(machine) = graph.machines.get(m) else {
                if *mm != NetMachineMotion::default() {
                    return bad(format!("the graph has no machine {m}"));
                }
                continue;
            };
            let current = state.machines[m].map_or(0, |s| s.state);
            match mm.transition {
                None => {
                    if mm.previous.is_some()
                        || mm.from_frozen
                        || mm.fade_ticks != 0
                        || mm.previous_phase != 0
                    {
                        return bad(format!("machine {m} fades with no transition"));
                    }
                }
                Some(t) => {
                    let ok = machine
                        .transitions
                        .get(t as usize)
                        .is_some_and(|t| t.to == current && t.duration > 0.0);
                    if !ok {
                        return bad(format!("machine {m} fades through transition {t}"));
                    }
                    if mm.previous.is_some() == mm.from_frozen {
                        return bad(format!(
                            "machine {m} must fade from either a state or a frozen pose"
                        ));
                    }
                    if mm
                        .previous
                        .is_some_and(|p| p as usize >= machine.states.len())
                    {
                        return bad(format!("machine {m} fades from a state it does not have"));
                    }
                    if mm.from_frozen && mm.previous_phase != 0 {
                        return bad(format!("machine {m} has a phase for a frozen pose"));
                    }
                }
            }
        }
        if state.montage.is_none() && motion.montage != NetMontageMotion::default() {
            return bad("montage blends with no montage".into());
        }
        let mm = motion.montage;
        if (mm.out_len_ticks == 0) && mm.out_ticks != 0 {
            return bad("a montage blend out with no length".into());
        }
        Ok(())
    }

    /// Loads a predicted state stored by [`Self::predicted_state`] (on this instance or the
    /// same graph's on another peer) and puts the instance in predicted mode with ticks of
    /// `dt_s` (ANIM-20a, R13). A state equal to the instance's own changes nothing, so a
    /// first-time predicted tick costs no more than the comparison. Otherwise it sets exactly
    /// the carried fields, by [`Self::restore`]'s rules for each (a machine put in another
    /// state starts that state's nodes again), and starts no fade: the pose is the caller's
    /// ([`Self::fade_from`]). It ends any driving by [`Self::follow`]. Refuses, changing
    /// nothing, what `restore` refuses for the instance's own graph and anything
    /// `predicted_state` never stores.
    pub fn load_predicted(
        &mut self,
        state: &AnimNetState,
        motion: &AnimNetMotion,
        dt_s: f32,
    ) -> Result<(), AnimError> {
        let graph = Arc::clone(&self.graph);
        let hash = graph
            .net_hash()
            .ok_or_else(|| AnimError::Graph("the graph was not bound for the network".into()))?;
        let net = Self::check_net(&graph, state, hash)?;
        Self::check_motion(&graph, state, motion)?;
        let dt = Self::tick_length(dt_s);
        self.followed = None;
        self.driven = false;
        let was = self.predicted_dt.replace(dt);
        if was == Some(dt) && self.predicted_state().as_ref() == Some(&(*state, *motion)) {
            return Ok(());
        }
        for (m, slot) in state.machines.iter().enumerate().take(NET_MACHINES) {
            let Some(s) = slot else { continue };
            let mm = motion.machines[m];
            if self.machines[m].current != s.state {
                for n in &graph.machines[m].states[s.state as usize].subtree {
                    self.nodes[*n as usize] = NodeRt::default();
                }
            }
            let transition = mm
                .transition
                .map(|t| &graph.machines[m].transitions[t as usize]);
            self.machines[m] = MachineRt {
                current: s.state,
                previous: mm.previous,
                from_frozen: mm.from_frozen,
                fade: seconds(mm.fade_ticks, dt),
                fade_len: transition.map_or(0.0, |t| t.duration),
                time_in_state: seconds(mm.state_ticks, dt),
                via: mm.transition,
            };
            // The state fading out first, so a node both play takes the current state's phase.
            if let Some(n) = mm.previous.and_then(|p| Self::phased_node(&graph, m, p)) {
                self.nodes[n as usize] = NodeRt {
                    phase: dequant_unit(mm.previous_phase),
                    started: true,
                    stamp: self.tick,
                };
            }
            if let Some(n) = Self::phased_node(&graph, m, s.state) {
                self.nodes[n as usize] = NodeRt {
                    phase: dequant_unit(s.phase),
                    started: true,
                    stamp: self.tick,
                };
            }
        }
        for (k, &(p, lo, hi)) in net.params.iter().enumerate().take(NET_PARAMS) {
            let Some(q) = state.params[k] else { continue };
            let v = dequant_param(q, lo, hi);
            if graph.ease[p as usize] > 0.0 {
                self.eased[p as usize] = v;
            } else {
                self.params.values[p as usize] = ParamValue::Float(v);
            }
        }
        if !graph.slots.is_empty() {
            let mm = motion.montage;
            self.montages[0] = state.montage.map(|mt| {
                let m = &graph.montages[mt.montage as usize];
                MontageState {
                    montage: mt.montage,
                    section: mt.section,
                    time_s: dequant_unit(mt.time) * graph.clips[m.clip as usize].duration_s,
                    elapsed_s: seconds(mm.blend_in_ticks, dt),
                    out_len_s: seconds(mm.out_len_ticks, dt),
                    out_elapsed_s: seconds(mm.out_ticks, dt),
                    from_frozen: mm.from_frozen,
                    started: true,
                    stopped: mm.stopped,
                }
            });
        }
        self.root_motion = motion.root.delta();
        Ok(())
    }

    /// Starts a correction fade on the drawn pose from `before`, an earlier copy of this
    /// instance that keeps animating with this one's parameters, over `fade_s` seconds
    /// (`anim.net_restore_fade_s`), as [`Self::restore`] does. A fade already running fades
    /// on inside the copy, as in `restore`. A length that is not positive ends any fade.
    pub fn fade_from(&mut self, mut before: AnimGraphInstance, fade_s: f32) {
        if !(fade_s.is_finite() && fade_s > 0.0) {
            self.ghost = None;
            return;
        }
        if let Some(g) = before.ghost.as_deref_mut() {
            g.0.ghost = None;
        }
        before.fade_held = before.ghost.is_some();
        before.predicted_dt = None;
        let pose = Pose::rest(&self.graph.skeleton);
        self.ghost = Some(Box::new((before, pose)));
        self.restore_t = 0.0;
        self.restore_len = fade_s;
    }

    /// True while a correction fade runs on the drawn pose.
    pub fn is_fading_correction(&self) -> bool {
        self.ghost.is_some()
    }

    // ----- Network -----

    /// The phase-keeping node a machine's current state plays: its clip or blend space, or
    /// `None` for a nested machine.
    fn phased_node(graph: &BoundGraph, m: usize, state: u16) -> Option<u16> {
        let node = graph.machines[m].states.get(state as usize)?.node;
        matches!(
            graph.nodes[node as usize],
            BNode::Clip { .. } | BNode::Blend1D { .. } | BNode::Blend2D { .. }
        )
        .then_some(node)
    }

    /// Puts what the net state carries on its grid, so the sender's state after a tick is
    /// exactly what a receiver restores.
    fn snap_to_net_grid(&mut self, graph: &BoundGraph) {
        if graph.net.is_none() {
            return;
        }
        for m in 0..graph.machines.len() {
            if let Some(n) = Self::phased_node(graph, m, self.machines[m].current) {
                let rt = &mut self.nodes[n as usize];
                rt.phase = snap_unit(rt.phase);
            }
        }
        if let Some(st) = self.montages.first_mut().and_then(Option::as_mut) {
            let m = &graph.montages[st.montage as usize];
            let dur = graph.clips[m.clip as usize].duration_s;
            if dur > 0.0 {
                st.time_s = snap_unit(st.time_s / dur) * dur;
            }
        }
    }

    /// The instance's net state, for a graph bound with [`crate::AnimGraph::bind_net`]; `None`
    /// for any other graph.
    pub fn net_state(&self) -> Option<AnimNetState> {
        let graph = &self.graph;
        let net = graph.net.as_ref()?;
        let mut out = AnimNetState::default();
        for (m, slot) in out
            .machines
            .iter_mut()
            .enumerate()
            .take(graph.machines.len())
        {
            let state = self.machines[m].current;
            let phase = Self::phased_node(graph, m, state)
                .map_or(0, |n| quant_unit(self.nodes[n as usize].phase));
            *slot = Some(NetMachine { state, phase });
        }
        for (k, &(p, lo, hi)) in net.params.iter().enumerate() {
            out.params[k] = Some(quant_param(self.read(p), lo, hi));
        }
        out.montage = self.montages.first().copied().flatten().map(|st| {
            let m = &graph.montages[st.montage as usize];
            let dur = graph.clips[m.clip as usize].duration_s;
            NetMontage {
                montage: st.montage,
                section: st.section,
                time: if dur > 0.0 {
                    quant_unit(st.time_s / dur)
                } else {
                    0
                },
            }
        });
        Some(out)
    }

    /// The graph's net layout, when `state` is a state of it.
    fn check_net<'g>(
        graph: &'g BoundGraph,
        state: &AnimNetState,
        graph_hash: u64,
    ) -> Result<&'g crate::net::NetLayout, AnimError> {
        let Some(net) = graph.net.as_ref() else {
            return Err(AnimError::Graph(
                "the graph was not bound for the network".into(),
            ));
        };
        if graph_hash != net.hash {
            return Err(AnimError::NetGraphMismatch {
                expected: net.hash,
                found: graph_hash,
            });
        }
        let bad = |what: String| Err(AnimError::NetState(what));
        for (m, slot) in state.machines.iter().enumerate() {
            match (graph.machines.get(m), slot) {
                (None, None) => {}
                (Some(machine), Some(s)) if (s.state as usize) < machine.states.len() => {}
                (Some(_), Some(s)) => return bad(format!("machine {m} has no state {}", s.state)),
                (Some(_), None) => return bad(format!("machine {m} is missing")),
                (None, Some(_)) => return bad(format!("the graph has no machine {m}")),
            }
        }
        for (k, value) in state.params.iter().enumerate() {
            if value.is_some() != (k < net.params.len()) {
                return bad(format!("networked parameter {k} does not match the graph"));
            }
        }
        if let Some(mt) = state.montage {
            let ok = graph.slots.len() == 1
                && graph
                    .montages
                    .get(mt.montage as usize)
                    .is_some_and(|m| (mt.section as usize) < m.sections.len());
            if !ok {
                return bad(format!(
                    "montage {} section {} is not in the graph",
                    mt.montage, mt.section
                ));
            }
        }
        Ok(net)
    }

    /// Sets the instance to a net state another instance of the same graph sent, so that it
    /// carries on as the sender does. Refuses (and changes nothing) a state for another graph
    /// (`graph_hash` is not [`BoundGraph::net_hash`]) or with a machine, state, parameter,
    /// montage or section the graph does not have. A state equal to [`Self::net_state`]
    /// changes nothing. Otherwise the pose does not cut: for `fade_s` seconds
    /// (`anim.net_restore_fade_s`) [`Self::evaluate`] crossfades from the instance as it was
    /// before the restore, which keeps animating, to the restored one. (A pose frozen at the
    /// restore would stall a moving character's limbs; the twin test in `tests/net.rs` shows
    /// it.) A restore during that fade starts a new one from the instance as it is, without
    /// its fade.
    ///
    /// What the net state carries is set; the rest stays local. A machine in the same state
    /// keeps its crossfade and its time in state; one put in another state starts it, still
    /// fading (from the pose it last showed) if it was fading. Networked parameters set the value the graph reads (the eased value of
    /// an eased one; its value as set stays the caller's). A montage that carries on keeps its
    /// blends.
    pub fn restore(
        &mut self,
        state: &AnimNetState,
        graph_hash: u64,
        fade_s: f32,
    ) -> Result<(), AnimError> {
        let graph = Arc::clone(&self.graph);
        let net = Self::check_net(&graph, state, graph_hash)?;
        if self.net_state().as_ref() == Some(state) {
            return Ok(());
        }
        if fade_s > 0.0 && fade_s.is_finite() {
            // A restore inside a running fade fades from what is drawn, the earlier fade
            // included: the copy keeps its own copy, and only one level deeper is dropped.
            if let Some(g) = self.ghost.as_deref_mut() {
                g.0.ghost = None;
            }
            let mut before = self.clone();
            before.fade_held = before.ghost.is_some();
            let pose = Pose::rest(&graph.skeleton);
            self.ghost = Some(Box::new((before, pose)));
            self.restore_t = 0.0;
            self.restore_len = fade_s;
        } else {
            self.ghost = None;
        }
        for (m, slot) in state.machines.iter().enumerate().take(NET_MACHINES) {
            let Some(s) = slot else { continue };
            let rt = self.machines[m];
            if rt.current != s.state {
                // A machine that was fading keeps fading, from the pose it last showed, as a
                // transition that interrupts a crossfade does.
                let fading = (rt.previous.is_some() || rt.from_frozen) && rt.alpha() < 1.0;
                if fading {
                    self.frozen[m].copy_from(&self.last[m]);
                }
                self.machines[m] = MachineRt {
                    current: s.state,
                    previous: None,
                    from_frozen: fading,
                    fade: 0.0,
                    fade_len: if fading { rt.fade_len } else { 0.0 },
                    time_in_state: 0.0,
                    via: None,
                };
                for n in &graph.machines[m].states[s.state as usize].subtree {
                    self.nodes[*n as usize] = NodeRt::default();
                }
            }
            if let Some(n) = Self::phased_node(&graph, m, s.state) {
                self.nodes[n as usize] = NodeRt {
                    phase: dequant_unit(s.phase),
                    started: true,
                    stamp: self.tick,
                };
            }
        }
        for (k, &(p, lo, hi)) in net.params.iter().enumerate().take(NET_PARAMS) {
            let Some(q) = state.params[k] else { continue };
            let v = dequant_param(q, lo, hi);
            if graph.ease[p as usize] > 0.0 {
                self.eased[p as usize] = v;
            } else {
                self.params.values[p as usize] = ParamValue::Float(v);
            }
        }
        if !graph.slots.is_empty() {
            self.montages[0] = state.montage.map(|mt| {
                let m = &graph.montages[mt.montage as usize];
                let time_s = dequant_unit(mt.time) * graph.clips[m.clip as usize].duration_s;
                match self.montages[0] {
                    Some(mut st) if st.montage == mt.montage => {
                        st.section = mt.section;
                        st.time_s = time_s;
                        if !st.stopped {
                            // Recomputed from the time on the next tick, as the sender does.
                            st.out_len_s = 0.0;
                            st.out_elapsed_s = 0.0;
                        }
                        st
                    }
                    _ => MontageState {
                        montage: mt.montage,
                        section: mt.section,
                        time_s,
                        // As far in as the time says; the restore's fade hides the rest.
                        elapsed_s: if mt.section == 0 && m.rate > 0.0 {
                            (time_s - m.sections[0].start).max(0.0) / m.rate
                        } else {
                            m.blend_in
                        },
                        out_len_s: 0.0,
                        out_elapsed_s: 0.0,
                        from_frozen: false,
                        started: true,
                        stopped: false,
                    },
                }
            });
        }
        Ok(())
    }

    /// Moves every montage by `dt`: through its sections, firing its notifies once per crossing,
    /// starting its blend out when the end is that close, and ending it (with an
    /// `ActionFinished` tagged with its name) when the blend out is done.
    fn advance_montages(&mut self, graph: &BoundGraph, dt: f32, notifies: &mut Vec<AnimNotify>) {
        for tag in self.cut.drain(..) {
            notifies.push(AnimNotify::ActionFinished { tag });
        }
        for slot in 0..self.montages.len() {
            let Some(mut st) = self.montages[slot] else {
                continue;
            };
            let m = &graph.montages[st.montage as usize];
            let clip = &graph.clips[m.clip as usize];
            let mut left = dt * m.rate;
            let mut motion = RootMotionDelta::default();
            let mut ended = false;
            // Each pass ends a section or the tick; a loop of zero-length sections cannot spin.
            for _ in 0..=MAX_SECTIONS * 4 {
                let sec = &m.sections[st.section as usize];
                let from = st.time_s;
                let from_notify = if st.started { from } else { -1e-6 };
                st.started = true;
                let step = left.min((sec.end - from).max(0.0));
                let span = step + (from - from_notify);
                clip.notifies_crossed(from_notify, span, false, notifies);
                notifies_crossed(
                    &m.notifies,
                    clip.duration_s,
                    from_notify,
                    span,
                    false,
                    notifies,
                );
                if m.root_motion && step > 0.0 {
                    motion = motion.then(&clip.root_delta(&graph.skeleton, from, from + step));
                }
                st.time_s = from + step;
                left -= step;
                if left <= 0.0 && st.time_s < sec.end {
                    break;
                }
                match sec.next {
                    Some(n) => {
                        st.section = n;
                        st.time_s = m.sections[n as usize].start;
                    }
                    None => {
                        ended = true;
                        break;
                    }
                }
                if left <= 0.0 {
                    break;
                }
            }
            st.elapsed_s += dt;
            if st.out_len_s > 0.0 {
                st.out_elapsed_s += dt;
            } else if let Some(to_end) = Self::time_to_end(m, &st) {
                let wall = to_end / m.rate;
                if ended || wall <= m.blend_out {
                    st.out_len_s = m.blend_out.max(f32::MIN_POSITIVE);
                    st.out_elapsed_s = if m.blend_out <= 0.0 {
                        st.out_len_s
                    } else {
                        (m.blend_out - wall).max(0.0)
                    };
                }
            }
            if st.from_frozen && st.blend_in(m) >= 1.0 {
                st.from_frozen = false;
            }
            let w = if st.from_frozen {
                st.blend_out()
            } else {
                st.blend_in(m) * st.blend_out()
            };
            if m.root_motion && self.root_motion_enabled {
                let base = self.root_motion;
                self.root_motion = RootMotionDelta::default();
                self.root_motion.add_scaled(&base, 1.0 - w);
                self.root_motion.add_scaled(&motion, w);
            }
            let done = st.out_len_s > 0.0 && st.out_elapsed_s >= st.out_len_s;
            if done {
                notifies.push(AnimNotify::ActionFinished {
                    tag: AnimTag::from_name(&m.name),
                });
                self.montages[slot] = None;
            } else {
                self.montages[slot] = Some(st);
            }
        }
    }

    /// Clip seconds until the montage ends, following its sections; `None` when they loop.
    fn time_to_end(m: &BMontage, st: &MontageState) -> Option<f32> {
        let mut section = st.section as usize;
        let mut total = (m.sections[section].end - st.time_s).max(0.0);
        // A chain longer than the section count has come back on itself.
        for _ in 0..m.sections.len() {
            let Some(n) = m.sections[section].next else {
                return Some(total);
            };
            section = n as usize;
            total += m.sections[section].end - m.sections[section].start;
        }
        None
    }

    /// Moves each eased float toward its value as set, by `1 - e^(-dt / ease_s)` of the gap.
    fn ease_params(&mut self, graph: &BoundGraph, dt: f32) {
        for (i, ease) in graph.ease.iter().enumerate() {
            if *ease <= 0.0 {
                continue;
            }
            let target = self.params.values[i].as_f32();
            let eased = &mut self.eased[i];
            if !target.is_finite() {
                continue;
            }
            if !eased.is_finite() {
                *eased = target;
            }
            let before = *eased;
            *eased += (target - *eased) * (1.0 - euc_math::det::exp(-dt / ease));
            if let Some((lo, hi)) = graph.net.as_ref().and_then(|n| n.ranges[i]) {
                *eased = snap_param(*eased, lo, hi);
                // Near the target a tick's easing rounds back to the same grid step: it moves
                // one step instead, so the eased value reaches the target's step rather than
                // stalling a few steps short of it.
                let goal = snap_param(target, lo, hi);
                if *eased == before && goal != before {
                    let step = (hi - lo) / 65535.0;
                    let next = if goal > before {
                        (before + step).min(goal)
                    } else {
                        (before - step).max(goal)
                    };
                    *eased = snap_param(next, lo, hi);
                }
            }
        }
    }

    /// What the graph reads for parameter `p`: an eased float's eased value, else its value.
    /// A networked parameter reads its value on the wire's grid.
    fn read(&self, p: u16) -> f32 {
        let i = p as usize;
        let v = if self.graph.ease.get(i).is_some_and(|e| *e > 0.0) {
            self.eased[i]
        } else {
            self.params.values[i].as_f32()
        };
        match self.graph.net.as_ref().and_then(|n| n.ranges[i]) {
            Some((lo, hi)) => snap_param(v, lo, hi),
            None => v,
        }
    }

    fn weight(&self, w: BWeight) -> f32 {
        match w {
            BWeight::Const(v) => v,
            BWeight::Param(p) => {
                let v = self.read(p);
                if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
        }
    }

    fn float(&self, p: u16) -> f32 {
        let v = self.read(p);
        if v.is_finite() {
            v
        } else {
            0.0
        }
    }

    /// Blend-space weights, normalised, and the member with the most weight.
    fn blend_weights(&self, node: &BNode, out: &mut [f32; MAX_BLEND_POINTS]) -> (usize, usize) {
        *out = [0.0; MAX_BLEND_POINTS];
        let n = match node {
            BNode::Blend1D { param, points, .. } => {
                let p = self.float(*param);
                let n = points.len();
                if n == 1 || p <= points[0].0 {
                    out[0] = 1.0;
                } else if p >= points[n - 1].0 {
                    out[n - 1] = 1.0;
                } else {
                    let i = points.partition_point(|q| q.0 <= p).clamp(1, n - 1) - 1;
                    let (a, b) = (points[i].0, points[i + 1].0);
                    let s = (p - a) / (b - a);
                    out[i] = 1.0 - s;
                    out[i + 1] = s;
                }
                n
            }
            BNode::Blend2D { x, y, points } => {
                let p = [self.float(*x), self.float(*y)];
                let n = points.len();
                crate::aim::gradient_band_weights(|i| points[i].0, n, p, out);
                n
            }
            _ => 0,
        };
        let mut leader = 0;
        for i in 1..n {
            if out[i] > out[leader] {
                leader = i;
            }
        }
        (n, leader)
    }

    /// Duration and looping of a clip node.
    fn clip_info(graph: &BoundGraph, node: u16) -> (f32, bool) {
        match &graph.nodes[node as usize] {
            BNode::Clip { clip, looping, .. } => (graph.clips[*clip as usize].duration_s, *looping),
            _ => (0.0, false),
        }
    }

    /// Moves a clip cursor from normalised `phase` by `advance_s` seconds of clip time,
    /// gathering its notifies and root motion. Returns the new phase. `started` is false on
    /// the first tick, so a marker at 0 fires.
    #[allow(clippy::too_many_arguments)]
    fn clip_motion(
        &mut self,
        graph: &BoundGraph,
        node: u16,
        phase: f32,
        started: bool,
        advance_s: f32,
        weight: f32,
        emit: bool,
        notifies: &mut Vec<AnimNotify>,
    ) -> f32 {
        let BNode::Clip {
            clip,
            looping,
            root_motion,
            notifies: markers,
            ..
        } = &graph.nodes[node as usize]
        else {
            return phase;
        };
        let clip = &graph.clips[*clip as usize];
        let dur = clip.duration_s;
        let from = phase * dur;
        let from_notify = if started { from } else { -1e-6 };
        let advance = advance_s.max(0.0);
        if emit {
            clip.notifies_crossed(from_notify, advance, *looping, notifies);
            notifies_crossed(markers, dur, from_notify, advance, *looping, notifies);
        }
        if *root_motion && self.root_motion_enabled && weight > 0.0 {
            let d = clip.root_delta_span(&graph.skeleton, from, advance, *looping);
            self.root_motion.add_scaled(&d, weight);
        }
        if dur <= 0.0 {
            return if *looping { 0.0 } else { 1.0 };
        }
        let t = from + advance;
        if *looping {
            (t % dur) / dur
        } else {
            (t / dur).min(1.0)
        }
    }

    fn advance(
        &mut self,
        graph: &BoundGraph,
        node: u16,
        dt: f32,
        weight: f32,
        emit: bool,
        notifies: &mut Vec<AnimNotify>,
    ) {
        if self.nodes[node as usize].stamp == self.tick && self.nodes[node as usize].started {
            return;
        }
        match &graph.nodes[node as usize] {
            BNode::Clip { rate, sync, .. } => {
                let mut rate = *rate;
                if let Some((p, authored)) = sync {
                    rate *= (self.float(*p).abs() / authored).clamp(0.0, MAX_SYNC_RATE);
                }
                let rt = self.nodes[node as usize];
                let phase = self.clip_motion(
                    graph,
                    node,
                    rt.phase,
                    rt.started,
                    dt * rate,
                    weight,
                    emit,
                    notifies,
                );
                self.nodes[node as usize].phase = phase;
                self.mark(node);
            }
            b @ (BNode::Blend1D { .. } | BNode::Blend2D { .. }) => {
                let mut w = [0.0; MAX_BLEND_POINTS];
                let (n, leader) = self.blend_weights(b, &mut w);
                let members: [u16; MAX_BLEND_POINTS] = match b {
                    BNode::Blend1D { points, .. } => {
                        std::array::from_fn(|i| points.get(i).map_or(0, |p| p.1))
                    }
                    BNode::Blend2D { points, .. } => {
                        std::array::from_fn(|i| points.get(i).map_or(0, |p| p.1))
                    }
                    _ => [0; MAX_BLEND_POINTS],
                };
                // The space's cycle length is the weighted member length.
                let mut length = 0.0;
                for i in 0..n {
                    length += w[i] * Self::clip_info(graph, members[i]).0;
                }
                let mut rate = 1.0;
                if let BNode::Blend1D {
                    param,
                    points,
                    speed_sync: true,
                } = b
                {
                    let p = self.float(*param).abs();
                    let edge = if p > points[points.len() - 1].0 {
                        points[points.len() - 1].0
                    } else if p < points[0].0 {
                        points[0].0
                    } else {
                        0.0
                    };
                    if edge > 0.0 {
                        rate = (p / edge).clamp(0.0, MAX_SYNC_RATE);
                    }
                }
                let rt = self.nodes[node as usize];
                let dphase = if length > 0.0 {
                    dt * rate / length
                } else {
                    0.0
                };
                let (_, looping) = Self::clip_info(graph, members[leader]);
                // Members are sampled at the space's phase; their own cursors are not used.
                for i in 0..n {
                    let m = members[i];
                    let (dur, _) = Self::clip_info(graph, m);
                    self.clip_motion(
                        graph,
                        m,
                        rt.phase,
                        rt.started,
                        dphase * dur,
                        weight * w[i],
                        emit && i == leader,
                        notifies,
                    );
                }
                let phase = rt.phase + dphase;
                let rt = &mut self.nodes[node as usize];
                rt.phase = if looping {
                    phase.fract()
                } else {
                    phase.min(1.0)
                };
                rt.started = true;
                rt.stamp = self.tick;
            }
            BNode::Lerp { a, b, weight: wt } => {
                let (a, b, alpha) = (*a, *b, self.weight(*wt));
                self.advance(
                    graph,
                    a,
                    dt,
                    weight * (1.0 - alpha),
                    emit && alpha < 0.5,
                    notifies,
                );
                self.advance(graph, b, dt, weight * alpha, emit && alpha >= 0.5, notifies);
                self.mark(node);
            }
            BNode::Additive {
                base,
                add,
                weight: wt,
            }
            | BNode::Layered {
                base,
                layer: add,
                weight: wt,
                ..
            } => {
                let (base, add, alpha) = (*base, *add, self.weight(*wt));
                self.advance(graph, base, dt, weight, emit, notifies);
                // Overlays never move the root.
                self.advance(graph, add, dt, 0.0, emit && alpha >= 0.5, notifies);
                self.mark(node);
            }
            BNode::Machine(m) => {
                self.advance_machine(graph, *m, dt, weight, emit, notifies);
                self.mark(node);
            }
            BNode::Slot { input, .. } => {
                self.advance(graph, *input, dt, weight, emit, notifies);
                self.mark(node);
            }
        }
    }

    fn mark(&mut self, node: u16) {
        let rt = &mut self.nodes[node as usize];
        rt.started = true;
        rt.stamp = self.tick;
    }

    /// Normalised progress of a node: its phase, or its first child's.
    fn progress(&self, graph: &BoundGraph, node: u16) -> (f32, bool) {
        match &graph.nodes[node as usize] {
            BNode::Clip { looping, .. } => (self.nodes[node as usize].phase, *looping),
            BNode::Blend1D { points, .. } => {
                let (_, looping) = Self::clip_info(graph, points[0].1);
                (self.nodes[node as usize].phase, looping)
            }
            BNode::Blend2D { points, .. } => {
                let (_, looping) = Self::clip_info(graph, points[0].1);
                (self.nodes[node as usize].phase, looping)
            }
            BNode::Lerp { a, .. } => self.progress(graph, *a),
            BNode::Additive { base, .. } | BNode::Layered { base, .. } => {
                self.progress(graph, *base)
            }
            BNode::Slot { input, .. } => self.progress(graph, *input),
            BNode::Machine(m) => {
                let state = self.machines[*m as usize].current;
                let n = graph.machines[*m as usize].states[state as usize].node;
                self.progress(graph, n)
            }
        }
    }

    fn holds(&self, graph: &BoundGraph, m: u16, cond: &BCond) -> bool {
        let rt = &self.machines[m as usize];
        let state_node = graph.machines[m as usize].states[rt.current as usize].node;
        let value = |p: u16| self.params.values[p as usize];
        match *cond {
            BCond::IsTrue(p) => value(p) == ParamValue::Bool(true),
            BCond::IsFalse(p) => value(p) == ParamValue::Bool(false),
            BCond::Greater(p, v) => self.read(p) > v,
            BCond::Less(p, v) => self.read(p) < v,
            BCond::Equals(p, v) => value(p) == ParamValue::Int(v),
            BCond::NotEquals(p, v) => value(p) != ParamValue::Int(v),
            BCond::Event(p) => value(p) == ParamValue::Event(true),
            BCond::Finished => {
                let (phase, looping) = self.progress(graph, state_node);
                !looping && phase >= 1.0 - 1e-6
            }
            BCond::ExitTime(t) => self.progress(graph, state_node).0 >= t,
            BCond::StateTime(t) => rt.time_in_state >= t,
        }
    }

    fn advance_machine(
        &mut self,
        graph: &BoundGraph,
        m: u16,
        dt: f32,
        weight: f32,
        emit: bool,
        notifies: &mut Vec<AnimNotify>,
    ) {
        let machine = &graph.machines[m as usize];
        // At most one transition a tick, the first in declaration order that holds.
        let current = self.machines[m as usize].current;
        let driven = self.driven;
        let fired = machine
            .transitions
            .iter()
            .enumerate()
            .filter(|_| !driven)
            .find(|(_, t)| {
                let from_ok = match t.from {
                    Some(f) => f == current,
                    None => t.to != current,
                };
                from_ok && t.when.iter().all(|c| self.holds(graph, m, c))
            });
        if let Some((index, t)) = fired {
            let rt = self.machines[m as usize];
            let fading = rt.previous.is_some() || rt.from_frozen;
            let mut next = MachineRt {
                current: t.to,
                previous: None,
                from_frozen: false,
                fade: 0.0,
                fade_len: t.duration,
                time_in_state: 0.0,
                via: Some(index as u16),
            };
            if t.duration > 0.0 {
                if fading {
                    // Interrupted: fade out of last tick's blended pose.
                    self.frozen[m as usize].copy_from(&self.last[m as usize]);
                    next.from_frozen = true;
                } else {
                    next.previous = Some(current);
                }
            }
            self.machines[m as usize] = next;
            let entered = &machine.states[t.to as usize];
            for n in &entered.subtree {
                self.nodes[*n as usize] = NodeRt::default();
            }
            if entered.reset_on_enter {
                for nested in &entered.nested {
                    self.reset_machine(graph, *nested);
                }
            }
        }
        let rt = &mut self.machines[m as usize];
        if rt.previous.is_some() || rt.from_frozen {
            rt.fade += dt;
        }
        let alpha = rt.alpha();
        let (cur, prev) = (rt.current, rt.previous);
        // The state being entered gives the notifies from its first tick, so a marker at 0
        // fires; the state fading out goes quiet.
        let cur_node = machine.states[cur as usize].node;
        self.advance(graph, cur_node, dt, weight * alpha, emit, notifies);
        if let Some(p) = prev {
            let prev_node = machine.states[p as usize].node;
            self.advance(
                graph,
                prev_node,
                dt,
                weight * (1.0 - alpha),
                false,
                notifies,
            );
        }
        let rt = &mut self.machines[m as usize];
        rt.time_in_state += dt;
        if alpha >= 1.0 {
            rt.previous = None;
            rt.from_frozen = false;
            rt.via = None;
        }
    }

    /// Puts machine `m` back in its default state with nothing fading, its states' nodes at
    /// the start, and the same for every machine under them. Graphs have no cycles, so this
    /// ends.
    fn reset_machine(&mut self, graph: &BoundGraph, m: u16) {
        let machine = &graph.machines[m as usize];
        self.machines[m as usize] = MachineRt {
            current: machine.default,
            previous: None,
            from_frozen: false,
            fade: 0.0,
            fade_len: 0.0,
            time_in_state: 0.0,
            via: None,
        };
        for state in &machine.states {
            for n in &state.subtree {
                self.nodes[*n as usize] = NodeRt::default();
            }
            for nested in &state.nested {
                self.reset_machine(graph, *nested);
            }
        }
    }

    /// Samples clip node `node` at normalised `phase`, holding its root when it gives root
    /// motion.
    fn eval_clip(
        &self,
        graph: &BoundGraph,
        node: u16,
        phase: f32,
        out: &mut Pose,
    ) -> Result<(), AnimError> {
        let BNode::Clip {
            clip, root_motion, ..
        } = &graph.nodes[node as usize]
        else {
            return Ok(());
        };
        let clip = &graph.clips[*clip as usize];
        let t = phase * clip.duration_s;
        clip.sample(&graph.skeleton, t, out)?;
        if *root_motion && self.root_motion_enabled {
            clip.strip_root(&graph.skeleton, t, out);
        }
        Ok(())
    }

    fn eval(
        &self,
        graph: &BoundGraph,
        node: u16,
        out: &mut Pose,
        scratch: &mut [Pose],
        last: &mut [Pose],
    ) -> Result<(), AnimError> {
        match &graph.nodes[node as usize] {
            BNode::Clip { .. } => {
                self.eval_clip(graph, node, self.nodes[node as usize].phase, out)?;
            }
            b @ (BNode::Blend1D { .. } | BNode::Blend2D { .. }) => {
                let phase = self.nodes[node as usize].phase;
                let mut w = [0.0; MAX_BLEND_POINTS];
                let (n, _) = self.blend_weights(b, &mut w);
                let member = |i: usize| match b {
                    BNode::Blend1D { points, .. } => points[i].1,
                    BNode::Blend2D { points, .. } => points[i].1,
                    _ => 0,
                };
                let (temp, _) = split(scratch)?;
                let mut first = true;
                for (i, &wi) in w.iter().enumerate().take(n) {
                    if wi <= 0.0 {
                        continue;
                    }
                    if first {
                        self.eval_clip(graph, member(i), phase, out)?;
                        out.begin_sum(wi);
                        first = false;
                    } else {
                        self.eval_clip(graph, member(i), phase, temp)?;
                        out.add_to_sum(temp, wi);
                    }
                }
                out.finish_sum();
            }
            BNode::Lerp { a, b, weight } => {
                let alpha = self.weight(*weight);
                if alpha >= 1.0 {
                    self.eval(graph, *b, out, scratch, last)?;
                } else {
                    self.eval(graph, *a, out, scratch, last)?;
                    if alpha > 0.0 {
                        let (temp, rest) = split(scratch)?;
                        self.eval(graph, *b, temp, rest, last)?;
                        out.blend_toward(temp, alpha);
                    }
                }
            }
            BNode::Additive { base, add, weight } => {
                self.eval(graph, *base, out, scratch, last)?;
                let alpha = self.weight(*weight);
                if alpha > 0.0 {
                    let (temp, rest) = split(scratch)?;
                    self.eval(graph, *add, temp, rest, last)?;
                    out.add_additive(temp, &graph.reference, alpha);
                }
            }
            BNode::Layered {
                base,
                layer,
                weight,
                mask,
            } => {
                self.eval(graph, *base, out, scratch, last)?;
                let alpha = self.weight(*weight);
                if alpha > 0.0 {
                    let (temp, rest) = split(scratch)?;
                    self.eval(graph, *layer, temp, rest, last)?;
                    out.blend_masked(temp, alpha, mask);
                }
            }
            BNode::Machine(m) => {
                let rt = &self.machines[*m as usize];
                let machine = &graph.machines[*m as usize];
                let alpha = rt.alpha();
                self.eval(
                    graph,
                    machine.states[rt.current as usize].node,
                    out,
                    scratch,
                    last,
                )?;
                if alpha < 1.0 {
                    if let Some(p) = rt.previous {
                        let (temp, rest) = split(scratch)?;
                        self.eval(graph, machine.states[p as usize].node, temp, rest, last)?;
                        out.blend_toward(temp, 1.0 - alpha);
                    } else if rt.from_frozen {
                        out.blend_toward(&self.frozen[*m as usize], 1.0 - alpha);
                    }
                }
                if let Some(slot) = last.get_mut(*m as usize) {
                    slot.copy_from(out);
                }
            }
            BNode::Slot { slot, input, mask } => {
                self.eval(graph, *input, out, scratch, last)?;
                let k = graph.machines.len() + *slot as usize;
                if let Some(st) = self.montages[*slot as usize] {
                    let m = &graph.montages[st.montage as usize];
                    let clip = &graph.clips[m.clip as usize];
                    let (temp, _) = split(scratch)?;
                    clip.sample(&graph.skeleton, st.time_s, temp)?;
                    if m.root_motion && self.root_motion_enabled {
                        clip.strip_root(&graph.skeleton, st.time_s, temp);
                    }
                    let (fade_in, fade_out) = (st.blend_in(m), st.blend_out());
                    if st.from_frozen {
                        // From the slot's last pose toward the montage, then the whole of
                        // that toward the input as it blends out.
                        temp.blend_toward(&self.frozen[k], 1.0 - fade_in);
                        out.blend_masked(temp, fade_out, mask);
                    } else {
                        out.blend_masked(temp, fade_in * fade_out, mask);
                    }
                }
                if let Some(l) = last.get_mut(k) {
                    l.copy_from(out);
                }
            }
        }
        Ok(())
    }
}

fn split(scratch: &mut [Pose]) -> Result<(&mut Pose, &mut [Pose]), AnimError> {
    scratch
        .split_first_mut()
        .ok_or_else(|| AnimError::Graph("no scratch pose".into()))
}
