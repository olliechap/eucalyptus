//! Utility sets (BEH-11): a state can host a set of options instead of a tree. Each option has a
//! rank, a weight and up to eight considerations; each consideration reads an input, normalises it
//! into a range and shapes it with a [`ResponseCurve`]. Scores are computed SoA across every brain
//! that shares a set ([`UtilityBatch`]) and are the same bits as one brain alone. Dual utility then
//! picks: the highest rank with a score above 0, then a weighted draw among its top N, with inertia
//! for the current option and commitment to one whose tree is still running.
//!
//! Scoring, for option *i* with *n* considerations in declared order:
//! - the input *x*, or the consideration's `missing` value when it has none (the curve is then
//!   not applied);
//! - `x' = clamp((x − lo) / (hi − lo), 0, 1)` and `c = curve(x')`;
//! - compensation on each consideration, `c' = c + (1 − c) × m × c` with `m = 1 − 1/n`;
//! - the option's score `weight × Π c'`, multiplied in order from 1.0.

use euc_ecs::Entity;
use euc_math::{Rng, WorldPos};
use serde::{Deserialize, Serialize};

use crate::{
    Awareness, BbDyn, BbLayout, BbType, BehaviorError, Blackboard, BtTaskRegistry,
    PerceptionMemory, ResponseCurve,
};

/// Most options in one set.
pub const MAX_OPTIONS: usize = 32;
/// Most considerations on one option.
pub const MAX_CONSIDERATIONS: usize = 8;
/// Most utility sets in one brain asset.
pub const MAX_UTILITY_SETS: usize = 64;
/// Most candidates `top_n` may keep.
pub(crate) const MAX_TOP_N: u8 = 8;

/// What a consideration reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UtilityInput {
    /// A Bool, I32, U32, F32 or Entity key (an entity counts as 1 when set).
    Key(String),
    /// The flat (x, z) distance in metres from the brain's position to a Pos key.
    DistanceTo(String),
    /// The awareness, 0 to 3, of the brain's most threatening perception record; 0 with none.
    ThreatAwareness,
    /// The flat distance to that record's last known point.
    ThreatDistance,
    /// Ticks since this option last started.
    TicksSinceChosen,
    /// A registered [`UtilityScorer`]'s value.
    Scorer(String),
}

fn unit_range() -> (f32, f32) {
    (0.0, 1.0)
}

fn identity() -> ResponseCurve {
    ResponseCurve::Linear { m: 1.0, b: 0.0 }
}

fn one() -> f32 {
    1.0
}

fn tenth() -> f32 {
    0.1
}

fn one_u8() -> u8 {
    1
}

/// One consideration as an author writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConsiderationDef {
    pub input: UtilityInput,
    #[serde(default = "unit_range")]
    pub range: (f32, f32),
    #[serde(default = "identity")]
    pub curve: ResponseCurve,
    /// The score when the input has no value.
    #[serde(default)]
    pub missing: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UtilityOptionDef {
    pub name: String,
    /// The tree the option runs, by name in the brain asset.
    pub tree: String,
    #[serde(default)]
    pub rank: u8,
    #[serde(default = "one")]
    pub weight: f32,
    #[serde(default)]
    pub considerations: Vec<ConsiderationDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UtilitySetDef {
    pub options: Vec<UtilityOptionDef>,
    /// How much the current option's score is raised by, 0 to 1.
    #[serde(default = "tenth")]
    pub inertia: f32,
    /// How many of the best options a draw chooses among, 1 to 8.
    #[serde(default = "one_u8")]
    pub top_n: u8,
}

/// A cooked input: keys and scorers by index, names kept for the cooked bytes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    Key(u16),
    DistanceTo(u16),
    ThreatAwareness,
    ThreatDistance,
    TicksSinceChosen,
    Scorer(u16),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Consideration {
    pub input: Input,
    /// The key or scorer name of `input`, empty for the others.
    pub name: String,
    pub lo: f32,
    pub hi: f32,
    pub missing: f32,
    pub curve: ResponseCurve,
    /// The option it belongs to.
    pub option: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OptionC {
    pub name: String,
    pub tree: u16,
    pub rank: u8,
    pub weight: f32,
    /// `1 − 1/n` for its `n` considerations (0 with none).
    pub comp: f32,
    /// Its considerations: `first .. first + count` of the set's.
    pub first: u16,
    pub count: u8,
}

/// A cooked set, stored SoA: considerations flattened, options by index.
#[derive(Clone, Debug, PartialEq)]
pub struct UtilitySet {
    pub(crate) name: String,
    pub(crate) options: Vec<OptionC>,
    pub(crate) considerations: Vec<Consideration>,
    pub(crate) inertia: f32,
    pub(crate) top_n: u8,
}

/// The option a selection chose; `start` when its tree starts afresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtilityPick {
    pub option: u8,
    pub start: bool,
}

/// One brain's place in one set; `last_chosen[i] == u64::MAX` means never.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UtilityState {
    pub current: Option<u8>,
    pub last_chosen: Vec<u64>,
    /// The last think's scores, inertia included, by option.
    pub last_scores: Vec<f32>,
}

