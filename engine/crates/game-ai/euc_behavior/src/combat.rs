//! Squads, attack tokens and the combat models (BEH-07).
//!
//! The squad coordinator runs before brains decide. It gives each member a role, spreads the
//! members over the targets they know so they do not all pile on one, and hands out attack
//! tokens: at most `attack_tokens` brains (by difficulty) may shoot at one target at once, the
//! rest suppress or hold. Reaction time and aim error come from the difficulty tier and are
//! seeded per brain, so the same seed fights the same way. Difficulty changes only how fast and
//! how well a brain reacts and aims, never the rules it plays by.

use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_math::{Rng, Vec3, WorldPos};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

use crate::{Awareness, BbDyn, Blackboard, Brain, BrainClock, BrainLibrary, PerceptionMemory};

/// The squad coordinator's system.
pub const SQUADS: &str = "ai.squads";

/// How hard the opposition plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Hard,
}

/// What a difficulty changes: how many brains shoot at once, how fast they react, how well they
/// aim and how much recoil they pull against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DifficultyTier {
    /// Brains that may shoot at one target at once.
    pub attack_tokens: u32,
    /// From first seeing a target to the first shot.
    pub reaction_mean_ms: f32,
    /// One standard deviation either side of the mean.
    pub reaction_spread_ms: f32,
    /// The aim error cone when a brain first lines up.
    pub aim_cone_deg: f32,
    /// The cone shrinks to `aim_floor_deg` over this long on target.
    pub aim_settle_s: f32,
    pub aim_floor_deg: f32,
    /// Extra error per radian a second the target crosses the brain's view.
    pub aim_motion_deg: f32,
    /// How much of the weapon's recoil the brain pulls against, 0 to 1.
    pub recoil_comp: f32,
}

impl DifficultyTier {
    pub const EASY: Self = Self {
        attack_tokens: 1,
        reaction_mean_ms: 400.0,
        reaction_spread_ms: 80.0,
        aim_cone_deg: 5.0,
        aim_settle_s: 2.0,
        aim_floor_deg: 0.8,
        aim_motion_deg: 6.0,
        recoil_comp: 0.3,
    };
    /// The spec's Normal: 280 ms ± 60 ms to the first shot, a 3° cone settling over 1.5 s.
    pub const NORMAL: Self = Self {
        attack_tokens: 2,
        reaction_mean_ms: 280.0,
        reaction_spread_ms: 60.0,
        aim_cone_deg: 3.0,
        aim_settle_s: 1.5,
        aim_floor_deg: 0.5,
        aim_motion_deg: 4.0,
        recoil_comp: 0.6,
    };
    pub const HARD: Self = Self {
        attack_tokens: 4,
        reaction_mean_ms: 200.0,
        reaction_spread_ms: 40.0,
        aim_cone_deg: 2.0,
        aim_settle_s: 1.0,
        aim_floor_deg: 0.3,
        aim_motion_deg: 2.5,
        recoil_comp: 0.85,
    };

    /// A reaction time in ticks, from a bell curve around the mean (the sum of three uniform
    /// draws), never negative.
    pub fn reaction_ticks(&self, tick_hz: f32, rng: &mut Rng) -> u32 {
        let z = (rng.f32() + rng.f32() + rng.f32() - 1.5) * 2.0;
        let ms = (self.reaction_mean_ms + self.reaction_spread_ms * z).max(0.0);
        (ms * tick_hz / 1000.0).round() as u32
    }

    /// The aim error cone in degrees after `on_target_s` lined up on a target crossing the view
    /// at `angular_rad_s`.
    pub fn aim_error_deg(&self, on_target_s: f32, angular_rad_s: f32) -> f32 {
        let settle = if self.aim_settle_s > 0.0 {
            (1.0 - on_target_s / self.aim_settle_s).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cone = self.aim_floor_deg + (self.aim_cone_deg - self.aim_floor_deg).max(0.0) * settle;
        cone + self.aim_motion_deg * angular_rad_s.abs()
    }
}

/// The combat tuning: the difficulty in play and each tier's values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatTuning {
    pub difficulty: Difficulty,
    pub tiers: [DifficultyTier; 3],
    /// How long a brain keeps an attack token while others wait for one.
    pub token_hold_s: f32,
    pub tick_hz: f32,
}

impl Default for CombatTuning {
    fn default() -> Self {
        Self {
            difficulty: Difficulty::Normal,
            tiers: [
                DifficultyTier::EASY,
                DifficultyTier::NORMAL,
                DifficultyTier::HARD,
            ],
            token_hold_s: 4.0,
            tick_hz: 60.0,
        }
    }
}

impl Resource for CombatTuning {}

impl CombatTuning {
    pub fn tier(&self) -> &DifficultyTier {
        &self.tiers[self.difficulty as usize]
    }

