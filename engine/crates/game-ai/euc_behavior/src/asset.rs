//! The brain asset (BEH-08): one versioned format holding a brain's blackboard layout, its trees
//! and its state machine. Authored as RON (`.brain.ron`), cooked to bytes.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::Resource;
use serde::{Deserialize, Serialize};

use crate::hsm::{State, Transition, When};
use crate::utility::{Consideration, Input, OptionC};
use crate::{
    BbKeyDef, BbLayout, BbType, BehaviorError, BehaviorTree, BrainAssetId, BtNodeDef, BtStatus,
    BtTaskRegistry, Hsm, HsmDef,
};
use crate::{
    ResponseCurve, UtilitySet, UtilitySetDef, MAX_CONSIDERATIONS, MAX_OPTIONS, MAX_UTILITY_SETS,
};

/// The brain asset format's version; the RON and the cooked bytes both carry it. Version 2 adds
/// utility sets (BEH-11); version 1 still loads.
pub const BRAIN_FORMAT_VERSION: u32 = 2;

/// A brain as an author writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrainAssetDef {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub blackboard: Vec<BbKeyDef>,
    /// Named trees.
    pub trees: Vec<(String, BtNodeDef)>,
    /// The state machine; without one, the first tree runs on its own.
    #[serde(default)]
    pub machine: Option<HsmDef>,
    /// Named utility sets states may host (version 2).
    #[serde(default)]
    pub utility: Vec<(String, UtilitySetDef)>,
}

impl BrainAssetDef {
    pub fn from_ron(text: &str) -> Result<Self, BehaviorError> {
        euc_reflect::from_ron(text).map_err(|e| BehaviorError::InvalidAsset(format!("brain: {e}")))
    }

    pub fn to_ron(&self) -> Result<String, BehaviorError> {
        euc_reflect::to_ron(self).map_err(|e| BehaviorError::InvalidAsset(format!("brain: {e}")))
    }
}

/// A cooked brain: what every brain using it shares.
#[derive(Clone, Debug, PartialEq)]
pub struct BrainAsset {
    pub name: String,
    pub layout: Arc<BbLayout>,
    pub trees: Vec<BehaviorTree>,
    pub machine: Option<Hsm>,
    pub utility: Vec<UtilitySet>,
}

impl BrainAsset {
    /// Cooks a definition against the task registry.
    pub fn cook(def: &BrainAssetDef, registry: &BtTaskRegistry) -> Result<Self, BehaviorError> {
        if def.version != 1 && def.version != BRAIN_FORMAT_VERSION {
            return Err(BehaviorError::InvalidAsset(format!(
                "brain `{}`: format version {}, expected 1 or {BRAIN_FORMAT_VERSION}",
                def.name, def.version
            )));
        }
        let uses_utility = !def.utility.is_empty()
            || def
                .machine
                .as_ref()
                .is_some_and(|m| m.states.iter().any(|s| s.utility.is_some()));
        if def.version == 1 && uses_utility {
            return Err(BehaviorError::InvalidAsset(format!(
                "brain `{}`: utility sets need format version 2",
                def.name
            )));
        }
        if def.utility.len() > MAX_UTILITY_SETS {
            return Err(BehaviorError::InvalidAsset(format!(
                "brain `{}`: more than {MAX_UTILITY_SETS} utility sets",
                def.name
            )));
        }
        if def.trees.is_empty() {
            return Err(BehaviorError::InvalidAsset(format!(
                "brain `{}` has no trees",
                def.name
            )));
        }
        let layout = Arc::new(BbLayout::cook(&def.blackboard)?);
        crate::civilian::check_layout(&layout)?;
        let mut trees = Vec::new();
        for (i, (name, t)) in def.trees.iter().enumerate() {
            if def.trees[..i].iter().any(|(n, _)| n == name) {
                return Err(BehaviorError::InvalidAsset(format!(
                    "tree `{name}` declared twice"
                )));
            }
            trees.push(BehaviorTree::cook(name, t, registry, &layout)?);
        }
        let tree_index = |n: &str| def.trees.iter().position(|(t, _)| t == n).map(|i| i as u16);
        let mut utility = Vec::new();
        for (i, (name, u)) in def.utility.iter().enumerate() {
            if def.utility[..i].iter().any(|(n, _)| n == name) {
                return Err(BehaviorError::InvalidAsset(format!(
                    "utility set `{name}` declared twice"
                )));
            }
            utility.push(UtilitySet::cook(name, u, &layout, registry, tree_index)?);
        }
        let machine = match &def.machine {
            Some(m) => Some(Hsm::cook(m, &layout, tree_index, |n| {
                def.utility
                    .iter()
                    .position(|(u, _)| u == n)
                    .map(|i| i as u16)
            })?),
            None => None,
        };
        Ok(Self {
            name: def.name.clone(),
            layout,
            trees,
            machine,
            utility,
        })
    }

