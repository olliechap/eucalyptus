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

use crate::clip::{notifies_crossed, AnimNotify, RootMotionDelta};
use crate::graph::{BCond, BNode, BWeight, BoundGraph, ParamKind, MAX_BLEND_POINTS, MAX_SYNC_RATE};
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
    scratch: Vec<Pose>,
    frozen: Vec<Pose>,
    last: Vec<Pose>,
    root_motion: RootMotionDelta,
    tick: u32,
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
            })
            .collect();
        Self {
            params,
            eased,
            root_motion_enabled: true,
            nodes: vec![NodeRt::default(); graph.nodes.len()],
            machines,
            scratch: vec![rest.clone(); graph.scratch],
            frozen: vec![rest.clone(); graph.machines.len()],
            last: vec![rest; graph.machines.len()],
            root_motion: RootMotionDelta::default(),
            tick: 0,
            graph,
        }
    }

    pub fn graph(&self) -> &Arc<BoundGraph> {
        &self.graph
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
        let graph = Arc::clone(&self.graph);
        let dt = if dt_s.is_finite() { dt_s.max(0.0) } else { 0.0 };
        self.tick = self.tick.wrapping_add(1);
        self.root_motion = RootMotionDelta::default();
        self.ease_params(&graph, dt);
        self.advance(&graph, graph.root, dt, 1.0, true, notifies);
        out.set_rest(&graph.skeleton);
        let mut scratch = std::mem::take(&mut self.scratch);
        let mut last = std::mem::take(&mut self.last);
        let result = self.eval(&graph, graph.root, out, &mut scratch, &mut last);
        self.scratch = scratch;
        self.last = last;
        for v in &mut self.params.values {
            if let ParamValue::Event(fired) = v {
                *fired = false;
            }
        }
        result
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
            *eased += (target - *eased) * (1.0 - (-dt / ease).exp());
        }
    }

    /// What the graph reads for parameter `p`: an eased float's eased value, else its value.
    fn read(&self, p: u16) -> f32 {
        let i = p as usize;
        if self.graph.ease.get(i).is_some_and(|e| *e > 0.0) {
            self.eased[i]
        } else {
            self.params.values[i].as_f32()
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
                // Gradient-band interpolation (Johansen 2009).
                let mut sum = 0.0;
                for i in 0..n {
                    let pi = points[i].0;
                    let mut w: f32 = 1.0;
                    for (j, (pj, _)) in points.iter().enumerate() {
                        if i == j {
                            continue;
                        }
                        let e = [pj[0] - pi[0], pj[1] - pi[1]];
                        let len2 = e[0] * e[0] + e[1] * e[1];
                        let d = [p[0] - pi[0], p[1] - pi[1]];
                        let h = 1.0 - (d[0] * e[0] + d[1] * e[1]) / len2;
                        w = w.min(h.clamp(0.0, 1.0));
                    }
                    out[i] = w;
                    sum += w;
                }
                if sum > 1e-12 {
                    for w in out.iter_mut().take(n) {
                        *w /= sum;
                    }
                } else {
                    // Degenerate: the nearest point.
                    let near = (0..n)
                        .min_by(|a, b| {
                            let d = |i: usize| {
                                let q = points[i].0;
                                (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)
                            };
                            d(*a).total_cmp(&d(*b))
                        })
                        .unwrap_or(0);
                    out[near] = 1.0;
                }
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
        let fired = machine.transitions.iter().find(|t| {
            let from_ok = match t.from {
                Some(f) => f == current,
                None => t.to != current,
            };
            from_ok && t.when.iter().all(|c| self.holds(graph, m, c))
        });
        if let Some(t) = fired {
            let rt = self.machines[m as usize];
            let fading = rt.previous.is_some() || rt.from_frozen;
            let mut next = MachineRt {
                current: t.to,
                previous: None,
                from_frozen: false,
                fade: 0.0,
                fade_len: t.duration,
                time_in_state: 0.0,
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
        }
        Ok(())
    }
}

fn split(scratch: &mut [Pose]) -> Result<(&mut Pose, &mut [Pose]), AnimError> {
    scratch
        .split_first_mut()
        .ok_or_else(|| AnimError::Graph("no scratch pose".into()))
}