    pub fn from_settings(values: &Resolved) -> Self {
        let mut t = Self::default();
        t.apply_with(|k| values.get(k).cloned());
        t
    }

    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_with(|key| cvars.get::<SettingValue>(key).ok());
    }

    fn apply_with(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        for (key, d) in [
            ("ai.attack_tokens.normal", Difficulty::Normal),
            ("ai.attack_tokens.hard", Difficulty::Hard),
        ] {
            if let Some(n) = get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite()) {
                self.tiers[d as usize].attack_tokens = n.clamp(0.0, 16.0) as u32;
            }
        }
    }
}

/// Turns `at`, seen from `from`, by a seeded angle inside a cone of `cone_deg`.
pub fn aim_with_error(from: WorldPos, at: WorldPos, cone_deg: f32, rng: &mut Rng) -> WorldPos {
    let d = at.relative_to(from);
    let range = d.length();
    let (u, v) = (rng.f32(), rng.f32());
    if range < 1e-3 || cone_deg <= 0.0 {
        return at;
    }
    let dir = d * (1.0 / range);
    let side = dir.cross(Vec3::new(0.0, 1.0, 0.0)).normalize_or_zero();
    let side = if side == Vec3::ZERO {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        side
    };
    let up = side.cross(dir);
    let angle = std::f32::consts::TAU * u;
    // Uniform over the cone's disc.
    let off = euc_math::det::tan(cone_deg.to_radians() * v.sqrt()) * range;
    let lateral = side * (off * euc_math::det::cos(angle)) + up * (off * euc_math::det::sin(angle));
    at.offset(lateral)
}

/// What a squad member does in the squad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SquadRole {
    #[default]
    Leader,
    Rifleman,
    Flanker,
    Suppressor,
}

/// A squad: an entity with a member list, and optionally a [`Blackboard`] its members read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Squad {
    pub members: Vec<Entity>,
}

impl Component for Squad {}

/// What the coordinator decided for one member this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SquadMember {
    pub squad: Option<Entity>,
    pub role: SquadRole,
    pub target: Option<Entity>,
    pub target_visible: bool,
    pub token: bool,
}

impl Component for SquadMember {}

/// Who holds a token on each target, and since when.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttackTokens {
    holders: BTreeMap<u64, Vec<(Entity, u64)>>,
    /// The last tick each brain held a token, so the longest waiting goes next.
    last_held: BTreeMap<u64, u64>,
}

impl Resource for AttackTokens {}

impl AttackTokens {
    /// The brains holding a token on `target`.
    pub fn holders(&self, target: Entity) -> Vec<Entity> {
        self.holders
            .get(&target.to_bits())
            .map(|h| h.iter().map(|(e, _)| *e).collect())
            .unwrap_or_default()
    }
}

/// Blackboard keys the coordinator writes when a brain's layout declares them.
pub const KEY_TOKEN: &str = "attack_token";
pub const KEY_ROLE: &str = "squad_role";
pub const KEY_TARGET: &str = "squad_target";
pub const KEY_TARGET_POS: &str = "squad_target_pos";
/// On the squad's own blackboard: how many members hold a token.
pub const KEY_SHOOTERS: &str = "shooters";

fn role_of(index: usize) -> SquadRole {
    match index {
        0 => SquadRole::Leader,
        i => [
            SquadRole::Rifleman,
            SquadRole::Flanker,
            SquadRole::Suppressor,
        ][(i - 1) % 3],
    }
}

struct Want {
    member: Entity,
    squad: Entity,
    role: SquadRole,
    target: Option<(Entity, WorldPos, bool)>,
}