    /// The tree with this name.
    pub fn tree(&self, name: &str) -> Option<u16> {
        self.trees
            .iter()
            .position(|t| t.name == name)
            .map(|i| i as u16)
    }

    /// The utility set with this name.
    pub fn utility_set(&self, name: &str) -> Option<u16> {
        self.utility
            .iter()
            .position(|u| u.name == name)
            .map(|i| i as u16)
    }

    /// The cooked bytes: a versioned header, the layout, each tree's cooked form, the machine and
    /// (version 2) the utility sets.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        w.0.extend_from_slice(b"EBRN");
        w.u32(BRAIN_FORMAT_VERSION);
        w.str(&self.name);
        w.u16(self.layout.len() as u16);
        for i in 0..self.layout.len() as u16 {
            w.str(self.layout.name(i).unwrap_or_default());
            w.u8(type_code(self.layout.ty(i).unwrap_or(BbType::Bool)));
        }
        w.u16(self.trees.len() as u16);
        for t in &self.trees {
            let b = t.to_bytes();
            w.u32(b.len() as u32);
            w.0.extend_from_slice(&b);
        }
        match &self.machine {
            None => w.u8(0),
            Some(m) => {
                w.u8(1);
                w.u16(m.initial);
                w.u16(m.states.len() as u16);
                for s in &m.states {
                    w.str(&s.name);
                    for o in [s.parent, s.tree, s.initial, s.utility] {
                        w.u16(o.unwrap_or(u16::MAX));
                    }
                    w.u16(s.transitions.len() as u16);
                    for t in &s.transitions {
                        w.u16(t.to);
                        match t.when {
                            When::Key { key, op, value } => {
                                w.u8(0);
                                w.u16(key);
                                w.u8(op as u8);
                                w.0.extend_from_slice(&value.to_bits().to_le_bytes());
                            }
                            When::TreeDone(st) => {
                                w.u8(1);
                                w.u8(st as u8);
                            }
                            When::Always => w.u8(2),
                        }
                    }
                }
            }
        }
        w.u16(self.utility.len() as u16);
        for u in &self.utility {
            write_set(&mut w, u);
        }
        w.0
    }

    /// Loads cooked bytes, binding trees to `registry`. Any bytes give an asset or an error,
    /// never a panic.
    pub fn from_bytes(bytes: &[u8], registry: &BtTaskRegistry) -> Result<Self, BehaviorError> {
        let bad = |why: &str| BehaviorError::InvalidAsset(format!("cooked brain: {why}"));
        let mut r = R { b: bytes, at: 0 };
        if r.take(4)? != b"EBRN" {
            return Err(bad("not a cooked brain"));
        }
        let version = r.u32()?;
        if version != 1 && version != BRAIN_FORMAT_VERSION {
            return Err(bad(&format!(
                "format version {version}, expected 1 or {BRAIN_FORMAT_VERSION}"
            )));
        }
        let name = r.str()?;
        let mut keys = Vec::new();
        for _ in 0..r.u16()? {
            let name = r.str()?;
            let ty = type_from(r.u8()?).ok_or_else(|| bad("unknown key type"))?;
            keys.push(BbKeyDef { name, ty });
        }
        let layout = Arc::new(BbLayout::cook(&keys)?);
        let mut trees = Vec::new();
        for _ in 0..r.u16()? {
            let n = r.u32()? as usize;
            trees.push(BehaviorTree::from_bytes(r.take(n)?, registry, &layout)?);
        }
        if trees.is_empty() {
            return Err(bad("no trees"));
        }
        let machine = match r.u8()? {
            0 => None,
            1 => {
                let initial = r.u16()?;
                let count = usize::from(r.u16()?);
                if count == 0 || count > crate::hsm::MAX_STATES {
                    return Err(bad("state count out of range"));
                }
                let mut states = Vec::with_capacity(count);
                for _ in 0..count {
                    let name = r.str()?;
                    let opt = |v: u16| (v != u16::MAX).then_some(v);
                    let (parent, tree, init) = (opt(r.u16()?), opt(r.u16()?), opt(r.u16()?));
                    let utility = if version >= 2 { opt(r.u16()?) } else { None };
                    if tree.is_some_and(|t| usize::from(t) >= trees.len()) {
                        return Err(bad("tree index out of range"));
                    }
                    let mut transitions = Vec::new();
                    for _ in 0..r.u16()? {
                        let to = r.u16()?;
                        let when = match r.u8()? {
                            0 => {
                                let key = r.u16()?;
                                let op =
                                    cmp_from(r.u8()?).ok_or_else(|| bad("unknown comparison"))?;
                                let mut a = [0u8; 8];
                                a.copy_from_slice(r.take(8)?);
                                let value = f64::from_bits(u64::from_le_bytes(a));
                                if usize::from(key) >= layout.len() || !value.is_finite() {
                                    return Err(bad("transition key or value out of range"));
                                }
                                When::Key { key, op, value }
                            }
                            1 => When::TreeDone(
                                status_from(r.u8()?).ok_or_else(|| bad("unknown status"))?,
                            ),
                            2 => When::Always,
                            _ => return Err(bad("unknown transition kind")),
                        };
                        transitions.push(Transition { to, when });
                    }
                    states.push(State {
                        name,
                        parent,
                        tree,
                        initial: init,
                        transitions,
                        utility,
                    });
                }
                let m = Hsm { states, initial };
                m.check()?;
                Some(m)
            }
            _ => return Err(bad("unknown machine marker")),
        };
        let mut utility = Vec::new();
        if version >= 2 {
            let count = usize::from(r.u16()?);
            if count > MAX_UTILITY_SETS {
                return Err(bad("utility set count out of range"));
            }
            for _ in 0..count {
                let mut set = read_set(&mut r)?;
                set.rebind(&layout, registry, trees.len())?;
                if utility.iter().any(|u: &UtilitySet| u.name == set.name) {
                    return Err(bad("a utility set declared twice"));
                }
                utility.push(set);
            }
        }
        if let Some(m) = &machine
            && m.states
                .iter()
                .any(|s| s.utility.is_some_and(|u| usize::from(u) >= utility.len()))
        {
            return Err(bad("utility set index out of range"));
        }
        crate::civilian::check_layout(&layout)?;
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        Ok(Self {
            name,
            layout,
            trees,
            machine,
            utility,
        })
    }
}

