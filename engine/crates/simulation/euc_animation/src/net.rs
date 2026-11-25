//! `AnimNetState`: what a networked graph instance sends each tick (ANIM-08).
//!
//! The net state is not a pose. It is each machine's current state and the phase of that
//! state's node, the networked float parameters as the graph reads them (eased), and the
//! montage on the graph's slot. Everything in it is quantised: phases and montage time are
//! 16-bit fractions, parameters are `i16` over a range the graph declares. An instance of a
//! graph bound with [`crate::AnimGraph::bind_net`] keeps those values on the wire's grid
//! every tick, so a receiver that restores a net state carries on exactly as the sender
//! does: the same states, phases, parameters and montage, tick for tick.
//!
//! Graph identity is not in the per-tick state: [`BoundGraph::net_hash`] is sent once, on a
//! reliable channel, by whoever registers the instance for replication, and
//! [`crate::AnimGraphInstance::restore`] refuses a state for another graph.

use serde::{Deserialize, Serialize};

use crate::graph::{children, BCond, BNode, BoundGraph, ParamKind};
use crate::math::Fnv;
use crate::AnimError;

/// Most machines a networked graph may have.
pub const NET_MACHINES: usize = 2;
/// Most networked parameters a graph may declare.
pub const NET_PARAMS: usize = 4;

/// A machine's current state and the phase of the state's node (a 16-bit fraction; 0 for a
/// state that plays a nested machine, which is sent on its own).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NetMachine {
    pub state: u16,
    pub phase: u16,
}

/// The montage playing on the graph's slot: its index, its section and its clip time as a
/// 16-bit fraction of the clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NetMontage {
    pub montage: u16,
    pub section: u16,
    pub time: u16,
}

/// A networked instance's state. An entry is `None` where the graph has no such machine or
/// parameter, and `montage` is `None` with nothing playing, so each costs one bit on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnimNetState {
    pub machines: [Option<NetMachine>; NET_MACHINES],
    pub params: [Option<i16>; NET_PARAMS],
    pub montage: Option<NetMontage>,
}

/// What a graph bound with [`crate::AnimGraph::bind_net`] sends, checked once at binding.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NetLayout {
    pub hash: u64,
    /// The networked parameters, in declaration order: index, min, max.
    pub params: Vec<(u16, f32, f32)>,
    /// Per graph parameter: its range when it is networked.
    pub ranges: Vec<Option<(f32, f32)>>,
}

fn refuse<T>(why: String) -> Result<T, AnimError> {
    Err(AnimError::Graph(format!("not networkable: {why}")))
}

impl NetLayout {
    pub(crate) fn check(g: &BoundGraph) -> Result<Self, AnimError> {
        if g.machines.len() > NET_MACHINES {
            return refuse(format!(
                "{} machines; the net state carries {NET_MACHINES}",
                g.machines.len()
            ));
        }
        if g.slots.len() > 1 {
            return refuse(format!(
                "{} slots; the net state carries one montage",
                g.slots.len()
            ));
        }
        let mut params = Vec::new();
        let mut ranges = vec![None; g.params.len()];
        for (i, decl) in g.source.parameters.iter().enumerate() {
            let Some([lo, hi]) = decl.net else { continue };
            if !matches!(decl.kind, ParamKind::Float(_)) {
                return refuse(format!(
                    "parameter {} is networked but not a float",
                    decl.name
                ));
            }
            if !(lo.is_finite() && hi.is_finite() && hi > lo) {
                return refuse(format!("parameter {}'s net range is empty", decl.name));
            }
            params.push((i as u16, lo, hi));
            ranges[i] = Some((lo, hi));
        }
        if params.len() > NET_PARAMS {
            return refuse(format!(
                "{} networked parameters; the net state carries {NET_PARAMS}",
                params.len()
            ));
        }
        // A predicted instance carries a state and a transition index in 8 bits (ANIM-20a).
        for m in &g.machines {
            if m.states.len() > crate::predict::MAX_NET_STATES
                || m.transitions.len() > crate::predict::MAX_NET_TRANSITIONS
            {
                return refuse(format!(
                    "machine {} has {} states and {} transitions; the predicted state carries \
                     {} of each",
                    m.name,
                    m.states.len(),
                    m.transitions.len(),
                    crate::predict::MAX_NET_STATES
                ));
            }
        }
        // On a graph with root-motion content, an eased float that is not networked would be
        // local state a predicted rollback cannot restore, and root motion would drift
        // (ANIM-20a, R13).
        let root_motion = g.nodes.iter().any(|n| {
            matches!(
                n,
                BNode::Clip {
                    root_motion: true,
                    ..
                }
            )
        }) || g.montages.iter().any(|m| m.root_motion);
        if root_motion {
            for (i, decl) in g.source.parameters.iter().enumerate() {
                if matches!(decl.kind, ParamKind::Float(_))
                    && g.ease.get(i).is_some_and(|e| *e > 0.0)
                    && decl.net.is_none()
                {
                    return refuse(format!(
                        "parameter {} is eased but not networked, on a graph with root motion: \
                         its eased value would be local state a predicted correction cannot \
                         restore; network it or drop its easing",
                        decl.name
                    ));
                }
            }
        }
        // Every clip a state plays is locked to the state's phase: a state's node is a clip
        // or a blend space (whose members play at the space's phase), or a nested machine.
        let mut locked = vec![false; g.nodes.len()];
        for m in &g.machines {
            for s in &m.states {
                let n = s.node as usize;
                match &g.nodes[n] {
                    BNode::Clip { .. } => locked[n] = true,
                    BNode::Blend1D { points, .. } => {
                        locked[n] = true;
                        points.iter().for_each(|p| locked[p.1 as usize] = true);
                    }
                    BNode::Blend2D { points, .. } => {
                        locked[n] = true;
                        points.iter().for_each(|p| locked[p.1 as usize] = true);
                    }
                    BNode::Machine(_) => {}
                    _ => {
                        return refuse(format!(
                            "state {}/{} plays node {}, which is not a clip, a blend space or \
                             a machine, so its clips are not locked to the state's phase",
                            m.name, s.name, g.node_names[n]
                        ))
                    }
                }
            }
            for t in &m.transitions {
                if t.when.iter().any(|c| matches!(c, BCond::StateTime(_))) {
                    return refuse(format!(
                        "machine {} has a StateTime condition; time in state is not on the wire",
                        m.name
                    ));
                }
            }
        }
        // A clip or blend space the root reaches outside a state runs on its own phase.
        let mut seen = vec![false; g.nodes.len()];
        let mut stack = vec![g.root];
        let mut kids = Vec::new();
        while let Some(n) = stack.pop() {
            if std::mem::replace(&mut seen[n as usize], true) {
                continue;
            }
            let node = &g.nodes[n as usize];
            let plays = matches!(
                node,
                BNode::Clip { .. } | BNode::Blend1D { .. } | BNode::Blend2D { .. }
            );
            if plays && !locked[n as usize] {
                return refuse(format!(
                    "node {} plays outside a machine state, so its phase is not on the wire",
                    g.node_names[n as usize]
                ));
            }
            kids.clear();
            children(node, &g.machines, &mut kids);
            stack.extend_from_slice(&kids);
        }
        Ok(Self {
            hash: net_hash(g),
            params,
            ranges,
        })
    }
}