/// Runs every squad before brains decide: roles, targets and attack tokens. Members are written
/// a [`SquadMember`] and, where their blackboard declares them, the `attack_token`,
/// `squad_role`, `squad_target` and `squad_target_pos` keys.
pub fn coordinate_squads(world: &mut World) {
    let tick = world.resource::<BrainClock>().map_or(0, |c| c.tick);
    let tuning = world
        .resource::<CombatTuning>()
        .copied()
        .unwrap_or_default();
    let limit = tuning.tier().attack_tokens as usize;
    let hold = (tuning.token_hold_s * tuning.tick_hz).max(1.0) as u64;
    let mut squads: Vec<(Entity, Squad)> = world
        .query::<Entity>()
        .iter(world)
        .filter_map(|e| world.get::<Squad>(e).map(|s| (e, s.clone())))
        .collect();
    squads.sort_by_key(|(e, _)| e.to_bits());
    // Roles and targets: each member takes the known target the fewest squad mates have.
    let mut wants: Vec<Want> = Vec::new();
    for (squad, s) in &squads {
        let mut taken: BTreeMap<u64, u32> = BTreeMap::new();
        let alive = s
            .members
            .iter()
            .copied()
            .filter(|m| world.get::<Brain>(*m).is_some());
        for (i, member) in alive.enumerate() {
            let target = world.get::<PerceptionMemory>(member).and_then(|m| {
                m.known_targets()
                    .filter(|r| r.awareness >= Awareness::Combat)
                    .min_by(|a, b| {
                        let ta = taken.get(&a.target.to_bits()).copied().unwrap_or(0);
                        let tb = taken.get(&b.target.to_bits()).copied().unwrap_or(0);
                        ta.cmp(&tb)
                            .then(b.visible.cmp(&a.visible))
                            .then(b.confidence.total_cmp(&a.confidence))
                            .then(a.target.to_bits().cmp(&b.target.to_bits()))
                    })
                    .map(|r| (r.target, r.last_pos, r.visible))
            });
            if let Some((t, ..)) = target {
                *taken.entry(t.to_bits()).or_default() += 1;
            }
            wants.push(Want {
                member,
                squad: *squad,
                role: role_of(i),
                target,
            });
        }
    }
    // Tokens per target: keep holders that still see it unless they have held long enough while
    // others wait, then fill free slots by role and entity order.
    let mut tokens = world
        .resource::<AttackTokens>()
        .cloned()
        .unwrap_or_default();
    let mut by_target: BTreeMap<u64, Vec<&Want>> = BTreeMap::new();
    for w in &wants {
        if let Some((t, _, true)) = w.target {
            by_target.entry(t.to_bits()).or_default().push(w);
        }
    }
    let mut next = AttackTokens::default();
    for (target, mut askers) in by_target {
        askers.sort_by_key(|w| (w.role, w.member.to_bits()));
        let old = tokens.holders.remove(&target).unwrap_or_default();
        let old_holders: Vec<Entity> = old.iter().map(|(e, _)| *e).collect();
        let waiting = askers
            .iter()
            .filter(|w| !old.iter().any(|(e, _)| *e == w.member))
            .count();
        let mut kept: Vec<(Entity, u64)> = old
            .into_iter()
            .filter(|(e, since)| {
                askers.iter().any(|w| w.member == *e) && (waiting == 0 || tick < since + hold)
            })
            .collect();
        kept.truncate(limit);
        // Those waiting longest first, then any whose hold ran out, if slots are left.
        let was_holder = |w: &&Want| old_holders.contains(&w.member);
        let mut waiting_list: Vec<&Want> =
            askers.iter().copied().filter(|w| !was_holder(w)).collect();
        waiting_list.sort_by_key(|w| {
            (
                tokens.last_held.get(&w.member.to_bits()).copied(),
                w.role,
                w.member.to_bits(),
            )
        });
        let fill = waiting_list
            .into_iter()
            .chain(askers.iter().copied().filter(|w| was_holder(w)));
        for w in fill {
            if kept.len() >= limit {
                break;
            }
            if !kept.iter().any(|(e, _)| *e == w.member) {
                kept.push((w.member, tick));
            }
        }
        for (e, _) in &kept {
            tokens.last_held.insert(e.to_bits(), tick);
        }
        next.holders.insert(target, kept);
    }
    next.last_held = std::mem::take(&mut tokens.last_held);
    let library = world.resource::<BrainLibrary>().cloned();
    let mut shooters: BTreeMap<u64, i32> = BTreeMap::new();
    for w in &wants {
        let token = w.target.is_some_and(|(t, ..)| {
            next.holders
                .get(&t.to_bits())
                .is_some_and(|h| h.iter().any(|(e, _)| *e == w.member))
        });
        if token {
            *shooters.entry(w.squad.to_bits()).or_default() += 1;
        }
        let _ = world.insert(
            w.member,
            SquadMember {
                squad: Some(w.squad),
                role: w.role,
                target: w.target.map(|(t, ..)| t),
                target_visible: w.target.is_some_and(|(.., v)| v),
                token,
            },
        );
        let Some(layout) = world
            .get::<Brain>(w.member)
            .and_then(|b| library.as_ref()?.get(b.asset).map(|a| a.layout.clone()))
        else {
            continue;
        };
        let mut bb = match world.get::<Blackboard>(w.member) {
            Some(b) if b.layout() == &layout => b.clone(),
            _ => Blackboard::new(layout.clone()),
        };
        let values = [
            (KEY_TOKEN, BbDyn::Bool(token)),
            (KEY_ROLE, BbDyn::I32(w.role as i32)),
            (KEY_TARGET, BbDyn::Entity(w.target.map(|(t, ..)| t))),
        ];
        for (name, v) in values {
            if let Some(k) = layout.index(name) {
                let _ = bb.set_dyn(k, v);
            }
        }
        if let (Some(k), Some((_, pos, _))) = (layout.index(KEY_TARGET_POS), w.target) {
            let _ = bb.set_dyn(k, BbDyn::Pos(pos));
        }
        let _ = world.insert(w.member, bb);
    }
    for (squad, _) in &squads {
        let Some(bb) = world.get_mut::<Blackboard>(*squad) else {
            continue;
        };
        if let Some(k) = bb.layout().index(KEY_SHOOTERS) {
            let n = shooters.get(&squad.to_bits()).copied().unwrap_or(0);
            let _ = bb.set_dyn(k, BbDyn::I32(n));
        }
    }
    world.insert_resource(next);
}