fn f32_bits(w: &mut W, v: f32) {
    w.u32(v.to_bits());
}

fn write_set(w: &mut W, u: &UtilitySet) {
    w.str(&u.name);
    f32_bits(w, u.inertia);
    w.u8(u.top_n);
    w.u8(u.options.len() as u8);
    for o in &u.options {
        w.str(&o.name);
        w.u16(o.tree);
        w.u8(o.rank);
        f32_bits(w, o.weight);
        w.u8(o.count);
        let range = usize::from(o.first)..usize::from(o.first) + usize::from(o.count);
        for c in &u.considerations[range] {
            w.u8(match c.input {
                Input::Key(_) => 0,
                Input::DistanceTo(_) => 1,
                Input::ThreatAwareness => 2,
                Input::ThreatDistance => 3,
                Input::TicksSinceChosen => 4,
                Input::Scorer(_) => 5,
            });
            w.str(&c.name);
            f32_bits(w, c.lo);
            f32_bits(w, c.hi);
            f32_bits(w, c.missing);
            match &c.curve {
                ResponseCurve::Linear { m, b } => {
                    w.u8(0);
                    f32_bits(w, *m);
                    f32_bits(w, *b);
                }
                ResponseCurve::Logistic { k, x0 } => {
                    w.u8(1);
                    f32_bits(w, *k);
                    f32_bits(w, *x0);
                }
                ResponseCurve::Exponential { k } => {
                    w.u8(2);
                    f32_bits(w, *k);
                }
                ResponseCurve::Piecewise(points) => {
                    w.u8(3);
                    w.u8(points.len() as u8);
                    for (x, y) in points {
                        f32_bits(w, *x);
                        f32_bits(w, *y);
                    }
                }
            }
        }
    }
}

