//! Character-controller primitives: a pure capsule move-and-slide over a [`SceneQuery`].
//!
//! The position passed in and out is the bottom of the capsule (the feet). Up is +Y. The
//! function holds no state, so netcode can re-run it with the same inputs and get the same bits.

use euc_ecs::{Component, Entity};
use euc_math::{Vec3, WorldPos};
use rapier3d::math::{Pose, Vector};
use rapier3d::parry::shape::Capsule;
use serde::{Deserialize, Serialize};

use crate::convert::{m3, v3};
use crate::query::{PushSource, QueryFilter, SceneQuery, SweepHit, SweepOptions};
use crate::types::{BodyHandle, ColliderHandle, PhysicsMaterialId};

/// An upright capsule. `skin` is the gap kept between the capsule and every surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterShape {
    pub radius: f32,
    /// Half the length of the straight part.
    pub half_height: f32,
    pub skin: f32,
}

impl CharacterShape {
    /// Total height from feet to the top of the head.
    pub fn height(&self) -> f32 {
        2.0 * (self.half_height + self.radius)
    }

    /// Height of the capsule centre above the feet.
    pub fn center_height(&self) -> f32 {
        self.half_height + self.radius
    }

    fn valid(&self) -> bool {
        self.radius.is_finite()
            && self.radius > 0.0
            && self.half_height.is_finite()
            && self.half_height >= 0.0
            && self.skin.is_finite()
            && self.skin >= 0.0
    }
}

