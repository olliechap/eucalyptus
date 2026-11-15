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
    /// When pushes out of static bodies work against it in the same depenetration (the capsule
    /// pressed into a wall by another character), it is the part the capsule kept, wall by wall:
    /// across, its slide along each wall in full and, into a wall, only what that wall did not
    /// cancel, never a wall's pop out of its skin; upright, the net along the push clamped
    /// between nothing and the push (ACHT-12, the 2026-11-15 rule; see `kept_character_push`).
    /// Only this report changes; where the capsule ends does not.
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

/// Whether the second, static-only pass of `depenetrate` is off: only under the `test-faults`
/// switch that restores the loop before PHYS-21 for pin proofs.
fn static_last_off() -> bool {
    #[cfg(feature = "test-faults")]
    {
        crate::faults::static_last_off()
    }
    #[cfg(not(feature = "test-faults"))]
    {
        false
    }
}

/// How far `depenetrate` pushed the capsule out of characters and out of movers.
#[derive(Default)]
struct Pushes {
    character: Vector,
    mover: Vector,
}

/// One push out of a static body in a depenetration: the contact's unit normal (out of the
/// body) and how far along it the capsule moved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct StaticPush {
    pub normal: Vector,
    pub amount: f32,
}

/// The pushes out of static bodies one depenetration made, in the order it made them: at most
/// four in each of its two passes. A fixed array, so a move allocates nothing.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StaticPushes {
    items: [StaticPush; 8],
    len: usize,
}

impl StaticPushes {
    pub(crate) fn push(&mut self, normal: Vector, amount: f32) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = StaticPush { normal, amount };
            self.len += 1;
        }
    }

    pub(crate) fn as_slice(&self) -> &[StaticPush] {
        &self.items[..self.len]
    }

    /// Their sum: how far the static bodies moved the capsule.
    #[cfg(feature = "test-faults")]
    fn total(&self) -> Vector {
        self.as_slice()
            .iter()
            .fold(Vector::ZERO, |t, s| t + s.normal * s.amount)
    }
}

/// What of `c`, one depenetration's pushes out of characters, the step reports as theirs, given
/// `statics`, its pushes out of static bodies in the order it made them (ACHT-12, the rule in
/// the 2026-11-15 addendum of `reviews/acht12-plan-review.md`). A pawn pressed into a wall by
/// another moves by the net of the two, not by `c`: reporting `c` left the wall's push back in
/// the pawn's own motion, and crediting the net's part across `c` credited a wall's pop out of
/// its own skin as the character's.
/// - Across, one pass over the static pushes in order. Against each wall that `r` (starting
///   as `c`'s horizontal part) still points into, `r` keeps its slide along the wall in full,
///   and of its part into the wall only what that wall's push did not cancel; a wall's pop
///   out past cancelling it is never credited. A push with no horizontal part (a floor) is
///   skipped.
/// - Then, if `r` points out of any wall it was pressed into (a corner narrower than 90°) by
///   more than [`tilt_allowance`], nothing across is credited.
/// - Upright, unchanged: with the static pushes against `c`, the upright part of
///   `ĉ · clamp(n·ĉ, 0, |c|)`, `n` the net; otherwise `c`'s. No climb `c` did not have.
///
/// For one wall, or walls 90° or more apart, this is the projection of `c`'s horizontal part
/// onto each opposing wall's half-space `{r·ŵ ≤ min(c_h·ŵ + b, 0)}`, `ŵ` the wall's horizontal
/// normal and `b` its push across; the single pass and the final check make that deterministic
/// and cheap for any number of walls. So the credit is never longer than `c` across, never
/// points out of a wall that opposed the push, and never includes a wall's pop.
pub(crate) fn kept_character_push(c: Vector, statics: &[StaticPush]) -> Vector {
    let len = c.length();
    if len < 1e-6 {
        return c;
    }
    let st = statics
        .iter()
        .fold(Vector::ZERO, |t, s| t + s.normal * s.amount);
    let (mut r, opposing) = across(Vector::new(c.x, 0.0, c.z), statics);
    let allowance = tilt_allowance(statics);
    note_allowance(allowance);
    if statics
        .iter()
        .zip(opposing)
        .any(|(s, o)| o && r.dot(flat_unit(s.normal)) > 1e-6 + allowance)
    {
        count_credit_zeroed();
        r = Vector::ZERO;
    }
    let y = if st.dot(c) < 0.0 {
        let dir = c / len;
        dir.y * (c + st).dot(dir).clamp(0.0, len)
    } else {
        c.y
    };
    Vector::new(r.x, y, r.z)
}

