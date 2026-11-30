//! Environment queries (BEH-06): pick a position by generating candidates, filtering them and
//! scoring the rest, as data (`.eqs.ron`). The flank, cover and retreat queries the engine ships
//! are in [`EqsLibrary::builtin`].
//!
//! A query runs in slices of test evaluations, so many brains share a per-tick budget
//! (`ai.eqs_evals_per_tick`) and a big query spreads over ticks. Everything it reads comes in
//! through [`EqsEnv`] (navmesh, physics snapshot, cover) and [`EqsContexts`] (where the querier
//! and its target are, as the brain perceives them), and candidates are visited in a fixed order,
//! so a query gives the same answer on every machine. A path cost test runs navigation's bounded
//! cost query and spends one evaluation for each polygon it expands, so no query can run an
//! unbounded search inside the decide budget.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::Resource;
use euc_math::{Vec3, WorldPos};
use euc_nav::{NavLayer, NavMesh, PathCostLimits, PathCostQuery, QueryFilter as NavFilter};
use euc_physics::{QueryFilter, Ray, SceneQuery};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;
use serde::{Deserialize, Serialize};

use crate::{BehaviorError, CoverIndex, CoverPointId};

/// Most candidates a query may generate.
pub const EQS_MAX_CANDIDATES: u32 = 256;
/// Most tests in a query.
pub const EQS_MAX_TESTS: usize = 16;
/// Most evaluations one query spends in one slice.
pub const EQS_SLICE: u32 = 64;
/// Most navmesh polygons one path cost test expands; a candidate further away counts as having
/// no path. Each expansion costs one evaluation on top of the test's own.
pub const EQS_PATH_MAX_NODES: usize = 64;

/// A point a query measures from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EqsContext {
    Querier,
    Target,
}

/// Where candidates come from. Every candidate is snapped to the navmesh; ones off it are
/// dropped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EqsGenerator {
    /// `count` points spread evenly over the ring from `min_m` to `max_m` around the context.
    Ring {
        around: EqsContext,
        min_m: f32,
        max_m: f32,
        count: u32,
    },
    /// A square grid `half_m` either side of the context.
    Grid {
        around: EqsContext,
        half_m: f32,
        spacing_m: f32,
    },
    /// Free cover points within `radius_m` of the context.
    Cover { around: EqsContext, radius_m: f32 },
}

/// What a test measures for a candidate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EqsTest {
    /// Metres from the context, horizontally.
    Distance { to: EqsContext },
    /// 1 when a ray from the context's eye to the candidate's eye is clear, else 0.
    LineOfSight { from: EqsContext, eye_m: f32 },
    /// Cost of the navmesh path from the querier: metres through polygon edges, weighted by
    /// area cost. Infinite when there is none within [`EQS_PATH_MAX_NODES`] polygons, or when
    /// a filter's `max` rules it out.
    PathCost,
    /// 1 when the candidate is inside the context's view cone, else 0.
    InFacingCone { of: EqsContext, half_angle_deg: f32 },
    /// How well the candidate's cover shields it from the context (1 to -1); -1 when the
    /// candidate is not a cover point.
    CoverFrom { of: EqsContext },
}

/// What a test does with its value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EqsMode {
    /// Drops candidates whose value is outside `min..=max`.
    Filter { min: f32, max: f32 },
    /// Adds the value, scaled to 0..1 over the candidates left, times `weight`; a negative
    /// weight prefers small values.
    Score { weight: f32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqsTestDef {
    pub test: EqsTest,
    pub mode: EqsMode,
}

/// A query as authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqsQueryDef {
    pub name: String,
    pub generator: EqsGenerator,
    pub tests: Vec<EqsTestDef>,
}

impl EqsQueryDef {
    pub fn from_ron(text: &str) -> Result<Self, BehaviorError> {
        let def: Self = euc_reflect::from_ron(text)
            .map_err(|e| BehaviorError::InvalidAsset(format!("eqs: {e}")))?;
        def.validate()?;
        Ok(def)
    }