/// What a scorer and the inputs may read: only the brain's own data and perception.
pub struct UtilityView<'a> {
    pub entity: Entity,
    pub tick: u64,
    pub bb: &'a Blackboard,
    pub perception: Option<&'a PerceptionMemory>,
    /// Where the brain is, when it has a body.
    pub pos: Option<WorldPos>,
    pub state: &'a UtilityState,
}

/// A game's consideration input, registered by name ([`BtTaskRegistry::register_scorer`]).
pub trait UtilityScorer: Send + Sync + 'static {
    /// An input value for a consideration; must be pure. Non-finite counts as missing.
    fn score(&self, view: &UtilityView<'_>) -> f32;
}

fn flat(a: WorldPos, b: WorldPos) -> f32 {
    let (dx, dz) = (a.0.x - b.0.x, a.0.z - b.0.z);
    (dx * dx + dz * dz).sqrt() as f32
}

impl UtilitySet {
    /// Cooks `def`. `tree_index` resolves tree names in the brain asset.
    pub fn cook(
        name: &str,
        def: &UtilitySetDef,
        layout: &BbLayout,
        registry: &BtTaskRegistry,
        tree_index: impl Fn(&str) -> Option<u16>,
    ) -> Result<Self, BehaviorError> {
        let bad = |option: Option<&str>, why: String| {
            BehaviorError::InvalidAsset(match option {
                Some(o) => format!("utility set `{name}`, option `{o}`: {why}"),
                None => format!("utility set `{name}`: {why}"),
            })
        };
        if def.options.is_empty() || def.options.len() > MAX_OPTIONS {
            return Err(bad(None, format!("needs 1 to {MAX_OPTIONS} options")));
        }
        if !def.inertia.is_finite() || !(0.0..=1.0).contains(&def.inertia) {
            return Err(bad(None, "inertia must be 0 to 1".into()));
        }
        if def.top_n == 0 || def.top_n > MAX_TOP_N {
            return Err(bad(None, "top_n must be 1 to 8".into()));
        }
        let mut options = Vec::new();
        let mut considerations = Vec::new();
        for (i, o) in def.options.iter().enumerate() {
            let on = Some(o.name.as_str());
            if def.options[..i].iter().any(|p| p.name == o.name) {
                return Err(bad(on, "declared twice".into()));
            }
            let tree =
                tree_index(&o.tree).ok_or_else(|| bad(on, format!("no tree `{}`", o.tree)))?;
            if o.considerations.len() > MAX_CONSIDERATIONS {
                return Err(bad(
                    on,
                    format!("more than {MAX_CONSIDERATIONS} considerations"),
                ));
            }
            if !o.weight.is_finite() || !(0.0..=1.0).contains(&o.weight) {
                return Err(bad(on, "weight must be 0 to 1".into()));
            }
            let first = considerations.len() as u16;
            for c in &o.considerations {
                let (input, cname) = match &c.input {
                    UtilityInput::Key(k) => {
                        let idx = layout
                            .index(k)
                            .ok_or_else(|| BehaviorError::MissingKey(k.clone(), name.into()))?;
                        match layout.ty(idx) {
                            Some(
                                BbType::Bool
                                | BbType::I32
                                | BbType::U32
                                | BbType::F32
                                | BbType::Entity,
                            ) => {}
                            _ => return Err(bad(on, format!("key `{k}` is not a number"))),
                        }
                        (Input::Key(idx), k.clone())
                    }
                    UtilityInput::DistanceTo(k) => {
                        let idx = layout
                            .index(k)
                            .ok_or_else(|| BehaviorError::MissingKey(k.clone(), name.into()))?;
                        if layout.ty(idx) != Some(BbType::Pos) {
                            return Err(bad(on, format!("key `{k}` is not a position")));
                        }
                        (Input::DistanceTo(idx), k.clone())
                    }
                    UtilityInput::ThreatAwareness => (Input::ThreatAwareness, String::new()),
                    UtilityInput::ThreatDistance => (Input::ThreatDistance, String::new()),
                    UtilityInput::TicksSinceChosen => (Input::TicksSinceChosen, String::new()),
                    UtilityInput::Scorer(s) => {
                        let idx = registry
                            .scorer_index(s)
                            .ok_or_else(|| bad(on, format!("no scorer `{s}` is registered")))?;
                        (Input::Scorer(idx), s.clone())
                    }
                };
                let (lo, hi) = c.range;
                if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                    return Err(bad(on, "a range must be finite with lo < hi".into()));
                }
                if !c.missing.is_finite() || !(0.0..=1.0).contains(&c.missing) {
                    return Err(bad(on, "missing must be 0 to 1".into()));
                }
                c.curve.validate().map_err(|e| bad(on, e.to_string()))?;
                considerations.push(Consideration {
                    input,
                    name: cname,
                    lo,
                    hi,
                    missing: c.missing,
                    curve: c.curve.clone(),
                    option: i as u8,
                });
            }
            let n = o.considerations.len();
            options.push(OptionC {
                name: o.name.clone(),
                tree,
                rank: o.rank,
                weight: o.weight,
                comp: if n == 0 { 0.0 } else { 1.0 - 1.0 / n as f32 },
                first,
                count: n as u8,
            });
        }
        Ok(Self {
            name: name.to_string(),
            options,
            considerations,
            inertia: def.inertia,
            top_n: def.top_n,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn len(&self) -> usize {
        self.options.len()
    }

    pub fn is_empty(&self) -> bool {
        self.options.is_empty()
    }

    pub fn option_name(&self, option: usize) -> &str {
        &self.options[option].name
    }

    pub fn option_tree(&self, option: usize) -> u16 {
        self.options[option].tree
    }

    /// Re-checks a loaded set against a layout and registry: keys of the right type, scorers
    /// registered (rebinding scorer indices by name), trees in range.
    pub(crate) fn rebind(
        &mut self,
        layout: &BbLayout,
        registry: &BtTaskRegistry,
        trees: usize,
    ) -> Result<(), BehaviorError> {
        let bad = |why: String| {
            BehaviorError::InvalidAsset(format!("utility set `{}`: {why}", self.name))
        };
        if self.options.is_empty() || self.options.len() > MAX_OPTIONS {
            return Err(bad("option count out of range".into()));
        }
        if !self.inertia.is_finite()
            || !(0.0..=1.0).contains(&self.inertia)
            || self.top_n == 0
            || self.top_n > MAX_TOP_N
        {
            return Err(bad("inertia or top_n out of range".into()));
        }
        let mut next = 0usize;
        for (i, o) in self.options.iter().enumerate() {
            if usize::from(o.tree) >= trees
                || usize::from(o.first) != next
                || usize::from(o.count) > MAX_CONSIDERATIONS
                || !o.weight.is_finite()
                || !(0.0..=1.0).contains(&o.weight)
                || self.options[..i].iter().any(|p| p.name == o.name)
            {
                return Err(bad("an option is out of range".into()));
            }
            next += usize::from(o.count);
        }
        if next != self.considerations.len() {
            return Err(bad("consideration count out of range".into()));
        }
        for (i, o) in self.options.iter().enumerate() {
            let range = usize::from(o.first)..usize::from(o.first) + usize::from(o.count);
            if self.considerations[range]
                .iter()
                .any(|c| usize::from(c.option) != i)
            {
                return Err(bad("a consideration is under the wrong option".into()));
            }
        }
        for c in &mut self.considerations {
            match c.input {
                Input::Key(_) | Input::DistanceTo(_) => {
                    let idx = layout.index(&c.name).ok_or_else(|| {
                        BehaviorError::MissingKey(c.name.clone(), self.name.clone())
                    })?;
                    let distance = matches!(c.input, Input::DistanceTo(_));
                    let ok = match layout.ty(idx) {
                        Some(BbType::Pos) => distance,
                        Some(BbType::Vec3) | None => false,
                        Some(_) => !distance,
                    };
                    if !ok {
                        return Err(bad(format!("key `{}` has the wrong type", c.name)));
                    }
                    c.input = if distance {
                        Input::DistanceTo(idx)
                    } else {
                        Input::Key(idx)
                    };
                }
                Input::Scorer(_) => {
                    c.input = Input::Scorer(
                        registry
                            .scorer_index(&c.name)
                            .ok_or_else(|| bad(format!("no scorer `{}` is registered", c.name)))?,
                    );
                }
                _ => {}
            }
            if usize::from(c.option) >= self.options.len() {
                return Err(bad("a consideration's option is out of range".into()));
            }
            if !c.lo.is_finite() || !c.hi.is_finite() || c.lo >= c.hi {
                return Err(bad("a range out of order".into()));
            }
            if !c.missing.is_finite() || !(0.0..=1.0).contains(&c.missing) {
                return Err(bad("missing out of range".into()));
            }
            c.curve.validate()?;
        }
        Ok(())
    }

    /// The input of consideration `j` for one brain, or `None` when it has no value.
    fn input(&self, j: usize, view: &UtilityView<'_>, registry: &BtTaskRegistry) -> Option<f32> {
        let threat = || {
            view.perception
                .and_then(|p| p.most_threatening(Awareness::Unaware))
        };
        match self.considerations[j].input {
            Input::Key(k) => view
                .bb
                .get_dyn(k)
                .and_then(|v| v.as_f64())
                .map(|v| v as f32),
            Input::DistanceTo(k) => match (view.pos, view.bb.get_dyn(k)) {
                (Some(at), Some(BbDyn::Pos(p))) => Some(flat(at, p)),
                _ => None,
            },
            Input::ThreatAwareness => Some(threat().map_or(0.0, |r| r.awareness as u8 as f32)),
            Input::ThreatDistance => match (view.pos, threat()) {
                (Some(at), Some(r)) => Some(flat(at, r.last_pos)),
                _ => None,
            },
            Input::TicksSinceChosen => {
                let o = usize::from(self.considerations[j].option);
                match view.state.last_chosen.get(o).copied() {
                    Some(t) if t != u64::MAX => Some(view.tick.saturating_sub(t) as f32),
                    _ => None,
                }
            }
            Input::Scorer(s) => registry
                .scorer(s)
                .map(|sc| sc.score(view))
                .filter(|v| v.is_finite()),
        }
    }

    /// Dual-utility selection for one brain. `scores` are this brain's, in option order, inertia
    /// not applied; `running` is whether the current option's tree is still running.
    pub fn select(
        &self,
        scores: &[f32],
        state: &mut UtilityState,
        running: bool,
        tick: u64,
        rng: &mut Rng,
    ) -> Option<UtilityPick> {
        let n = self.options.len();
        state.last_chosen.resize(n, u64::MAX);
        state.last_scores.clear();
        state.last_scores.extend_from_slice(&scores[..n]);
        if let Some(c) = state.current.filter(|c| usize::from(*c) < n) {
            state.last_scores[usize::from(c)] *= 1.0 + self.inertia;
        }
        let s = &state.last_scores;
        let Some(rank) = (0..n)
            .filter(|i| s[*i] > 0.0)
            .map(|i| self.options[i].rank)
            .max()
        else {
            state.current = None;
            return None;
        };
        // The bucket, by score descending then index ascending, cut to `top_n`.
        let mut top = [0u8; MAX_OPTIONS];
        let mut len = 0usize;
        for i in (0..n).filter(|i| s[*i] > 0.0 && self.options[*i].rank == rank) {
            let mut at = len;
            while at > 0 && s[usize::from(top[at - 1])] < s[i] {
                top[at] = top[at - 1];
                at -= 1;
            }
            top[at] = i as u8;
            len += 1;
        }
        let len = len.min(usize::from(self.top_n));
        let candidates = &top[..len];
        if running
            && let Some(c) = state.current
            && candidates.contains(&c)
        {
            return Some(UtilityPick {
                option: c,
                start: false,
            });
        }
        let chosen = if len == 1 {
            candidates[0]
        } else {
            let total: f32 = candidates.iter().map(|c| s[usize::from(*c)]).sum();
            let u = rng.f32() * total;
            let mut sum = 0.0;
            let mut pick = candidates[len - 1];
            for c in candidates {
                sum += s[usize::from(*c)];
                if sum > u {
                    pick = *c;
                    break;
                }
            }
            pick
        };
        let start = state.current != Some(chosen) || !running;
        if start {
            state.last_chosen[usize::from(chosen)] = tick;
        }
        state.current = Some(chosen);
        Some(UtilityPick {
            option: chosen,
            start,
        })
    }
}

/// Columns kept across calls, so a warm call allocates nothing.
#[derive(Debug, Default)]
pub struct UtilityBatch {
    /// Consideration-major: consideration `j`'s value for brain `i` at `j * brains + i`.
    values: Vec<f32>,
    missing: Vec<bool>,
    /// Brain-major option scores.
    scores: Vec<f32>,
}

impl UtilityBatch {
    /// Scores every option for `brains` brains; returns brain-major scores, `set.len()` per brain,
    /// inertia not applied. `view(i)` is brain `i`'s view. The same bits whatever the batch size.
    pub fn score<'v>(
        &mut self,
        set: &UtilitySet,
        registry: &BtTaskRegistry,
        brains: usize,
        mut view: impl FnMut(usize) -> UtilityView<'v>,
    ) -> &[f32] {
        let nc = set.considerations.len();
        let no = set.options.len();
        self.values.clear();
        self.values.resize(nc * brains, 0.0);
        self.missing.clear();
        self.missing.resize(nc * brains, false);
        // Gather: one brain at a time, into each consideration's column.
        for i in 0..brains {
            let v = view(i);
            for j in 0..nc {
                match set.input(j, &v, registry) {
                    Some(x) => self.values[j * brains + i] = x,
                    None => self.missing[j * brains + i] = true,
                }
            }
        }
        // Column by column: normalise, curve, missing, compensation.
        for (j, c) in set.considerations.iter().enumerate() {
            let col = &mut self.values[j * brains..(j + 1) * brains];
            let span = c.hi - c.lo;
            for x in col.iter_mut() {
                *x = ((*x - c.lo) / span).clamp(0.0, 1.0);
            }
            c.curve.eval_column(col);
            let miss = &self.missing[j * brains..(j + 1) * brains];
            for (x, m) in col.iter_mut().zip(miss) {
                if *m {
                    *x = c.missing;
                }
            }
            let comp = set.options[usize::from(c.option)].comp;
            for x in col.iter_mut() {
                *x += (1.0 - *x) * comp * *x;
            }
        }
        // Products in declared order, then the weight.
        self.scores.clear();
        self.scores.resize(no * brains, 0.0);
        for (o, opt) in set.options.iter().enumerate() {
            for i in 0..brains {
                let mut p = 1.0f32;
                for j in usize::from(opt.first)..usize::from(opt.first) + usize::from(opt.count) {
                    p *= self.values[j * brains + i];
                }
                self.scores[i * no + o] = opt.weight * p;
            }
        }
        &self.scores
    }
}