/// The final check's allowance: each static push's part across weighted by how upright its
/// normal is, `Σ amount·|n_h|·|n_y|`. A floor's normal is never exactly upright, and its push
/// across (at most its own size, micrometres) must not zero a credit that a wall beside it left
/// exactly at the wall's surface; a wall's normal is level, so a wall adds next to nothing.
/// Continuous in the normals, so a contact at the walkable limit flickering across it changes
/// nothing here.
fn tilt_allowance(statics: &[StaticPush]) -> f32 {
    statics
        .iter()
        .map(|s| s.amount * Vector::new(s.normal.x, 0.0, s.normal.z).length() * s.normal.y.abs())
        .sum()
}

/// A normal's horizontal direction, or zero when it has next to none (a floor or a ceiling).
fn flat_unit(n: Vector) -> Vector {
    let across = Vector::new(n.x, 0.0, n.z);
    let l = across.length();
    if l < 1e-6 {
        Vector::ZERO
    } else {
        across / l
    }
}

/// The credit rule's one pass across (see [`kept_character_push`]): `r`, starting as the
/// character push's horizontal part, and which static pushes it was pressed into.
fn across(mut r: Vector, statics: &[StaticPush]) -> (Vector, [bool; 8]) {
    let mut opposing = [false; 8];
    for (s, o) in statics.iter().zip(opposing.iter_mut()) {
        let w = flat_unit(s.normal);
        if w == Vector::ZERO {
            continue;
        }
        let b = s.amount * Vector::new(s.normal.x, 0.0, s.normal.z).length();
        let a = r.dot(w);
        if a < 0.0 {
            r = r - w * a + w * (a + b).min(0.0);
            *o = true;
        }
    }
    (r, opposing)
}

#[cfg(feature = "test-faults")]
fn count_credit_zeroed() {
    crate::faults::count_credit_zeroed();
}

#[cfg(not(feature = "test-faults"))]
fn count_credit_zeroed() {}

#[cfg(feature = "test-faults")]
fn note_allowance(a: f32) {
    crate::faults::note_allowance(a);
}

#[cfg(not(feature = "test-faults"))]
fn note_allowance(_: f32) {}

/// The rule merged with ACHT-12 (7ae495fa), from the summed static push, kept only for the
/// switch matrix's proof (`faults::set_wall_credit_off`).
#[cfg(feature = "test-faults")]
fn kept_character_push_summed(c: Vector, st: Vector) -> Vector {
    let len = c.length();
    if len < 1e-6 || st.dot(c) >= 0.0 {
        return c;
    }
    let n = c + st;
    let ch = Vector::new(c.x, 0.0, c.z);
    let ch_len = ch.length();
    let mut h = Vector::new(n.x, 0.0, n.z);
    if ch_len < 1e-6 {
        h = Vector::ZERO;
    } else {
        let dir = ch / ch_len;
        let back = h.dot(dir);
        if back < 0.0 {
            h -= dir * back;
        }
        let h_len = h.length();
        if h_len > ch_len {
            h *= ch_len / h_len;
        }
    }
    let dir = c / len;
    let y = dir.y * n.dot(dir).clamp(0.0, len);
    Vector::new(h.x, y, h.z)
}