fn read_set(r: &mut R<'_>) -> Result<UtilitySet, BehaviorError> {
    let bad = |why: &str| BehaviorError::InvalidAsset(format!("cooked brain: {why}"));
    let name = r.str()?;
    let inertia = r.f32()?;
    let top_n = r.u8()?;
    let count = usize::from(r.u8()?);
    if count == 0 || count > MAX_OPTIONS {
        return Err(bad("utility option count out of range"));
    }
    let mut options = Vec::with_capacity(count);
    let mut considerations = Vec::new();
    for i in 0..count {
        let oname = r.str()?;
        let tree = r.u16()?;
        let rank = r.u8()?;
        let weight = r.f32()?;
        let n = r.u8()?;
        if usize::from(n) > MAX_CONSIDERATIONS {
            return Err(bad("consideration count out of range"));
        }
        let first = considerations.len() as u16;
        for _ in 0..n {
            let tag = r.u8()?;
            let cname = r.str()?;
            let (lo, hi, missing) = (r.f32()?, r.f32()?, r.f32()?);
            let input = match tag {
                // Keys and scorers are bound by name in `UtilitySet::rebind`.
                0 => Input::Key(0),
                1 => Input::DistanceTo(0),
                2 => Input::ThreatAwareness,
                3 => Input::ThreatDistance,
                4 => Input::TicksSinceChosen,
                5 => Input::Scorer(0),
                _ => return Err(bad("unknown consideration input")),
            };
            let curve = match r.u8()? {
                0 => ResponseCurve::Linear {
                    m: r.f32()?,
                    b: r.f32()?,
                },
                1 => ResponseCurve::Logistic {
                    k: r.f32()?,
                    x0: r.f32()?,
                },
                2 => ResponseCurve::Exponential { k: r.f32()? },
                3 => {
                    let points = usize::from(r.u8()?);
                    if points > crate::MAX_CURVE_POINTS {
                        return Err(bad("too many curve points"));
                    }
                    let mut p = Vec::with_capacity(points);
                    for _ in 0..points {
                        p.push((r.f32()?, r.f32()?));
                    }
                    ResponseCurve::Piecewise(p)
                }
                _ => return Err(bad("unknown response curve")),
            };
            considerations.push(Consideration {
                input,
                name: cname,
                lo,
                hi,
                missing,
                curve,
                option: i as u8,
            });
        }
        options.push(OptionC {
            name: oname,
            tree,
            rank,
            weight,
            comp: if n == 0 {
                0.0
            } else {
                1.0 - 1.0 / f32::from(n)
            },
            first,
            count: n,
        });
    }
    Ok(UtilitySet {
        name,
        options,
        considerations,
        inertia,
        top_n,
    })
}

fn type_code(t: BbType) -> u8 {
    t as u8
}

fn type_from(c: u8) -> Option<BbType> {
    use BbType::*;
    [Bool, I32, U32, F32, Vec3, Pos, Entity]
        .get(usize::from(c))
        .copied()
}

fn cmp_from(c: u8) -> Option<crate::CmpOp> {
    use crate::CmpOp::*;
    [Eq, Ne, Lt, Le, Gt, Ge, IsSet, NotSet]
        .get(usize::from(c))
        .copied()
}

fn status_from(c: u8) -> Option<BtStatus> {
    [BtStatus::Success, BtStatus::Failure, BtStatus::Running]
        .get(usize::from(c))
        .copied()
}

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn str(&mut self, v: &str) {
        let n = v.len().min(usize::from(u16::MAX));
        self.u16(n as u16);
        self.0.extend_from_slice(&v.as_bytes()[..n]);
    }
}

struct R<'a> {
    b: &'a [u8],
    at: usize,
}

impl R<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], BehaviorError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| BehaviorError::InvalidAsset("cooked brain: truncated".into()))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, BehaviorError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, BehaviorError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, BehaviorError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Result<f32, BehaviorError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn str(&mut self) -> Result<String, BehaviorError> {
        let n = usize::from(self.u16()?);
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| BehaviorError::InvalidAsset("cooked brain: a name is not UTF-8".into()))
    }
}

/// Every brain asset a game uses.
#[derive(Clone, Debug, Default)]
pub struct BrainLibrary {
    assets: Vec<Arc<BrainAsset>>,
    by_name: BTreeMap<String, BrainAssetId>,
}

impl Resource for BrainLibrary {}

impl BrainLibrary {
    pub fn add(&mut self, asset: BrainAsset) -> Result<BrainAssetId, BehaviorError> {
        if self.by_name.contains_key(&asset.name) {
            return Err(BehaviorError::InvalidAsset(format!(
                "brain `{}` is already in the library",
                asset.name
            )));
        }
        let id = BrainAssetId(self.assets.len() as u32);
        self.by_name.insert(asset.name.clone(), id);
        self.assets.push(Arc::new(asset));
        Ok(id)
    }

    pub fn id(&self, name: &str) -> Option<BrainAssetId> {
        self.by_name.get(name).copied()
    }

    pub fn get(&self, id: BrainAssetId) -> Option<&Arc<BrainAsset>> {
        self.assets.get(id.0 as usize)
    }
}