impl Default for CharacterShape {
    fn default() -> Self {
        Self {
            radius: 0.35,
            half_height: 0.55,
            skin: 0.02,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveSettings {
    /// Steepest walkable slope.
    pub max_slope_rad: f32,
    /// Highest step climbed without jumping. 0 turns step-up off (use it in the air).
    pub step_height: f32,
    /// How far the character is pulled down onto ground below it. 0 turns snapping off.
    pub snap_down: f32,
    /// Collide-and-slide passes.
    pub max_iterations: u8,
}

impl Default for MoveSettings {
    fn default() -> Self {
        Self {
            max_slope_rad: 50f32.to_radians(),
            step_height: 0.45,
            snap_down: 0.3,
            max_iterations: 4,
        }
    }
}

/// The surface under the character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundInfo {
    pub normal: Vec3,
    pub position: WorldPos,
    /// Gap between the capsule and the ground, skin included.
    pub distance: f32,
    pub body: BodyHandle,
    pub collider: ColliderHandle,
    pub entity: Option<Entity>,
    pub material: PhysicsMaterialId,
    pub user_tag: u32,
}

/// Up to four hits from one move, in the order they happened.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveHits {
    items: [Option<SweepHit>; 4],
}

impl MoveHits {
    fn push(&mut self, hit: SweepHit) {
        if let Some(slot) = self.items.iter_mut().find(|s| s.is_none()) {
            *slot = Some(hit);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &SweepHit> {
        self.items.iter().flatten()
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.items[0].is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveResult {
    /// The new foot position.
    pub position: WorldPos,
    /// How far the feet actually moved.
    pub displacement: Vec3,
    /// The part of [`Self::displacement`] that pushed the capsule out of another character's
    /// collider ([`crate::ColliderDesc::character`]) it overlapped at the start, before the
    /// sweep: that character moved into this one. Not this character's own motion (ACHT-11).
    pub character_push: Vec3,
    /// The part that pushed it out of a kinematic body that is not a character (a door, a
    /// platform the server moves). A push out of a static or dynamic body is in neither: it is
    /// the character's own move, as when it stands up into a low ceiling or shoves a prop.
    pub mover_push: Vec3,
    /// Walkable ground under the feet after the move.
    pub grounded: Option<GroundInfo>,
    /// The surface hit hardest by the move was too steep to walk on.
    pub hit_steep: bool,
    /// The move climbed a step.
    pub stepped_up: bool,
    pub hits: MoveHits,
}

/// A character's shape and move settings, for ECS users of [`move_and_slide`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct KinematicCharacter {
    pub shape: CharacterShape,
    pub settings: MoveSettings,
}

impl Component for KinematicCharacter {}

const UP: Vector = Vector::Y;
const GROUND_PROBE: f32 = 0.05;

struct Ctx<'a> {
    query: &'a SceneQuery,
    capsule: Capsule,
    skin: f32,
    cos_max_slope: f32,
    filter: QueryFilter,
}

/// How far `depenetrate` pushed the capsule out of characters and out of movers.
#[derive(Default)]
struct Pushes {
    character: Vector,
    mover: Vector,
}

/// A ground probe: the surface below and the gap between it and the capsule.
struct Ground {
    hit: SweepHit,
    gap: f32,
    walkable: bool,
}

impl Ctx<'_> {
    /// Pure geometric sweep. The skin is kept by backing off from the hit, not by the cast,
    /// because casts that start inside a target distance are not reliable.
    fn cast(&self, center: Vector, dir: Vector, dist: f32) -> Option<SweepHit> {
        self.query.sweep_local(
            &self.capsule,
            &Pose::from_translation(center),
            dir,
            dist,
            &self.filter,
            SweepOptions {
                skin: 0.0,
                stop_at_penetration: false,
            },
        )
    }

    /// How far along `dir` to stop short of a hit so the gap along the normal is about `skin`.
    fn backoff(&self, dir: Vector, n: Vector) -> f32 {
        self.skin / (-dir.dot(n)).max(0.25)
    }

    fn walkable(&self, n: Vector) -> bool {
        n.dot(UP) >= self.cos_max_slope
    }

    /// Pushes the capsule out until every solid is at least `skin` away. Contacts use a
    /// capsule shrunk by the skin, so a capsule exactly touching a surface still gets a clean
    /// normal. At most `radius + 2 * skin` per call, so a deep overlap clears over a few ticks
    /// instead of teleporting through a wall.
    ///
    /// Each push is along one contact's normal, so it is credited to that contact's source.
    fn depenetrate(&self, mut center: Vector) -> (Vector, Pushes) {
        let mut pushes = Pushes::default();
        let inner = Capsule::new_y(
            self.capsule.half_height(),
            (self.capsule.radius - self.skin).max(self.capsule.radius * 0.5),
        );
        let shrink = self.capsule.radius - inner.radius;
        let want = shrink + self.skin;
        let mut budget = self.capsule.radius + 2.0 * self.skin;
        for _ in 0..4 {
            let contacts = self.query.contacts_local(
                &inner,
                &Pose::from_translation(center),
                want,
                &self.filter,
            );
            let Some((dist, n, _, source)) = contacts.into_iter().find(|c| c.0 < want - 1e-4)
            else {
                break;
            };
            let push = (want - dist).min(budget);
            if push <= 0.0 {
                break;
            }
            center += n * push;
            budget -= push;
            match source {
                PushSource::Character => pushes.character += n * push,
                PushSource::Mover => pushes.mover += n * push,
                PushSource::Static => {}
            }
        }
        (center, pushes)
    }

    /// Casts down from one skin above the capsule, so a capsule already inside the skin (or
    /// touching) still finds its ground with a clean normal.
    fn ground(&self, center: Vector, reach: f32) -> Option<Ground> {
        let hit = self.cast(center + UP * self.skin, -UP, self.skin + reach)?;
        let n = v3(hit.normal);
        Some(Ground {
            gap: hit.distance - self.skin,
            walkable: self.walkable(n),
            hit,
        })
    }

    /// Up, across, down. Returns the new centre when the character ends on walkable ground
    /// higher than it started.
    fn step_up(&self, center: Vector, across: Vector, step: f32) -> Option<Vector> {
        let len = across.length();
        if len < 1e-5 || step <= 0.0 {
            return None;
        }
        let dir = across / len;
        let up = self
            .cast(center, UP, step + self.skin)
            .map_or(step, |h| (h.distance - self.skin).min(step));
        if up < 0.01 {
            return None;
        }
        let raised = center + UP * up;
        let forward = match self.cast(raised, dir, len + self.skin) {
            Some(h) => (h.distance - self.backoff(dir, v3(h.normal))).min(len),
            None => len,
        };
        if forward < 1e-3 {
            return None;
        }
        let moved = raised + dir * forward;
        let ground = self.ground(moved, up + self.skin)?;
        if !ground.walkable {
            return None;
        }
        let landed = moved - UP * (ground.gap - self.skin);
        // A real step: the feet end higher than they started.
        if (landed - center).dot(UP) < 1e-3 {
            return None;
        }
        Some(landed)
    }
}

fn clip(rem: Vector, n: Vector, walkable: bool) -> Vector {
    if walkable {
        return rem - n * rem.dot(n).min(0.0);
    }
    let vy = rem.dot(UP);
    let mut horizontal = rem - UP * vy;
    let nh = (n - UP * n.dot(UP)).normalize_or_zero();
    if nh != Vector::ZERO {
        horizontal -= nh * horizontal.dot(nh).min(0.0);
    }
    let mut vertical = UP * vy;
    if vy * n.dot(UP) < 0.0 {
        // Falling onto a steep slope slides down it; jumping into a ceiling stops rising.
        let along = vertical - n * vertical.dot(n);
        let along_up = along.dot(UP);
        horizontal += along - UP * along_up;
        vertical = UP
            * if vy < 0.0 {
                along_up.min(0.0)
            } else {
                along_up
            };
    }
    horizontal + vertical
}

/// Moves a capsule by `desired`, sliding along what it hits, stepping up low ledges, refusing
/// slopes steeper than the limit and snapping down onto ground. Pure: reads only `query`.
pub fn move_and_slide(
    query: &SceneQuery,
    shape: &CharacterShape,
    from: WorldPos,
    desired: Vec3,
    settings: &MoveSettings,
    filter: &QueryFilter,
) -> MoveResult {
    let no_move = MoveResult {
        position: from,
        displacement: Vec3::ZERO,
        character_push: Vec3::ZERO,
        mover_push: Vec3::ZERO,
        grounded: None,
        hit_steep: false,
        stepped_up: false,
        hits: MoveHits::default(),
    };
    let start = query.local(from);
    let desired = v3(desired);
    if !shape.valid() || !start.is_finite() || !desired.is_finite() {
        return no_move;
    }
    let mut filter = *filter;
    filter.sensors = false;
    filter.solids = true;
    let ctx = Ctx {
        query,
        capsule: Capsule::new_y(shape.half_height, shape.radius),
        skin: shape.skin.max(1e-4),
        cos_max_slope: settings
            .max_slope_rad
            .clamp(0.0, std::f32::consts::FRAC_PI_2)
            .cos(),
        filter,
    };
    let lift = UP * shape.center_height();
    let (mut center, pushes) = ctx.depenetrate(start + lift);
    let was_grounded = ctx
        .ground(center, ctx.skin + GROUND_PROBE)
        .is_some_and(|g| g.walkable);

    let mut hits = MoveHits::default();
    let mut hit_steep = false;
    let mut stepped_up = false;
    let mut remaining = desired;
    let mut prev_normal: Option<Vector> = None;
    for _ in 0..settings.max_iterations.max(1) {
        let len = remaining.length();
        if len < 1e-6 {
            break;
        }
        let dir = remaining / len;
        let Some(hit) = ctx.cast(center, dir, len + ctx.skin) else {
            center += remaining;
            break;
        };
        let n = v3(hit.normal);
        let travel = (hit.distance - ctx.backoff(dir, n)).clamp(0.0, len);
        if travel >= len && hit.distance > len {
            // The hit is only inside the skin margin past the end of the move.
            center += remaining;
            break;
        }
        center += dir * travel;
        hits.push(hit);
        remaining = dir * (len - travel);
        let walkable = ctx.walkable(n);
        if !walkable {
            let across = remaining - UP * remaining.dot(UP);
            if was_grounded
                && !stepped_up
                && let Some(raised) = ctx.step_up(center, across, settings.step_height)
            {
                center = raised;
                stepped_up = true;
                remaining = Vector::ZERO;
                continue;
            }
            hit_steep = true;
        }
        remaining = clip(remaining, n, walkable);
        if let Some(pn) = prev_normal
            && remaining.dot(pn) < -1e-6
        {
            let crease = pn.cross(n).normalize_or_zero();
            remaining = crease * remaining.dot(crease);
        }
        prev_normal = Some(n);
    }

    // Settle onto the ground: down by up to `snap_down`, or up out of the skin.
    if was_grounded
        && desired.dot(UP) <= 1e-6
        && let Some(g) = ctx.ground(center, settings.snap_down.max(0.0) + ctx.skin)
        && g.walkable
        && g.gap <= settings.snap_down.max(0.0) + ctx.skin
    {
        center -= UP * (g.gap - ctx.skin);
    }

    let grounded = ctx
        .ground(center, ctx.skin + GROUND_PROBE)
        .filter(|g| g.walkable && g.gap <= ctx.skin + GROUND_PROBE)
        .map(|g| GroundInfo {
            normal: g.hit.normal,
            position: g.hit.position,
            distance: g.gap,
            body: g.hit.body,
            collider: g.hit.collider,
            entity: g.hit.entity,
            material: g.hit.material,
            user_tag: g.hit.user_tag,
        });

    let feet = center - lift;
    MoveResult {
        position: query.world(feet),
        displacement: m3(feet - start),
        character_push: m3(pushes.character),
        mover_push: m3(pushes.mover),
        grounded,
        hit_steep,
        stepped_up,
        hits,
    }
}