/// The credit for a depenetration: the rule above, or, with the switch matrix's
/// `set_wall_credit_off`, the merged one.
fn credit(c: Vector, statics: &StaticPushes) -> Vector {
    #[cfg(feature = "test-faults")]
    if crate::faults::wall_credit_off() {
        return kept_character_push_summed(c, statics.total());
    }
    kept_character_push(c, statics.as_slice())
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
    ///
    /// Two phases (PHYS-21). The first pushes out of the deepest contact under the threshold,
    /// of any kind, at most four times. When it pushed out of a character or a mover, or used
    /// all four, a second pass pushes out of static contacts only, deepest first (ties by
    /// collider), at most four times, within what the first left of the budget plus the length
    /// of its character and mover pushes: statics are hard and characters soft, so a capsule
    /// pressed into a wall ends outside it, still overlapping the character. An open field
    /// makes no extra query.
    fn depenetrate(&self, mut center: Vector) -> (Vector, Pushes) {
        let mut pushes = Pushes::default();
        let inner = Capsule::new_y(
            self.capsule.half_height(),
            (self.capsule.radius - self.skin).max(self.capsule.radius * 0.5),
        );
        let shrink = self.capsule.radius - inner.radius;
        let want = shrink + self.skin;
        let mut budget = self.capsule.radius + 2.0 * self.skin;
        let mut statics = StaticPushes::default();
        let mut soft = 0.0f32;
        let mut used_all = true;
        for _ in 0..4 {
            let contacts = self.query.contacts_local(
                &inner,
                &Pose::from_translation(center),
                want,
                &self.filter,
            );
            let Some((dist, n, _, source)) = contacts.into_iter().find(|c| c.0 < want - 1e-4)
            else {
                used_all = false;
                break;
            };
            let push = (want - dist).min(budget);
            if push <= 0.0 {
                used_all = false;
                break;
            }
            center += n * push;
            budget -= push;
            match source {
                PushSource::Character => {
                    pushes.character += n * push;
                    soft += push;
                }
                PushSource::Mover => {
                    pushes.mover += n * push;
                    soft += push;
                }
                PushSource::Static => statics.push(n, push),
            }
        }
        if (soft > 0.0 || used_all) && !static_last_off() {
            let mut budget = budget + soft;
            for _ in 0..4 {
                let contacts = self.query.contacts_local(
                    &inner,
                    &Pose::from_translation(center),
                    want,
                    &self.filter,
                );
                // Sorted by depth, then collider: the first static one is the deepest.
                let Some((dist, n, _, _)) = contacts
                    .into_iter()
                    .find(|c| c.3 == PushSource::Static && c.0 < want - 1e-4)
                else {
                    break;
                };
                let push = (want - dist).min(budget);
                if push <= 0.0 {
                    break;
                }
                center += n * push;
                budget -= push;
                statics.push(n, push);
            }
        }
        pushes.character = credit(pushes.character, &statics);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector {
        Vector::new(x, y, z)
    }

    fn flat(a: Vector) -> Vector {
        v(a.x, 0.0, a.z)
    }

    /// A static push along `n` (normalised).
    fn sp(n: Vector, amount: f32) -> StaticPush {
        StaticPush {
            normal: n.normalize_or_zero(),
            amount,
        }
    }

    fn wall(nx: f32, ny: f32, nz: f32, amount: f32) -> StaticPush {
        sp(v(nx, ny, nz), amount)
    }

    fn near(a: Vector, b: Vector, tol: f32) -> bool {
        (a - b).length() <= tol
    }

    #[test]
    fn a_push_no_wall_pushes_against_is_reported_whole() {
        let c = v(0.03, 0.0, -0.01);
        assert_eq!(kept_character_push(c, &[]), c);
        assert_eq!(kept_character_push(c, &[wall(1.0, 0.0, 0.0, 0.01)]), c);
        // Along the wall, neither into nor out of it.
        assert_eq!(
            kept_character_push(c, &[wall(0.01, 0.0, 0.03, 0.03)]),
            c,
            "c·ŵ = 0"
        );
    }

    #[test]
    fn a_push_with_no_horizontal_part_has_no_direction_across() {
        // An exactly upright floor, and one tilted below the skip's 1e-6: no direction across,
        // never a NaN (review of PR #437, F2: the skip's mutation was otherwise equivalent).
        assert_eq!(flat_unit(Vector::Y), Vector::ZERO);
        assert_eq!(flat_unit(-Vector::Y), Vector::ZERO);
        assert_eq!(flat_unit(v(1e-7, 1.0, 0.0)), Vector::ZERO);
        assert_eq!(flat_unit(v(0.0, 0.0, 2.0)), v(0.0, 0.0, 1.0));
    }

    #[test]
    fn tick_5273_credits_the_slide_and_never_the_walls_pop() {
        // PHYS-21/22's soak, seed 3 (ci-logs/phys21-22-soak-review.md): the pawn, inside the
        // wall's skin, is pushed out of it (+x, three times) and out of a pawn (oblique), and a
        // floor lifts it. The merged rule credited (+0.00494, 0, -0.00983): the pop's part across
        // the push, read as the pawn walking at 2.13 m/s.
        let c = v(-0.012_895, 0.0, -0.006_478_5);
        let statics = [
            wall(1.0, 0.0, 0.0, 0.011_601),
            wall(1.0, 0.0, 0.0, 0.007_173),
            wall(1.0, 0.0, 0.0, 0.005_720),
            wall(0.0, 1.0, 0.0, 0.000_46),
        ];
        let r = kept_character_push(c, &statics);
        assert!(near(r, v(0.0, 0.0, -0.006_478_5), 1e-5), "{r:?}");
    }

    #[test]
    fn the_six_findings_and_12349_get_the_rulings_credit() {
        // ACHT-12's findings on main c002ea66 (ci-logs/acht12-six-findings.txt), one wall each,
        // and the 12349 unit case: the credit across the addendum's table gives.
        let cases = [
            (
                v(0.0248, 0.0, -0.0016),
                wall(-1.0, 0.0, 0.0, 0.0324),
                v(0.0, 0.0, -0.0016),
            ),
            (
                v(-0.0083, 0.0, -0.0289),
                wall(0.0, 0.0, 1.0, 0.0325),
                v(-0.0083, 0.0, 0.0),
            ),
            (
                v(-0.0048, 0.0, -0.0283),
                wall(0.0, 0.0, 1.0, 0.0368),
                v(-0.0048, 0.0, 0.0),
            ),
            (
                v(0.0025, 0.0, -0.0226),
                wall(0.0, 0.0, 1.0, 0.0230),
                v(0.0025, 0.0, 0.0),
            ),
            (
                v(-0.0273, 0.0, -0.0036),
                wall(1.0, 0.0, 0.0, 0.0272),
                v(-0.0001, 0.0, -0.0036),
            ),
            (
                v(0.0084, 0.0, -0.0372),
                wall(0.0, 0.0, 1.0, 0.0336),
                v(0.0084, 0.0, -0.0036),
            ),
            // 12349: the inward part the wall did not cancel is credited.
            (
                v(0.0049, 0.0, -0.0219),
                wall(0.0, 0.0, 1.0, 0.0112),
                v(0.0049, 0.0, -0.0107),
            ),
        ];
        for (c, w, want) in cases {
            let r = kept_character_push(c, &[w]);
            assert!(near(r, want, 1e-6), "{c:?} {w:?}: {r:?}, want {want:?}");
        }
    }

    #[test]
    fn a_wall_straight_back_leaves_the_net_and_never_the_pop() {
        // Over-push: the wall takes back more than the push.
        assert_eq!(
            kept_character_push(v(0.0248, 0.0, 0.0), &[wall(-1.0, 0.0, 0.0, 0.0324)]),
            Vector::ZERO
        );
        let r = kept_character_push(v(0.0248, 0.0, 0.0), &[wall(-1.0, 0.0, 0.0, 0.0100)]);
        assert!(near(r, v(0.0148, 0.0, 0.0), 1e-6), "{r:?}");
    }

    #[test]
    fn an_oblique_wall_keeps_the_slide_off_the_axes() {
        // The case that rules out a per-axis bound: c straight -z into a wall facing (0.6, 0.8)
        // slides along (0.48, -0.36), an x part c does not have.
        let r = kept_character_push(v(0.0, 0.0, -1.0), &[wall(0.6, 0.0, 0.8, 0.8)]);
        assert!(near(r, v(0.48, 0.0, -0.36), 1e-6), "{r:?}");
    }

    #[test]
    fn a_square_corner_in_either_order() {
        let c = v(-0.02, 0.0, -0.02);
        let (x, z) = (wall(1.0, 0.0, 0.0, 0.02), wall(0.0, 0.0, 1.0, 0.02));
        // Both walls cancel the push: nothing is credited, so a speed hack into it is judged.
        assert_eq!(kept_character_push(c, &[x, z]), Vector::ZERO);
        assert_eq!(kept_character_push(c, &[z, x]), Vector::ZERO);
        // Half cancelled by each: the uncancelled half into each.
        let (x, z) = (wall(1.0, 0.0, 0.0, 0.01), wall(0.0, 0.0, 1.0, 0.01));
        for order in [[x, z], [z, x]] {
            let r = kept_character_push(c, &order);
            assert!(near(r, v(-0.01, 0.0, -0.01), 1e-7), "{order:?}: {r:?}");
        }
    }

    #[test]
    fn a_narrow_corner_credits_nothing_in_either_order() {
        // Two walls whose normals are 45° apart (a 135° corner), the push straight into it, each
        // wall cancelling what reaches it: the slide along each runs into the other, so after
        // the pass the credit points out of the first wall and the final check zeroes it.
        let (w1, w2) = (v(1.0, 0.0, 0.0), v(1.0, 0.0, 1.0).normalize());
        let c = -(w1 + w2).normalize() * 0.02;
        let first = |w: Vector| -c.dot(w);
        let a = sp(w1, first(w1));
        let b = sp(w2, -(c + w1 * first(w1)).dot(w2));
        let before = crate::faults::credit_zeroed();
        assert_eq!(kept_character_push(c, &[a, b]), Vector::ZERO);
        let b2 = sp(w2, first(w2));
        let a2 = sp(w1, -(c + w2 * first(w2)).dot(w1));
        assert_eq!(kept_character_push(c, &[b2, a2]), Vector::ZERO);
        assert_eq!(crate::faults::credit_zeroed() - before, 2, "counted");
    }

    #[test]
    fn a_floor_alone_changes_nothing_across() {
        let c = v(0.02, 0.0, -0.01);
        assert_eq!(kept_character_push(c, &[wall(0.0, 1.0, 0.0, 0.01)]), c);
        // A push down with the floor against it: across kept, the climb clamp below.
        let c = v(0.02, -0.01, 0.0);
        let r = kept_character_push(c, &[wall(0.0, 1.0, 0.0, 0.01)]);
        assert_eq!((r.x, r.z), (c.x, c.z));
        assert!(r.y <= 0.0 && r.y >= c.y, "{r:?}");
    }

    #[test]
    fn a_floors_tilt_does_not_zero_a_slide_a_wall_left_at_its_surface() {
        // From the slanted-wall pinch at 13° (tests/physics.rs): two pushes out of the wall
        // cancel the push into it exactly, then the floor, whose normal leans 0.01° off upright,
        // nudges the credit 2.4e-6 m out of the wall. The slide is still the push's.
        let c = v(-0.205_272_5, 0.0, -0.037_322_39);
        let w = v(0.644_525_35, 0.0, 0.764_583);
        let statics = [
            sp(w, 0.115_999_61),
            sp(w, 0.064_839_33),
            sp(v(0.000_190_7, 1.0, 0.0), 0.019_996_27),
        ];
        let r = kept_character_push(c, &statics);
        let slide = c - w * c.dot(w);
        assert!(near(r, slide, 1e-5), "{r:?}, the slide {slide:?}");
    }

    #[test]
    fn a_slope_at_the_walkable_limit_changes_the_credit_continuously() {
        // The rule has no walkable test of its own: a contact at the 50° limit flickering
        // across it between ticks moves the credit only as far as its normal moves. A wall, a
        // slope at 50° ± 0.01° under the capsule, and a push into both.
        let c = v(-0.02, 0.0, -0.03);
        let wall_push = wall(0.0, 0.0, 1.0, 0.025);
        let at = |deg: f32| {
            let a = deg.to_radians();
            kept_character_push(c, &[wall_push, sp(v(a.sin(), a.cos(), 0.0), 0.01)])
        };
        let mid = at(50.0);
        for deg in [49.99, 50.01] {
            assert!(
                near(at(deg), mid, 1e-5),
                "{deg}°: {:?} against {mid:?}",
                at(deg)
            );
        }
    }

    #[test]
    fn a_push_up_a_slope_is_never_more_than_the_push_had() {
        // Level push into a face leaning away: the face pushes up and back. No climb reported.
        let r = kept_character_push(
            v(0.03, 0.0, 0.0),
            &[sp(v(-1.0, 1.0, 0.0), 0.02 * 2f32.sqrt())],
        );
        assert_eq!(r.y, 0.0);
        assert!((r.x - 0.01).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn degenerate_inputs_give_no_nan() {
        let zero = sp(Vector::ZERO, 0.02);
        let none = wall(1.0, 0.0, 0.0, 0.0);
        assert_eq!(
            kept_character_push(Vector::ZERO, &[wall(1.0, 0.0, 0.0, 0.02)]),
            Vector::ZERO
        );
        let c = v(-0.02, 0.0, 0.01);
        assert_eq!(
            kept_character_push(c, &[zero]),
            c,
            "a zero normal is skipped"
        );
        let r = kept_character_push(c, &[none]);
        assert!(
            r.is_finite() && near(r, c, 1e-7),
            "nothing cancelled: {r:?}"
        );
        let tiny = v(1e-7, 0.0, -1e-7);
        assert_eq!(
            kept_character_push(tiny, &[wall(-1.0, 0.0, 0.0, 0.03)]),
            tiny
        );
        // A push straight down with a floor against it: nothing across, the clamp below.
        let r = kept_character_push(v(0.0, -0.02, 0.0), &[wall(0.0, 1.0, 0.0, 0.03)]);
        assert_eq!(r, Vector::ZERO);
    }

    #[test]
    fn over_a_seeded_sweep_the_credit_keeps_its_bounds() {
        // 1 to 4 static pushes of any direction and size, in any order.
        let mut seed = 0x0000_ac47_12b1_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 40) as f32) / ((1u64 << 24) as f32) * 2.0 - 1.0
        };
        for i in 0..20_000 {
            let scale = if i % 10 == 0 { 1e-6 } else { 0.05 };
            let c = v(next() * scale, next() * scale * 0.3, next() * scale);
            let k = 1 + (i % 4);
            let mut statics = [StaticPush::default(); 4];
            for s in statics.iter_mut().take(k) {
                let mut n = v(next(), next() * 0.5, next());
                if i % 7 == 0 {
                    n = v(0.0, 1.0, 0.0);
                }
                *s = sp(n, (next() + 1.0) * 0.03);
            }
            let statics = &statics[..k];
            let r = kept_character_push(c, statics);
            assert!(r.is_finite(), "{c:?} {statics:?}");
            let eps = 1e-6;
            let (rh, ch) = (flat(r), flat(c));
            assert!(
                rh.length() <= ch.length() + eps,
                "|r_h| ≤ |c_h|: {c:?} {statics:?} {r:?}"
            );
            if c.length() >= 1e-6 {
                let (_, opposing) = across(ch, statics);
                for (s, o) in statics.iter().zip(opposing) {
                    if o {
                        assert!(
                            rh.dot(flat_unit(s.normal)) <= eps + tilt_allowance(statics),
                            "never out of an opposing wall, beyond the allowance: \
                             {c:?} {statics:?} {r:?}"
                        );
                    }
                }
                if let [s] = statics {
                    // One wall: c's slide along it in full, and into it no more than c had.
                    let w = flat_unit(s.normal);
                    if w != Vector::ZERO && ch.dot(w) < 0.0 {
                        let slide = ch - w * ch.dot(w);
                        assert!(near(rh - w * rh.dot(w), slide, eps), "{c:?} {s:?} {r:?}");
                        assert!(
                            rh.dot(w) >= ch.dot(w) - eps && rh.dot(w) <= eps,
                            "{c:?} {s:?} {r:?}"
                        );
                    }
                }
            }
            assert!(r.y.abs() <= c.y.abs() + eps, "{c:?} {statics:?} {r:?}");
            assert!(r.y * c.y >= -eps * eps, "{c:?} {statics:?} {r:?}");
        }
    }
}