    pub fn validate(&self) -> Result<(), BehaviorError> {
        let bad = |why: String| {
            Err(BehaviorError::InvalidAsset(format!(
                "eqs {}: {why}",
                self.name
            )))
        };
        let ok = |v: f32| v.is_finite();
        match &self.generator {
            EqsGenerator::Ring {
                min_m,
                max_m,
                count,
                ..
            } => {
                if !(ok(*min_m) && ok(*max_m) && *min_m >= 0.0 && max_m >= min_m) {
                    return bad("ring needs 0 <= min_m <= max_m".into());
                }
                if *count == 0 || *count > EQS_MAX_CANDIDATES {
                    return bad(format!("ring count must be 1 to {EQS_MAX_CANDIDATES}"));
                }
            }
            EqsGenerator::Grid {
                half_m, spacing_m, ..
            } => {
                if !(ok(*half_m) && ok(*spacing_m) && *half_m > 0.0 && *spacing_m > 0.0) {
                    return bad("grid needs positive half_m and spacing_m".into());
                }
                // In f64 and bounded before any cast: a huge `half_m` or a tiny `spacing_m`
                // must not wrap or saturate into a small side.
                let across = 2.0 * f64::from(*half_m) / f64::from(*spacing_m);
                let cap = f64::from(EQS_MAX_CANDIDATES);
                let side = across.floor() + 1.0;
                if !(across.is_finite() && across < cap) || side * side > cap {
                    return bad(format!("grid makes more than {EQS_MAX_CANDIDATES} points"));
                }
            }
            EqsGenerator::Cover { radius_m, .. } => {
                if !(ok(*radius_m) && *radius_m > 0.0) {
                    return bad("cover radius must be positive".into());
                }
            }
        }
        if self.tests.len() > EQS_MAX_TESTS {
            return bad(format!("more than {EQS_MAX_TESTS} tests"));
        }
        for t in &self.tests {
            match t.mode {
                EqsMode::Filter { min, max } if min.is_nan() || max.is_nan() || min > max => {
                    return bad("a filter needs min <= max".into());
                }
                EqsMode::Score { weight } if !ok(weight) => {
                    return bad("a score weight must be finite".into());
                }
                _ => {}
            }
            match t.test {
                EqsTest::LineOfSight { eye_m, .. } if !(ok(eye_m) && eye_m >= 0.0) => {
                    return bad("eye_m must be 0 or more".into());
                }
                EqsTest::InFacingCone { half_angle_deg, .. }
                    if !(ok(half_angle_deg) && (0.0..=180.0).contains(&half_angle_deg)) =>
                {
                    return bad("half_angle_deg must be 0 to 180".into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// True when a test or the generator measures from the target.
    pub fn needs_target(&self) -> bool {
        let generator = match self.generator {
            EqsGenerator::Ring { around, .. }
            | EqsGenerator::Grid { around, .. }
            | EqsGenerator::Cover { around, .. } => around,
        };
        generator == EqsContext::Target
            || self.tests.iter().any(|t| match t.test {
                EqsTest::Distance { to: c }
                | EqsTest::LineOfSight { from: c, .. }
                | EqsTest::InFacingCone { of: c, .. }
                | EqsTest::CoverFrom { of: c } => c == EqsContext::Target,
                EqsTest::PathCost => false,
            })
    }
}

/// Where the querier and its target are, as the brain knows them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqsContexts {
    pub querier: WorldPos,
    pub querier_facing: Vec3,
    pub target: Option<WorldPos>,
    pub target_facing: Vec3,
}

impl EqsContexts {
    fn pos(&self, c: EqsContext) -> Option<WorldPos> {
        match c {
            EqsContext::Querier => Some(self.querier),
            EqsContext::Target => self.target,
        }
    }

    fn facing(&self, c: EqsContext) -> Vec3 {
        match c {
            EqsContext::Querier => self.querier_facing,
            EqsContext::Target => self.target_facing,
        }
    }
}

/// The world a query reads.
#[derive(Clone, Copy)]
pub struct EqsEnv<'a> {
    pub mesh: &'a NavMesh,
    pub layer: NavLayer,
    pub nav_filter: &'a NavFilter,
    /// How far from a candidate the navmesh is searched for it.
    pub extents: Vec3,
    pub physics: &'a SceneQuery,
    /// Which colliders block a line of sight.
    pub sight_filter: &'a QueryFilter,
    pub cover: Option<&'a CoverIndex>,
    /// Smoke the line-of-sight test sees through only below its blocking depth (GAME-32).
    pub sight_blockers: Option<&'a crate::SightBlockers>,
}

/// A candidate that passed every filter.
#[derive(Clone, Debug, PartialEq)]
pub struct EqsCandidate {
    pub pos: WorldPos,
    pub cover: Option<CoverPointId>,
    pub score: f32,
    /// One value per test, in the query's order.
    pub values: Vec<f32>,
}

/// A finished query: the best candidate, and every survivor best first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EqsResult {
    pub best: Option<WorldPos>,
    pub best_cover: Option<CoverPointId>,
    pub score: f32,
    pub candidates: Vec<EqsCandidate>,
    /// Test evaluations spent, generation included.
    pub evaluations: u32,
}

#[derive(Clone, Debug)]
struct Cand {
    pos: WorldPos,
    cover: Option<CoverPointId>,
    alive: bool,
    values: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Snapping raw point `next` to the navmesh.
    Snap {
        next: usize,
    },
    /// Evaluating test `test` on candidate `next`.
    Test {
        test: usize,
        next: usize,
    },
    Done,
}

/// One query in flight.
#[derive(Clone, Debug)]
pub struct EqsRun {
    query: Arc<EqsQueryDef>,
    ctx: EqsContexts,
    raw: Vec<(WorldPos, Option<CoverPointId>)>,
    generated: bool,
    cands: Vec<Cand>,
    stage: Stage,
    evaluations: u32,
    paths: PathCostQuery,
}

/// Spreads `count` points over a ring, by the golden angle so any prefix is even too.
fn ring_points(center: WorldPos, min_m: f32, max_m: f32, count: u32) -> Vec<WorldPos> {
    const GOLDEN: f32 = 2.399_963_2;
    (0..count)
        .map(|i| {
            let f = (i as f32 + 0.5) / count as f32;
            let r = min_m + (max_m - min_m) * f;
            let a = GOLDEN * i as f32;
            center.offset(Vec3::new(
                r * euc_math::det::cos(a),
                0.0,
                r * euc_math::det::sin(a),
            ))
        })
        .collect()
}

impl EqsRun {
    pub fn new(query: Arc<EqsQueryDef>, ctx: EqsContexts) -> Self {
        Self {
            query,
            ctx,
            raw: Vec::new(),
            generated: false,
            cands: Vec::new(),
            stage: Stage::Snap { next: 0 },
            evaluations: 0,
            paths: PathCostQuery::new(),
        }
    }

    pub fn query(&self) -> &EqsQueryDef {
        &self.query
    }

    pub fn is_done(&self) -> bool {
        self.stage == Stage::Done
    }

    fn generate(&mut self, env: &EqsEnv<'_>) {
        self.generated = true;
        if self.query.needs_target() && self.ctx.target.is_none() {
            return;
        }
        // A definition built in code reaches here through `EqsLibrary::add` or
        // `EqsScheduler::submit` without `from_ron`'s check. One that check refuses generates
        // nothing, so the query ends empty: a ring or grid past the candidate cap, or a bad
        // radius, never allocates or panics in the tick.
        if self.query.validate().is_err() {
            return;
        }
        let around = |c: EqsContext| self.ctx.pos(c);
        match self.query.generator {
            EqsGenerator::Ring {
                around: c,
                min_m,
                max_m,
                count,
            } => {
                if let Some(p) = around(c) {
                    self.raw = ring_points(p, min_m, max_m, count)
                        .into_iter()
                        .map(|p| (p, None))
                        .collect();
                }
            }
            EqsGenerator::Grid {
                around: c,
                half_m,
                spacing_m,
            } => {
                if let Some(p) = around(c) {
                    let n = (2.0 * half_m / spacing_m).floor() as i32;
                    for iz in 0..=n {
                        for ix in 0..=n {
                            let off = Vec3::new(
                                -half_m + ix as f32 * spacing_m,
                                0.0,
                                -half_m + iz as f32 * spacing_m,
                            );
                            self.raw.push((p.offset(off), None));
                        }
                    }
                }
            }
            EqsGenerator::Cover {
                around: c,
                radius_m,
            } => {
                if let (Some(p), Some(cover)) = (around(c), env.cover) {
                    let mut found = Vec::new();
                    cover.query(p, radius_m, &[], &mut found);
                    self.raw = found
                        .into_iter()
                        .filter(|c| c.occupant.is_none())
                        .take(EQS_MAX_CANDIDATES as usize)
                        .map(|c| (c.point.pos, Some(c.id)))
                        .collect();
                }
            }
        }
    }

    /// A path cost test's value, and the polygons it expanded. A filter's `max` bounds the
    /// search, since a dearer path is dropped anyway.
    fn path_cost(&mut self, env: &EqsEnv<'_>, mode: &EqsMode, pos: WorldPos) -> (f32, u32) {
        let max_cost = match *mode {
            EqsMode::Filter { max, .. } if max.is_finite() => max,
            _ => f32::INFINITY,
        };
        let got = self.paths.run(
            env.mesh,
            env.layer,
            self.ctx.querier,
            pos,
            env.extents,
            env.nav_filter,
            PathCostLimits {
                max_nodes: EQS_PATH_MAX_NODES,
                max_cost,
            },
        );
        (got.cost.unwrap_or(f32::INFINITY), got.expanded as u32)
    }

    fn eval(&self, env: &EqsEnv<'_>, test: &EqsTest, c: &Cand) -> f32 {
        let ctx = &self.ctx;
        match *test {
            EqsTest::Distance { to } => match ctx.pos(to) {
                Some(p) => {
                    let d = c.pos.relative_to(p);
                    Vec3::new(d.x, 0.0, d.z).length()
                }
                None => f32::NAN,
            },
            EqsTest::LineOfSight { from, eye_m } => {
                let Some(p) = ctx.pos(from) else {
                    return f32::NAN;
                };
                let up = Vec3::new(0.0, eye_m, 0.0);
                let (a, b) = (p.offset(up), c.pos.offset(up));
                let d = b.relative_to(a);
                let len = d.length();
                if len < 1e-3 {
                    return 1.0;
                }
                let ray = Ray::new(a, d * (1.0 / len), len);
                let blocked = env
                    .physics
                    .raycast(&ray, env.sight_filter)
                    .is_some_and(|h| h.distance < len - 0.05)
                    || env.sight_blockers.is_some_and(|s| s.blocks(a, b));
                if blocked {
                    0.0
                } else {
                    1.0
                }
            }
            // Run through `path_cost`, which needs the reused search.
            EqsTest::PathCost => f32::NAN,
            EqsTest::InFacingCone { of, half_angle_deg } => {
                let Some(p) = ctx.pos(of) else {
                    return f32::NAN;
                };
                let f = ctx.facing(of);
                let f = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
                let d = c.pos.relative_to(p);
                let d = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
                if f == Vec3::ZERO || d == Vec3::ZERO {
                    return 0.0;
                }
                let cos = euc_math::det::cos(half_angle_deg.to_radians());
                if d.dot(f) >= cos {
                    1.0
                } else {
                    0.0
                }
            }
            EqsTest::CoverFrom { of } => {
                let (Some(p), Some(id), Some(cover)) = (ctx.pos(of), c.cover, env.cover) else {
                    return -1.0;
                };
                cover.point(id).map_or(-1.0, |pt| pt.protection(p))
            }
        }
    }

    /// Spends up to `budget` evaluations. Returns how many it spent, and the result once the
    /// query is done. A path cost test started below the budget may finish above it, by at most
    /// [`EQS_PATH_MAX_NODES`]; the scheduler takes that out of the next tick.
    pub fn step(&mut self, env: &EqsEnv<'_>, budget: u32) -> (u32, Option<EqsResult>) {
        if !self.generated {
            self.generate(env);
        }
        let mut spent = 0;
        while spent < budget && self.stage != Stage::Done {
            match self.stage {
                Stage::Snap { next } => {
                    if next >= self.raw.len() {
                        self.stage = Stage::Test { test: 0, next: 0 };
                        continue;
                    }
                    let (p, cover) = self.raw[next];
                    if let Some((_, snapped)) =
                        env.mesh
                            .nearest_poly(env.layer, p, env.extents, env.nav_filter)
                    {
                        self.cands.push(Cand {
                            pos: if cover.is_some() { p } else { snapped },
                            cover,
                            alive: true,
                            values: Vec::with_capacity(self.query.tests.len()),
                        });
                    }
                    spent += 1;
                    self.stage = Stage::Snap { next: next + 1 };
                }
                Stage::Test { test, next } => {
                    if test >= self.query.tests.len() {
                        self.stage = Stage::Done;
                        continue;
                    }
                    if next >= self.cands.len() {
                        self.stage = Stage::Test {
                            test: test + 1,
                            next: 0,
                        };
                        continue;
                    }
                    if !self.cands[next].alive {
                        self.cands[next].values.push(f32::NAN);
                        self.stage = Stage::Test {
                            test,
                            next: next + 1,
                        };
                        continue;
                    }
                    let query = self.query.clone();
                    let def = &query.tests[test];
                    let (v, nodes) = if def.test == EqsTest::PathCost {
                        self.path_cost(env, &def.mode, self.cands[next].pos)
                    } else {
                        (self.eval(env, &def.test, &self.cands[next]), 0)
                    };
                    let c = &mut self.cands[next];
                    c.values.push(v);
                    if let EqsMode::Filter { min, max } = def.mode
                        && (v.is_nan() || v < min || v > max)
                    {
                        c.alive = false;
                    }
                    spent += 1 + nodes;
                    self.stage = Stage::Test {
                        test,
                        next: next + 1,
                    };
                }
                Stage::Done => {}
            }
        }
        self.evaluations += spent;
        if self.stage == Stage::Done {
            (spent, Some(self.finish()))
        } else {
            (spent, None)
        }
    }

    /// Runs the query to the end in one call.
    pub fn run(query: Arc<EqsQueryDef>, ctx: EqsContexts, env: &EqsEnv<'_>) -> EqsResult {
        let mut run = Self::new(query, ctx);
        loop {
            if let (_, Some(r)) = run.step(env, u32::MAX) {
                return r;
            }
        }
    }

    fn finish(&self) -> EqsResult {
        let alive: Vec<usize> = (0..self.cands.len())
            .filter(|&i| self.cands[i].alive)
            .collect();
        let mut scores = vec![0.0f32; self.cands.len()];
        for (t, def) in self.query.tests.iter().enumerate() {
            let EqsMode::Score { weight } = def.mode else {
                continue;
            };
            let vals: Vec<f32> = alive
                .iter()
                .map(|&i| self.cands[i].values[t])
                .filter(|v| v.is_finite())
                .collect();
            let lo = vals.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            for &i in &alive {
                let v = self.cands[i].values[t];
                let norm = if v.is_nan() {
                    0.0
                } else if !v.is_finite() {
                    if v > 0.0 {
                        1.0
                    } else {
                        0.0
                    }
                } else if hi > lo {
                    (v - lo) / (hi - lo)
                } else {
                    1.0
                };
                scores[i] += if weight >= 0.0 {
                    weight * norm
                } else {
                    -weight * (1.0 - norm)
                };
            }
        }
        let mut order = alive;
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
        let candidates: Vec<EqsCandidate> = order
            .iter()
            .map(|&i| EqsCandidate {
                pos: self.cands[i].pos,
                cover: self.cands[i].cover,
                score: scores[i],
                values: self.cands[i].values.clone(),
            })
            .collect();
        EqsResult {
            best: candidates.first().map(|c| c.pos),
            best_cover: candidates.first().and_then(|c| c.cover),
            score: candidates.first().map_or(0.0, |c| c.score),
            candidates,
            evaluations: self.evaluations,
        }
    }
}

/// Queries by name.
#[derive(Clone, Debug, Default)]
pub struct EqsLibrary {
    queries: BTreeMap<String, Arc<EqsQueryDef>>,
}

impl Resource for EqsLibrary {}

const COVER_FROM_THREAT: &str = include_str!("../examples/eqs/cover_from_threat.eqs.ron");
const FLANK_POINT: &str = include_str!("../examples/eqs/flank_point.eqs.ron");
const RETREAT: &str = include_str!("../examples/eqs/retreat.eqs.ron");

impl EqsLibrary {
    /// The engine's neutral queries: `cover_from_threat`, `flank_point` and `retreat`.
    pub fn builtin() -> Self {
        let mut lib = Self::default();
        for text in [COVER_FROM_THREAT, FLANK_POINT, RETREAT] {
            lib.add(EqsQueryDef::from_ron(text).expect("the built-in queries parse"));
        }
        lib
    }

    /// Adds `query` by its name. A definition [`EqsQueryDef::validate`] refuses is kept, and every
    /// run of it ends empty.
    pub fn add(&mut self, query: EqsQueryDef) {
        self.queries.insert(query.name.clone(), Arc::new(query));
    }

    pub fn get(&self, name: &str) -> Option<Arc<EqsQueryDef>> {
        self.queries.get(name).cloned()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.queries.keys().map(String::as_str)
    }
}

/// Handle of a query in an [`EqsScheduler`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EqsTicket(pub u32);

/// Queries in flight sharing one evaluation budget a tick.
#[derive(Clone, Debug)]
pub struct EqsScheduler {
    /// `ai.eqs_evals_per_tick`.
    pub evals_per_tick: u32,
    runs: BTreeMap<EqsTicket, EqsRun>,
    next: u32,
    /// Evaluations spent in the last [`EqsScheduler::tick`].
    pub spent_last_tick: u32,
    /// Evaluations a path cost test spent past the last tick's budget, taken from the next.
    over: u32,
}

impl Default for EqsScheduler {
    fn default() -> Self {
        Self {
            evals_per_tick: 256,
            runs: BTreeMap::new(),
            next: 0,
            spent_last_tick: 0,
            over: 0,
        }
    }
}

impl Resource for EqsScheduler {}

impl EqsScheduler {
    pub fn from_settings(values: &Resolved) -> Self {
        let mut s = Self::default();
        s.apply_with(|k| values.get(k).cloned());
        s
    }

    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_with(|key| cvars.get::<SettingValue>(key).ok());
    }

    fn apply_with(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        if let Some(n) = get("ai.eqs_evals_per_tick")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.evals_per_tick = n.clamp(1.0, 65_536.0) as u32;
        }
    }