/// 64-bit FNV-1a over the graph's canonical RON, the skeleton's hash, and each bound clip's
/// name, skeleton hash, duration and sample rate (a clip's duration changes what a phase
/// means).
fn net_hash(g: &BoundGraph) -> u64 {
    let mut h = Fnv::new();
    h.bytes(&g.source.content_hash().to_le_bytes());
    h.bytes(&g.skeleton.hash.to_le_bytes());
    h.bytes(&(g.clips.len() as u32).to_le_bytes());
    for c in &g.clips {
        h.bytes(&(c.name.len() as u32).to_le_bytes());
        h.bytes(c.name.as_bytes());
        h.bytes(&c.skeleton.to_le_bytes());
        h.f32(c.duration_s);
        h.f32(c.sample_rate_hz);
    }
    h.0
}

impl BoundGraph {
    /// The graph's identity on the wire, for a graph bound with
    /// [`crate::AnimGraph::bind_net`]: stable across builds and toolchains for the same graph,
    /// skeleton and clips. `None` for a graph bound without it.
    pub fn net_hash(&self) -> Option<u64> {
        self.net.as_ref().map(|n| n.hash)
    }

    /// True when the graph was bound with [`crate::AnimGraph::bind_net`].
    pub fn is_networked(&self) -> bool {
        self.net.is_some()
    }
}

/// A fraction in `[0, 1]` on the 16-bit grid.
pub(crate) fn quant_unit(v: f32) -> u16 {
    if v.is_finite() {
        (v.clamp(0.0, 1.0) * 65535.0).round() as u16
    } else {
        0
    }
}

pub(crate) fn dequant_unit(q: u16) -> f32 {
    q as f32 / 65535.0
}

/// A value in `[lo, hi]` as an `i16`.
pub(crate) fn quant_param(v: f32, lo: f32, hi: f32) -> i16 {
    let t = if v.is_finite() {
        (v - lo) / (hi - lo)
    } else {
        0.0
    };
    (quant_unit(t) as i32 - 32768) as i16
}

pub(crate) fn dequant_param(q: i16, lo: f32, hi: f32) -> f32 {
    lo + dequant_unit((q as i32 + 32768) as u16) * (hi - lo)
}

pub(crate) fn snap_param(v: f32, lo: f32, hi: f32) -> f32 {
    dequant_param(quant_param(v, lo, hi), lo, hi)
}

pub(crate) fn snap_unit(v: f32) -> f32 {
    dequant_unit(quant_unit(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_is_idempotent() {
        for i in 0..=2000 {
            let v = i as f32 / 2000.0;
            let s = snap_unit(v);
            assert_eq!(snap_unit(s).to_bits(), s.to_bits());
            let p = snap_param(v * 9.0 - 1.0, -1.0, 8.0);
            assert_eq!(snap_param(p, -1.0, 8.0).to_bits(), p.to_bits());
        }
        assert_eq!(quant_param(-5.0, -1.0, 8.0), i16::MIN);
        assert_eq!(quant_param(50.0, -1.0, 8.0), i16::MAX);
        assert_eq!(quant_unit(f32::NAN), 0);
    }
}
