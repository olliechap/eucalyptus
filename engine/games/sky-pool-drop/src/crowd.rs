//! The deck's crowd: Lachie and two mates in the day rounds, about twenty-four at the night
//! run's party. They walk a `mer_nav` navmesh baked from the deck, turn to the pool when Troy
//! jumps and score a water landing with `mer_behavior` response curves.

use std::sync::Arc;

use mer_behavior::{CrowdScore, ResponseCurve};
use mer_math::{Rng, StreamId, Vec3, WorldPos};
use mer_nav::{
    bake_tile, AgentProfile, NavBuildConfig, NavError, NavGeometry, NavLayer, NavMesh, NavTileKey,
    QueryFilter,
};

use crate::round::Round;
use crate::scene::{pos, SceneFile, Surface};
use crate::score::ScoreCard;
use crate::tuning::Tuning;

/// Where people gather, by scene marker.
pub const GATHER_MARKERS: [&str; 3] = ["crowd.unit", "crowd.bar", "crowd.pool_edge"];
const LAYER: NavLayer = NavLayer(0);
const EXTENTS: Vec3 = Vec3::new(1.5, 2.0, 1.5);

/// Bakes the deck's navmesh from the scene: every deck, unit and pool piece except the basin
/// and the water, in one tile.
pub fn bake_deck(scene: &SceneFile) -> Result<NavMesh, NavError> {
    let origin = pos([22.0, 124.0, -10.0]);
    let mut geom = NavGeometry::default();
    for piece in &scene.pieces {
        let on_deck = piece.has_tag("deck") || piece.has_tag("unit") || piece.has_tag("pool");
        if !on_deck || piece.has_tag("basin") || piece.surface == Surface::Water {
            continue;
        }
        if let Some((min, max)) = piece.box_bounds() {
            geom.add_box(min.relative_to(origin), max.relative_to(origin));
        }
    }
    let config = NavBuildConfig {
        voxel_size_m: 0.25,
        ..NavBuildConfig::default()
    };
    let tile = bake_tile(
        &geom,
        origin,
        NavTileKey {
            x: 0,
            z: 0,
            layer: LAYER,
        },
        &AgentProfile::default(),
        &config,
    )?;
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile))?;
    Ok(mesh)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    /// Standing about.
    Idle,
    /// Walking to a new spot.
    Walking,
    /// Troy has jumped: facing the pool.
    Watching,
    /// After a water landing.
    Cheering,
}

/// One judge's taste: how a score (0 to 1) maps to their card.
#[derive(Clone, Debug, PartialEq)]
pub struct Judge {
    pub curve: ResponseCurve,
    pub score: CrowdScore,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub name: String,
    pub position: WorldPos,
    pub facing_yaw: f32,
    pub mood: Mood,
    pub judge: Option<Judge>,
    /// The card held up after the last landing.
    pub card: Option<i32>,
    path: Vec<WorldPos>,
    wait_s: f32,
}

/// The crowd on the deck.
pub struct Crowd {
    mesh: Arc<NavMesh>,
    pub people: Vec<Person>,
    rng: Rng,
    gather: Vec<WorldPos>,
    pool_centre: WorldPos,
    pub night: bool,
}

fn yaw_to(from: WorldPos, to: WorldPos) -> f32 {
    let d = to.relative_to(from);
    (-d.x).atan2(-d.z)
}