    /// Starts `query`. One [`EqsQueryDef::validate`] refuses generates nothing and ends empty.
    pub fn submit(&mut self, query: Arc<EqsQueryDef>, ctx: EqsContexts) -> EqsTicket {
        self.next += 1;
        let t = EqsTicket(self.next);
        self.runs.insert(t, EqsRun::new(query, ctx));
        t
    }

    pub fn cancel(&mut self, ticket: EqsTicket) {
        self.runs.remove(&ticket);
    }

    pub fn pending(&self) -> usize {
        self.runs.len()
    }

    /// Spends up to the budget on the queries in flight, oldest first, at most [`EQS_SLICE`]
    /// evaluations a turn so one big query cannot starve the rest. A path cost test may end a
    /// tick over the budget by up to [`EQS_PATH_MAX_NODES`]; the next tick spends that much
    /// less, so the spend never runs ahead of the budget over time. Returns the queries that
    /// finished.
    pub fn tick(&mut self, env: &EqsEnv<'_>) -> Vec<(EqsTicket, EqsResult)> {
        let budget = self.evals_per_tick;
        let mut left = budget.saturating_sub(self.over);
        self.over -= budget - left;
        let mut spent_total = 0;
        let mut done = Vec::new();
        while left > 0 && !self.runs.is_empty() {
            let mut progressed = false;
            let tickets: Vec<EqsTicket> = self.runs.keys().copied().collect();
            for t in tickets {
                if left == 0 {
                    break;
                }
                let Some(run) = self.runs.get_mut(&t) else {
                    continue;
                };
                let (spent, result) = run.step(env, left.min(EQS_SLICE));
                spent_total += spent;
                self.over += spent.saturating_sub(left);
                left = left.saturating_sub(spent);
                progressed |= spent > 0;
                if let Some(r) = result {
                    self.runs.remove(&t);
                    done.push((t, r));
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        self.spent_last_tick = spent_total;
        done
    }
}