fn judges() -> [(&'static str, ResponseCurve); 3] {
    [
        (
            "Lachie",
            ResponseCurve::Piecewise(vec![(0.0, 0.1), (0.5, 0.65), (1.0, 1.0)]),
        ),
        ("Mate one", ResponseCurve::Linear { m: 1.0, b: 0.0 }),
        ("Mate two", ResponseCurve::Exponential { k: 1.6 }),
    ]
}

impl Crowd {
    pub fn new(mesh: Arc<NavMesh>, scene: &SceneFile, seed: u64) -> Self {
        let gather = GATHER_MARKERS
            .iter()
            .filter_map(|m| scene.marker(m).ok().map(|m| pos(m.pos)))
            .collect();
        let pool_centre = scene
            .marker("pool.centre")
            .map_or(pos([32.0, 127.7, 0.0]), |m| pos(m.pos));
        Self {
            mesh,
            people: Vec::new(),
            rng: Rng::stream(seed, StreamId::from_name("spd.crowd")),
            gather,
            pool_centre,
            night: false,
        }
    }

    pub fn mesh(&self) -> &NavMesh {
        &self.mesh
    }

    fn spot_near(&mut self, center: WorldPos, radius: f32) -> Option<WorldPos> {
        self.mesh
            .random_point(
                LAYER,
                center,
                radius,
                &QueryFilter::default(),
                &mut self.rng,
            )
            .map(|(_, p)| p)
    }

    /// Fills the deck for `round`: three judges by the unit, plus the party at night.
    pub fn populate(&mut self, round: Round, tuning: &Tuning) {
        self.night = round.is_night();
        self.people.clear();
        let count = if self.night {
            tuning.crowd.night_people.max(3)
        } else {
            tuning.crowd.day_people.max(3)
        } as usize;
        let unit = self.gather.first().copied().unwrap_or(self.pool_centre);
        let judges = judges();
        for i in 0..count {
            let center = if i < 3 {
                unit
            } else {
                let k = self.rng.range_u32(0..self.gather.len().max(1) as u32) as usize;
                self.gather.get(k).copied().unwrap_or(unit)
            };
            let radius = if i < 3 { 1.5 } else { 3.0 };
            let at = self.spot_near(center, radius).unwrap_or(center);
            let (name, judge) = match judges.get(i) {
                Some((name, curve)) => (
                    (*name).to_string(),
                    Some(Judge {
                        curve: curve.clone(),
                        score: CrowdScore::new(),
                    }),
                ),
                None => (format!("Guest {}", i - 2), None),
            };
            let wait_s = self.rng.f32() * tuning.crowd.idle_s;
            self.people.push(Person {
                name,
                position: at,
                facing_yaw: yaw_to(at, self.pool_centre),
                mood: Mood::Idle,
                judge,
                card: None,
                path: Vec::new(),
                wait_s,
            });
        }
    }

    /// Moves everyone one tick. At night the guests wander between the gather spots.
    pub fn tick(&mut self, dt: f32, tuning: &Tuning) {
        for i in 0..self.people.len() {
            let mood = self.people[i].mood;
            match mood {
                Mood::Watching | Mood::Cheering => {
                    let p = &mut self.people[i];
                    p.facing_yaw = yaw_to(p.position, self.pool_centre);
                }
                Mood::Idle => {
                    let p = &mut self.people[i];
                    p.wait_s -= dt;
                    if p.wait_s > 0.0 || !self.night || p.judge.is_some() {
                        continue;
                    }
                    let k = self.rng.range_u32(0..self.gather.len().max(1) as u32) as usize;
                    let Some(center) = self.gather.get(k).copied() else {
                        continue;
                    };
                    let from = self.people[i].position;
                    let Some(goal) = self.spot_near(center, 3.0) else {
                        continue;
                    };
                    let path = self
                        .mesh
                        .find_path(LAYER, from, goal, EXTENTS, &QueryFilter::default())
                        .map(|c| c.waypoints().to_vec())
                        .unwrap_or_default();
                    let p = &mut self.people[i];
                    if path.is_empty() {
                        p.wait_s = tuning.crowd.idle_s;
                    } else {
                        p.path = path;
                        p.mood = Mood::Walking;
                    }
                }
                Mood::Walking => {
                    let p = &mut self.people[i];
                    let mut step = tuning.crowd.walk_m_s * dt;
                    while step > 0.0 {
                        let Some(next) = p.path.first().copied() else {
                            break;
                        };
                        let d = next.relative_to(p.position);
                        let flat = Vec3::new(d.x, 0.0, d.z);
                        let len = flat.length();
                        if len <= step {
                            p.position =
                                WorldPos(mer_math::DVec3::new(next.0.x, next.0.y, next.0.z));
                            p.path.remove(0);
                            step -= len;
                        } else {
                            p.position = p.position.offset(flat * (step / len));
                            p.facing_yaw = yaw_to(p.position, next);
                            step = 0.0;
                        }
                    }
                    if p.path.is_empty() {
                        p.mood = Mood::Idle;
                        p.wait_s = tuning.crowd.idle_s * (0.5 + self.rng.f32());
                    }
                }
            }
        }
    }

    /// Troy has jumped: everyone stops and faces the pool.
    pub fn watch(&mut self) {
        for p in &mut self.people {
            p.mood = Mood::Watching;
            p.path.clear();
            p.facing_yaw = yaw_to(p.position, self.pool_centre);
        }
    }

    /// A water landing: the judges hold up their cards (0 to 10) and everyone cheers.
    pub fn judge(&mut self, card: &ScoreCard) -> Vec<(String, i32)> {
        let value = (card.shown() / 10.0).clamp(0.0, 1.0);
        let mut cards = Vec::new();
        for p in &mut self.people {
            p.mood = Mood::Cheering;
            if let Some(j) = &mut p.judge {
                let c = j.score.judge(&j.curve, value, 10);
                p.card = Some(c);
                cards.push((p.name.clone(), c));
            }
        }
        cards
    }

    /// Back to standing about, cards down.
    pub fn relax(&mut self) {
        for p in &mut self.people {
            p.mood = Mood::Idle;
            p.card = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::SKELETON_ROW;
    use crate::score::score_landing;

    fn crowd() -> Crowd {
        let scene = SceneFile::from_ron(SKELETON_ROW).unwrap();
        let mesh = bake_deck(&scene).unwrap();
        Crowd::new(Arc::new(mesh), &scene, 9)
    }

    #[test]
    fn the_deck_bakes_and_the_crowd_stays_on_it() {
        let t = Tuning::default();
        let mut c = crowd();
        c.populate(Round::TierOne, &t);
        assert_eq!(c.people.len(), 3);
        c.populate(Round::NightRun, &t);
        assert_eq!(c.people.len(), 24);
        let start: Vec<WorldPos> = c.people.iter().map(|p| p.position).collect();
        for _ in 0..60 * 30 {
            c.tick(1.0 / 60.0, &t);
        }
        let moved = c
            .people
            .iter()
            .zip(&start)
            .filter(|(p, s)| p.position.distance(**s) > 0.5)
            .count();
        assert!(moved >= 10, "only {moved} guests moved");
        for p in &c.people {
            let (x, y, z) = (p.position.0.x, p.position.0.y, p.position.0.z);
            assert!(
                (21.9..=44.1).contains(&x) && (-10.1..=10.1).contains(&z),
                "{p:?}"
            );
            assert!((127.9..=128.2).contains(&y), "{p:?}");
            let in_pool = (26.0..38.0).contains(&x) && (-2.5..2.5).contains(&z);
            assert!(!in_pool, "{} is in the pool", p.name);
        }
    }

    #[test]
    fn judges_score_a_landing_with_their_curves() {
        let t = Tuning::default();
        let mut c = crowd();
        c.populate(Round::TierTwo, &t);
        c.watch();
        assert!(c.people.iter().all(|p| p.mood == Mood::Watching));
        let scene = SceneFile::from_ron(SKELETON_ROW).unwrap();
        let pool = crate::score::PoolLine::from_piece(scene.piece("pool.water").unwrap()).unwrap();
        let card = score_landing(pos([32.0, 127.7, 1.25]), Vec3::ZERO, 0.0, &pool, &t.score);
        assert_eq!(card.score, 8.0);
        let cards = c.judge(&card);
        let by = |n: &str| cards.iter().find(|(name, _)| name == n).unwrap().1;
        assert_eq!(cards.len(), 3);
        assert_eq!(by("Mate one"), 8);
        assert!(by("Lachie") >= by("Mate one"));
        assert!(by("Mate two") < by("Mate one"));
    }
}
