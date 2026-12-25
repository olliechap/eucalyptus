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
    /// sweep: that character moved into this one, or is soft to it and they moved into each other (PHYS-37; then no more
    /// than [`crate::CharacterQuery::soft_push_m`]). Not this character's own motion (ACHT-11).
    /// When pushes out of static bodies work against it in the same depenetration (the capsule
    /// pressed into a wall by another character), it is the part the capsule kept, wall by wall:
    /// across, its slide along each wall in full and, into a wall, only what that wall did not
    /// cancel, never a wall's pop out of its skin; upright, the net along the push clamped
    /// between nothing and the push (ACHT-12, the 2026-11-15 rule; see `kept_character_push`).
    /// Only this report changes; where the capsule ends does not.
    pub character_push: Vec3,
    /// [`Self::character_push`] before the credit rule: the whole push out of other characters'
    /// colliders, whatever the walls did. Report only (PHYS-25's R140): it tells a pawn pressing
    /// this one into a wall from a wall's pop out of its own skin.
    pub raw_character_push: Vec3,
    /// The depenetration's pushes out of static bodies the controller can walk on (floors,
    /// ramps), summed. Report only (R140).
    pub static_push: Vec3,
    /// Its pushes out of static bodies too steep to walk on (walls), summed: a move that ended
    /// inside a wall's skin is popped out by this much at the next move. Report only (R140).
    pub steep_static_push: Vec3,
    /// The part that pushed it out of a kinematic body that is not a character (a door, a
    /// platform the server moves). A push out of a static or dynamic body is in neither: it is
    /// the character's own move, as when it stands up into a low ceiling or shoves a prop.
    pub mover_push: Vec3,
    /// Walkable ground under the feet after the move. Part of the way up a step the round foot is on the step's edge,
    /// which is steeper than the slope limit: then this is that edge, with the normal of the ground further on.
    pub grounded: Option<GroundInfo>,
    /// The surface hit hardest by the move was too steep to walk on.
    pub hit_steep: bool,
    /// The move climbed a step, or part of one. Its edge is then the last of [`Self::hits`] (which holds
    /// four, the default `max_iterations`), and did not stop the move.
    pub stepped_up: bool,
    pub hits: MoveHits,
}

impl MoveResult {
    /// Renames every body and collider the result names (PHYS-06d: a region's own handles to
    /// the engine's).
    pub(crate) fn map_handles(
        &mut self,
        body: impl Fn(BodyHandle) -> BodyHandle,
        collider: impl Fn(ColliderHandle) -> ColliderHandle,
    ) {
        for hit in self.hits.items.iter_mut().flatten() {
            hit.body = body(hit.body);
            hit.collider = collider(hit.collider);
        }
        if let Some(g) = self.grounded.as_mut() {
            g.body = body(g.body);
            g.collider = collider(g.collider);
        }
    }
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
    /// PHYS-39: the mover's candidate colliders near the call's moves, gathered once.
    near: mover::Near<'a>,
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

/// How far `depenetrate` pushed the capsule out of characters and out of movers, and its pushes
/// out of static bodies in order.
#[derive(Default)]
struct Pushes {
    raw_character: Vector,
    character: Vector,
    mover: Vector,
    statics: StaticPushes,
}

impl Pushes {
    /// The static pushes summed, walkable and steep apart (R140).
    fn static_sums(&self) -> (Vec3, Vec3) {
        let (mut walkable, mut steep) = (Vector::ZERO, Vector::ZERO);
        for s in self.statics.as_slice() {
            if s.steep {
                steep += s.normal * s.amount;
            } else {
                walkable += s.normal * s.amount;
            }
        }
        (m3(walkable), m3(steep))
    }
}

/// One push out of a static body in a depenetration: the contact's unit normal (out of the
/// body), how far along it the capsule moved, and whether the controller would not walk on it
/// (`steep`, its own walkable test with the move's `max_slope_rad`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct StaticPush {
    pub normal: Vector,
    pub amount: f32,
    pub steep: bool,
}

/// The pushes out of static bodies one depenetration made, in the order it made them: at most
/// four in each of its two passes. A fixed array, so a move allocates nothing.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StaticPushes {
    items: [StaticPush; 8],
    len: usize,
}

impl StaticPushes {
    pub(crate) fn push(&mut self, normal: Vector, amount: f32, steep: bool) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = StaticPush {
                normal,
                amount,
                steep,
            };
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
/// - Then, if `r` points out of any steep wall it was pressed into (a corner narrower than 90°)
///   by more than [`final_tolerance`], nothing across is credited. Only steep contacts are
///   checked: a walkable surface never blocks motion out of it across, so a slide along a wall
///   that goes downhill out of a ramp beside it is the push's (the 2026-11-15 resolution of
///   `reviews/phys25-plan-review.md`, C6, which replaces the tilt allowance).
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
    if opposing.contains(&true) {
        count_credit_opposed(len);
    }
    let zero = if face_noise_off() {
        let allowance = tilt_allowance(statics);
        note_allowance(allowance);
        statics
            .iter()
            .zip(opposing)
            .any(|(s, o)| o && r.dot(flat_unit(s.normal)) > 1e-6 + allowance)
    } else {
        let tolerance = final_tolerance(r, statics);
        note_allowance(tolerance);
        statics
            .iter()
            .zip(opposing)
            .any(|(s, o)| o && s.steep && r.dot(flat_unit(s.normal)) > tolerance)
    };
    if zero {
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

/// The final check's tolerance for `r` after the pass: `1e-6 + Σ b_j + 1e-3·|r|`, the sum over
/// walkable contacts of their push across `b_j = amount·|n_h|`. A pass step changes `r` by at
/// most its `b`, so the walkable sum bounds how far the floors and ramps moved `r` out of a
/// steep wall, whatever their normals' noise; the angular term absorbs the noise between
/// contacts on one face (observed up to 6e-5 rad) with no grouping, so it does not depend on
/// order. Credit out of a wall it allows is at most that sum plus `1e-3·|c_h|`, never above
/// `|c_h|`.
fn final_tolerance(r: Vector, statics: &[StaticPush]) -> f32 {
    let walkable: f32 = statics
        .iter()
        .filter(|s| !s.steep)
        .map(|s| s.amount * Vector::new(s.normal.x, 0.0, s.normal.z).length())
        .sum();
    1e-6 + walkable + 1e-3 * r.length()
}

/// The final check's allowance before C6 (`faults::set_face_noise_off`): each static push's
/// part across weighted by how upright its normal is, `Σ amount·|n_h|·|n_y|`, every opposing
/// contact checked. It zeroes legitimate credit on a walkable slope beside an oblique wall and
/// on normal noise between contacts on one face.
fn tilt_allowance(statics: &[StaticPush]) -> f32 {
    statics
        .iter()
        .map(|s| s.amount * Vector::new(s.normal.x, 0.0, s.normal.z).length() * s.normal.y.abs())
        .sum()
}

/// A normal's horizontal direction, or zero when it has next to none (a floor or a ceiling).
pub(crate) fn flat_unit(n: Vector) -> Vector {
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
fn count_credit_opposed(len: f32) {
    crate::faults::count_credit_opposed(len);
}

#[cfg(not(feature = "test-faults"))]
fn count_credit_opposed(_: f32) {}

#[cfg(feature = "test-faults")]
fn count_credit_zeroed() {
    crate::faults::count_credit_zeroed();
}

#[cfg(not(feature = "test-faults"))]
fn count_credit_zeroed() {}

#[cfg(feature = "test-faults")]
fn mover_off() -> bool {
    crate::faults::mover_off()
}

#[cfg(not(feature = "test-faults"))]
fn mover_off() -> bool {
    false
}

#[cfg(feature = "test-faults")]
fn face_noise_off() -> bool {
    crate::faults::face_noise_off()
}

#[cfg(not(feature = "test-faults"))]
fn face_noise_off() -> bool {
    false
}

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

thread_local! {
    /// `depenetrate`'s contact buffer.
    static CONTACTS: std::cell::Cell<Vec<(f32, Vector, ColliderHandle, PushSource)>> =
        const { std::cell::Cell::new(Vec::new()) };
}

/// How far the soft characters in `contacts` push the capsule, which is `shrink` wider than the one they were found with
/// (PHYS-37): sideways, half of each overlap (the other character does its half), nothing for one under 1 mm, and at
/// most `most` for all of them together, so no crowd pushes harder than one.
fn soft_push(
    contacts: &[(f32, Vector, ColliderHandle, PushSource)],
    shrink: f32,
    most: f32,
) -> Vector {
    let mut sum = Vector::ZERO;
    for &(dist, n, _, source) in contacts {
        let overlap = shrink - dist;
        if source == PushSource::Soft && overlap > 1e-3 {
            sum += n * (overlap * 0.5);
        }
    }
    let len = sum.length();
    if len <= most {
        sum
    } else {
        sum * (most.max(0.0) / len)
    }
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
        mover::count(|c| c.casts += 1);
        self.query.sweep_local(
            &self.capsule,
            &Pose::from_translation(center),
            dir,
            dist,
            &self.filter,
            SweepOptions {
                skin: 0.0,
                stop_at_penetration: false,
                statics_only: false,
                exact_ball: false,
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
    ///
    /// Characters that are soft to this one (PHYS-37) push first, once and all together ([`soft_push`]); what follows
    /// then takes the capsule back out of walls and solid characters.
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
        // The contact buffer is kept on the thread, so a warm move allocates nothing (R84(1)).
        let mut contacts = CONTACTS.with(std::cell::Cell::take);
        for pass in 0..4 {
            let find = |center, contacts: &mut _| {
                self.query.contacts_local(
                    &inner,
                    &Pose::from_translation(center),
                    want,
                    &self.filter,
                    contacts,
                );
            };
            find(center, &mut contacts);
            if pass == 0
                && let Some(own) = &self.filter.character
            {
                let push = soft_push(&contacts, shrink, own.soft_push_m);
                if push != Vector::ZERO {
                    center += push;
                    pushes.character += push;
                    soft += push.length();
                    find(center, &mut contacts);
                }
            }
            let Some(&(dist, n, _, source)) = contacts
                .iter()
                .find(|c| c.3 != PushSource::Soft && c.0 < want - 1e-4)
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
                // Left out above.
                PushSource::Soft => {}
                PushSource::Mover => {
                    pushes.mover += n * push;
                    soft += push;
                }
                PushSource::Static => {
                    mover::count(|c| {
                        c.static_pushes += 1;
                        c.steep_static_pushes += u64::from(!self.walkable(n));
                    });
                    statics.push(n, push, !self.walkable(n));
                }
            }
        }
        if (soft > 0.0 || used_all) && !static_last_off() {
            let mut budget = budget + soft;
            for _ in 0..4 {
                self.query.contacts_local(
                    &inner,
                    &Pose::from_translation(center),
                    want,
                    &self.filter,
                    &mut contacts,
                );
                // Sorted by depth, then collider: the first static one is the deepest.
                let Some(&(dist, n, _, _)) = contacts
                    .iter()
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
                mover::count(|c| {
                    c.static_pushes += 1;
                    c.steep_static_pushes += u64::from(!self.walkable(n));
                });
                statics.push(n, push, !self.walkable(n));
            }
        }
        CONTACTS.with(|c| c.set(contacts));
        pushes.raw_character = pushes.character;
        pushes.character = credit(pushes.character, &statics);
        pushes.statics = statics;
        #[cfg(feature = "test-faults")]
        crate::faults::record_depenetration(statics, pushes.raw_character);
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
        raw_character_push: Vec3::ZERO,
        static_push: Vec3::ZERO,
        steep_static_push: Vec3::ZERO,
        mover_push: Vec3::ZERO,
        grounded: None,
        hit_steep: false,
        stepped_up: false,
        hits: MoveHits::default(),
    };
    if let Some(parts) = &query.regions {
        return parts.move_and_slide(shape, from, desired, settings, filter);
    }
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
        cos_max_slope: euc_math::det::cos(
            settings
                .max_slope_rad
                .clamp(0.0, std::f32::consts::FRAC_PI_2),
        ),
        filter,
        near: mover::Near::default(),
    };
    let lift = UP * shape.center_height();
    let (mut center, pushes) = ctx.depenetrate(start + lift);
    if !mover_off() {
        return mover::move_and_slide(&ctx, start, lift, desired, settings, (center, pushes));
    }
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
    let (static_push, steep_static_push) = pushes.static_sums();
    MoveResult {
        position: query.world(feet),
        displacement: m3(feet - start),
        character_push: m3(pushes.character),
        raw_character_push: m3(pushes.raw_character),
        static_push,
        steep_static_push,
        mover_push: m3(pushes.mover),
        grounded,
        hit_steep,
        stepped_up,
        hits,
    }
}

#[cfg(test)]
mod grader;
mod mover;
#[cfg(test)]
mod phys39;
#[cfg(test)]
mod rows;
#[cfg(test)]
mod unit;
pub use mover::{take_counters as take_mover_counters, MoverCounters};

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector {
        Vector::new(x, y, z)
    }

    fn flat(a: Vector) -> Vector {
        v(a.x, 0.0, a.z)
    }

    /// The controller's default walkable limit, as `MoveSettings::default()` has it.
    fn cos_max_slope() -> f32 {
        MoveSettings::default().max_slope_rad.cos()
    }

    /// A static push along `n` (normalised), steep as the controller would judge it.
    fn sp(n: Vector, amount: f32) -> StaticPush {
        let normal = n.normalize_or_zero();
        StaticPush {
            normal,
            amount,
            steep: normal.dot(UP) < cos_max_slope(),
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
    fn a_walkable_ramp_in_a_narrow_corner_credits_at_most_its_own_push() {
        // The bound C6 accepted, pinned on both sides (review of #442, F1): the narrow corner of
        // `a_narrow_corner_credits_nothing_in_either_order` with a ramp at 49.9° (walkable)
        // under the capsule, leaning along the push so it takes no part in the pass. Credit out
        // of a steep wall is at most the walkable contacts' pushes across plus 1e-3 of it:
        // zeroed when the excess out of the wall is beyond the ramp's push, credited within.
        let (w1, w2) = (v(1.0, 0.0, 0.0), v(1.0, 0.0, 1.0).normalize());
        let c = -(w1 + w2).normalize() * 0.02;
        let d = flat(c).normalize();
        let a = 49.9f32.to_radians();
        let ramp_n = d * a.sin() + UP * a.cos();
        let first = |w: Vector| -c.dot(w);
        let orders = [
            [sp(w1, first(w1)), sp(w2, -(c + w1 * first(w1)).dot(w2))],
            [sp(w2, first(w2)), sp(w1, -(c + w2 * first(w2)).dot(w1))],
        ];
        for walls in orders {
            assert!(!sp(ramp_n, 0.01).steep && walls.iter().all(|w| w.steep));
            // The excess out of the steep walls after the pass, with no ramp.
            let (r0, opposing) = across(flat(c), &walls);
            let excess = walls
                .iter()
                .zip(opposing)
                .filter(|(_, o)| *o)
                .map(|(w, _)| r0.dot(flat_unit(w.normal)))
                .fold(0.0f32, f32::max);
            assert!(excess > 1e-4, "{excess}");
            let across_per_m = flat(ramp_n).length();
            for (b_across, credited) in [(0.5 * excess, false), (2.0 * excess, true)] {
                let ramp = sp(ramp_n, b_across / across_per_m);
                for statics in [
                    vec![ramp, walls[0], walls[1]],
                    vec![walls[0], ramp, walls[1]],
                    vec![walls[0], walls[1], ramp],
                ] {
                    let before = crate::faults::credit_zeroed();
                    let r = kept_character_push(c, &statics);
                    let zeroed = crate::faults::credit_zeroed() - before;
                    assert_eq!(
                        zeroed == 0,
                        credited,
                        "ramp's push across {b_across}, excess {excess}: {r:?}"
                    );
                    assert!(flat(r).length() <= flat(c).length() + 1e-6, "{r:?}");
                    if credited {
                        assert!(flat(r).length() > 0.0, "{r:?}");
                        for w in &walls {
                            let out = flat(r).dot(flat_unit(w.normal));
                            assert!(
                                out <= b_across + 1e-3 * flat(r).length() + 1e-6,
                                "{out} out of {w:?}"
                            );
                        }
                    } else {
                        assert_eq!(flat(r), Vector::ZERO, "{r:?}");
                    }
                }
            }
        }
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
    fn where_the_final_check_does_not_fire_the_walkable_limit_is_continuous() {
        // Where the final check does not fire, a contact at the 50° limit flickering across it
        // between ticks moves the credit only as far as its normal moves. A wall, a slope at
        // 50° ± 0.01° under the capsule, and a push into both; the slide here never points out
        // of the wall. Where the final check does fire, the limit is a step: see
        // `the_walkable_limit_is_where_the_check_starts`.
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
                    if o && s.steep {
                        assert!(
                            rh.dot(flat_unit(s.normal)) <= eps + final_tolerance(rh, statics),
                            "never out of an opposing steep wall, beyond the tolerance: \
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
    /// A traced case: the character push, and each static push's normal and amount.
    type Traced = ([f32; 3], &'static [([f32; 3], f32)]);

    /// The 51 distinct final-check zeroings traced in PR #437's soaks (seeds 1 to 3,
    /// `ci-logs/phys21-22-f3-zeroings.md`), as printed (5 decimals), statics in order.
    #[rustfmt::skip]
    const TRACED_ZEROINGS: [Traced; 51] = [
        ([-0.00004, 0.0, -0.00102], &[([-0.00002, 1.0, 0.0], 0.00047), ([-0.00001, 0.0, 1.0], 0.00045), ([-0.00001, -0.00002, 1.0], 0.00041)]),
        ([-0.00099, 0.0, 0.00144], &[([1.0, 0.00001, 0.00002], 0.00066), ([0.00001, 1.0, 0.0], 0.00046), ([1.0, 0.0, 0.00001], 0.00021)]),
        ([-0.00914, 0.0, 0.06887], &[([-0.00049, 0.0, -1.0], 0.03903), ([0.00032, -0.00008, -1.0], 0.0385), ([0.0, 1.0, 0.0], 0.00046)]),
        ([-0.01011, 0.0, 0.0726], &[([-0.00104, -0.00013, -1.0], 0.03954), ([0.0004, 0.0, -1.0], 0.0388), ([0.00002, 1.0, 0.0], 0.00046)]),
        ([-0.01124, 0.0, 0.05916], &[([-0.00006, -0.00001, -1.0], 0.03204), ([0.00008, -0.00001, -1.0], 0.0309), ([0.0, 1.0, 0.0], 0.00046)]),
        ([-0.01441, 0.0, 0.03737], &[([1.0, -0.00003, 0.00006], 0.02404), ([1.0, 0.0, 0.0], 0.00295), ([0.0, 1.0, 0.0], 0.00045)]),
        ([-0.02739, 0.0, -0.00496], &[([-0.00003, 0.0, 1.0], 0.00945), ([0.00002, 1.0, 0.0], 0.00046), ([0.00001, 0.0, 1.0], 0.00027)]),
        ([0.00002, 0.0, 0.00043], &[([0.00002, 1.0, 0.0], 0.00047), ([0.0, -0.00001, -1.0], 0.00014), ([0.0, 0.0, -1.0], 0.00017)]),
        ([0.00034, 0.0, 0.0008], &[([-0.00002, 1.0, 0.00001], 0.00047), ([-1.0, 0.0, 0.0], 0.00022)]),
        ([0.00041, 0.0, 0.00068], &[([-0.00002, 1.0, 0.00001], 0.00047), ([-1.0, 0.0, 0.0], 0.00023)]),
        ([0.00042, 0.0, 0.00058], &[([0.0, 1.0, 0.0], 0.00044), ([0.0, 0.0, -1.0], 0.00028), ([-0.00001, 0.0, -1.0], 0.00019)]),
        ([0.00049, 0.0, -0.00027], &[([-0.00001, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00038)]),
        ([0.00049, 0.0, -0.00056], &[([-0.00005, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00026), ([-1.0, 0.0, 0.0], 0.00011)]),
        ([0.00052, 0.0, -0.00292], &[([-0.00002, 1.0, 0.0], 0.00044), ([-1.0, 0.0, -0.00001], 0.0004)]),
        ([0.00061, 0.0, 0.00052], &[([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00031), ([-1.0, 0.0, 0.0], 0.00018)]),
        ([0.00077, 0.0, 0.00099], &[([-1.0, 0.0, 0.00001], 0.00047), ([-0.00002, 1.0, 0.0], 0.00046), ([-1.0, 0.0, 0.00001], 0.00018)]),
        ([0.00078, 0.0, 0.0007], &[([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00043), ([-1.0, 0.0, 0.00001], 0.00022)]),
        ([0.00087, 0.0, -0.00061], &[([-0.00002, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.00001], 0.00045), ([-1.0, 0.0, -0.00001], 0.0003)]),
        ([0.00087, 0.0, 0.00092], &[([-1.0, 0.0, 0.0], 0.00051), ([-0.00002, 1.0, 0.0], 0.00047), ([-1.0, 0.0, 0.00001], 0.00024)]),
        ([0.0009, 0.0, 0.00075], &[([-1.0, 0.0, 0.0], 0.00049), ([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00029)]),
        ([0.00101, 0.0, -0.00077], &[([-1.0, 0.0, 0.0], 0.00054), ([-0.00002, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00034)]),
        ([0.02729, 0.0, -0.0286], &[([0.00006, 0.00001, 1.0], 0.02502), ([0.0, 0.0, 1.0], 0.01292), ([0.0, 1.0, 0.0], 0.00045), ([0.0, 0.0, 1.0], 0.00031)]),
        ([0.03273, 0.0, -0.04836], &[([0.00005, -0.00001, 1.0], 0.0299), ([-0.00001, 0.0, 1.0], 0.0203), ([-0.00002, 1.0, 0.0], 0.00046)]),
        ([0.07202, 0.0, -0.01776], &[([-1.0, 0.0, 0.0], 0.04207), ([-1.0, 0.00004, 0.00119], 0.0396), ([0.00002, 1.0, 0.0], 0.00047)]),
        ([0.11467, 0.0, 0.03777], &[([0.0, 0.0, -1.0], 0.04868), ([-0.00001, 0.0, -1.0], 0.00362), ([-0.00002, 1.0, 0.0], 0.00046)]),
        ([-0.00012, 0.0, 0.0003], &[([0.0, 1.0, 0.0], 0.00045), ([0.0, 0.0, -1.0], 0.00018)]),
        ([-0.00036, 0.0, 0.00049], &[([0.0, 1.0, 0.0], 0.00045), ([0.0, 0.00002, -1.0], 0.00022), ([0.00001, 0.00002, -1.0], 0.00014)]),
        ([-0.0004, 0.0, -0.00031], &[([0.0, 1.0, 0.0], 0.00046), ([1.0, 0.0, 0.00001], 0.00017), ([1.0, 0.0, 0.0], 0.00011)]),
        ([-0.00052, 0.0, 0.00074], &[([0.0, 1.0, 0.0], 0.00044), ([0.0, 0.0, -1.0], 0.00037), ([0.0, 0.0, -1.0], 0.00025)]),
        ([-0.00058, 0.0, 0.00036], &[([0.0, 1.0, 0.0], 0.00046), ([1.0, 0.0, 0.00001], 0.00027), ([1.0, 0.0, -0.00001], 0.00019)]),
        ([-0.06744, 0.0, 0.02181], &[([0.0, 0.0, -1.0], 0.02091), ([0.00001, 0.0, -1.0], 0.00144), ([0.0, 1.0, 0.0], 0.00045), ([0.00002, 0.0, -1.0], 0.00032)]),
        ([0.00067, 0.0, -0.00062], &[([-0.00002, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00036), ([-1.0, 0.00001, -0.00001], 0.00019)]),
        ([0.00087, 0.0, 0.00069], &[([-0.00001, 1.0, 0.0], 0.00047), ([-1.0, 0.0, 0.00001], 0.00047), ([-1.0, 0.0, 0.00001], 0.00028)]),
        ([0.00104, 0.0, 0.001], &[([-1.0, 0.0, 0.0], 0.00061), ([-0.00005, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00032)]),
        ([0.01826, 0.0, 0.07046], &[([0.00043, -0.00003, -1.0], 0.03779), ([-0.00001, -0.00002, -1.0], 0.03547), ([0.00001, 1.0, 0.0], 0.00045)]),
        ([-0.01499, 0.0, -0.00914], &[([-0.00003, 0.00001, 1.0], 0.01459), ([0.00005, -0.00001, 1.0], 0.0042), ([0.0, 1.0, 0.0], 0.00046)]),
        ([-0.0655, 0.0, 0.00925], &[([1.0, -0.00006, 0.00079], 0.03943), ([1.0, 0.0, 0.00018], 0.03864), ([0.0, 1.0, 0.0], 0.00046)]),
        ([-0.06993, 0.0, -0.03932], &[([0.99992, 0.003, -0.012], 0.03996), ([1.0, -0.00003, 0.00005], 0.0298), ([0.0, 1.0, 0.00001], 0.00033)]),
        ([0.00011, 0.0, 0.00108], &[([0.00002, 1.0, -0.00001], 0.00047), ([0.00001, -0.00005, -1.0], 0.00045), ([0.0, 0.0, -1.0], 0.00051)]),
        ([0.00026, 0.0, 0.00049], &[([-0.00001, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.00001], 0.00014)]),
        ([0.00046, 0.0, 0.00039], &[([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, -0.00002, -0.00001], 0.00018), ([-1.0, 0.0, -0.00001], 0.00016)]),
        ([0.00048, 0.0, 0.00052], &[([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00025), ([-1.0, 0.0, -0.00001], 0.00011)]),
        ([0.00057, 0.0, 0.00087], &[([-0.00002, 1.0, 0.00001], 0.00047), ([-1.0, 0.0, 0.0], 0.00035)]),
        ([0.0008, 0.0, -0.0006], &[([-0.00002, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.00001], 0.00041), ([-1.0, -0.00003, 0.0], 0.00021)]),
        ([0.00093, 0.0, -0.00166], &[([-1.0, 0.0, -0.00001], 0.00066), ([-0.00002, 1.0, 0.0], 0.00046), ([-1.0, 0.0, 0.00001], 0.00016)]),
        ([0.00115, 0.0, 0.00165], &[([-1.0, 0.0, -0.00001], 0.00078), ([-0.00002, 1.0, 0.0], 0.00046), ([-1.0, 0.0, -0.00001], 0.00025)]),
        ([0.00141, 0.0, 0.0008], &[([-1.0, 0.0, 0.00001], 0.00074), ([-0.00002, 1.0, 0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00026), ([-1.0, -0.00009, 0.0], 0.00013), ([-1.0, 0.0, -0.00001], 0.00017)]),
        ([0.00743, 0.0, 0.06274], &[([0.0003, 0.0, -1.0], 0.03839), ([-0.00034, -0.00006, -1.0], 0.0379), ([0.0, 1.0, 0.0], 0.00045)]),
        ([0.02961, 0.0, -0.00037], &[([-1.0, 0.0, 0.0], 0.01475), ([-1.0, 0.0, -0.00001], 0.01445), ([-0.00002, 1.0, -0.00001], 0.00046), ([-1.0, 0.0, 0.0], 0.00029)]),
        ([0.03497, 0.0, 0.05675], &[([0.00005, 0.0, -1.0], 0.03525), ([0.0, 0.0, -1.0], 0.0253), ([0.0, 1.0, 0.0], 0.00046)]),
        ([0.06493, 0.0, -0.00867], &[([-1.0, 0.0, -0.00005], 0.03516), ([-1.0, 0.0, 0.00009], 0.03453), ([-0.00001, 1.0, 0.0], 0.00047)]),
    ];

    /// Two final-check zeroings from PHYS-25 PR A's own soaks (seed 1's second and third,
    /// `ci-logs/phys25a-soak-counters-seed1.txt`) that are not among the 51: three contacts on
    /// one wall whose normals are 1.7e-3 and 4.9e-3 rad apart, as printed (5 decimals).
    #[rustfmt::skip]
    const PR_A_SOAK_ZEROINGS: [Traced; 2] = [
        ([0.07702, 0.0, 0.00432], &[([-1.0, 0.00043, 0.00172], 0.03986), ([-1.0, -0.00046, 0.0], 0.03987), ([0.0, 1.0, 0.0], 0.00046), ([-1.0, 0.0, 0.0], 0.0001)]),
        ([0.0771, 0.0, 0.00422], &[([-1.0, 0.00098, 0.00196], 0.03988), ([-0.99999, 0.0, 0.00494], 0.03993), ([0.0, 1.0, 0.0], 0.00042), ([-1.0, 0.0, 0.0], 0.00011)]),
    ];

    /// How many of `cases` the final check zeroes, with `facenoise` set to `off`.
    fn zeroed(cases: &[Traced], off: bool) -> u64 {
        let was = crate::faults::set_face_noise_off(off);
        let before = crate::faults::credit_zeroed();
        for (c, pushes) in cases {
            let statics: Vec<StaticPush> = pushes
                .iter()
                .map(|&(n, amount)| sp(v(n[0], n[1], n[2]), amount))
                .collect();
            let c = v(c[0], c[1], c[2]);
            let r = kept_character_push(c, &statics);
            assert!(flat(r).length() <= flat(c).length() + 1e-6, "{c:?} {r:?}");
        }
        let n = crate::faults::credit_zeroed() - before;
        crate::faults::set_face_noise_off(was);
        n
    }

    #[test]
    fn pr_a_soaks_two_further_zeroings_stay_zeroed() {
        // Not widened (C13): PHYS-24 replays these with the 51 and reports what clears.
        assert_eq!(zeroed(&PR_A_SOAK_ZEROINGS, false), 2);
    }

    #[test]
    fn the_traced_zeroings_are_credited() {
        // Floor noise and contacts on one face: every case was a slide the final check zeroed.
        // Three remain: their wall contacts' normals are 1.2e-3, 1.4e-3 and 1.2e-2 rad apart,
        // beyond the 1e-3 angular term (reported with PHYS-25's PR A; not widened, C13).
        assert_eq!(
            zeroed(&TRACED_ZEROINGS, false),
            3,
            "only the three wide spreads"
        );
        // The tilt rule (`facenoise`) on the printed, 5-decimal values.
        // 32 of the 51: the rest were zeroed in the soak at full precision, and round inside the
        // allowance when printed to 5 decimals.
        assert_eq!(zeroed(&TRACED_ZEROINGS, true), 32, "the tilt rule");
    }

    /// A ramp rising towards -x at `deg` (its normal leans to +x, downhill is +x), pushed a
    /// little, then an oblique steep wall facing (1, 0, 1) that cancels the push into it and
    /// pops; the push goes into both, and its slide along the wall goes downhill, out of the
    /// ramp.
    fn ramp_then_oblique_wall(deg: f32) -> (Vector, [StaticPush; 2]) {
        let a = deg.to_radians();
        let ramp = sp(v(a.sin(), a.cos(), 0.0), 0.001);
        let wall = sp(v(1.0, 0.0, 1.0), 0.04);
        (v(-0.01, 0.0, -0.03), [ramp, wall])
    }

    #[test]
    fn a_slide_downhill_along_a_wall_beside_a_ramp_is_credited() {
        for deg in [1.0f32, 10.0, 30.0] {
            let (c, statics) = ramp_then_oblique_wall(deg);
            assert!(!statics[0].steep && statics[1].steep);
            let r = kept_character_push(c, &statics);
            assert!(
                r.x > 0.009,
                "{deg}°: the slide along the wall, downhill: {r:?}"
            );
            assert!(flat(r).length() <= flat(c).length() + 1e-6, "{deg}°: {r:?}");
            assert!(
                flat(r).dot(flat_unit(statics[1].normal)) <= 1e-6,
                "{deg}°: not out of the wall: {r:?}"
            );
            let was = crate::faults::set_face_noise_off(true);
            let old = kept_character_push(c, &statics);
            crate::faults::set_face_noise_off(was);
            assert_eq!(flat(old), Vector::ZERO, "{deg}°: the tilt rule zeroed it");
        }
    }

    #[test]
    fn the_walkable_limit_is_where_the_check_starts() {
        // The controller's own cliff: at 49.9° the ramp is walkable and never blocks motion
        // out of it across; at 50.1° it is steep, so the same slide, out of it, is zeroed.
        let (c, walkable) = ramp_then_oblique_wall(49.9);
        assert!(!walkable[0].steep);
        assert!(kept_character_push(c, &walkable).x > 0.009);
        let (c, steep) = ramp_then_oblique_wall(50.1);
        assert!(steep[0].steep);
        assert_eq!(flat(kept_character_push(c, &steep)), Vector::ZERO);
    }

    #[test]
    fn over_a_jittered_sweep_a_slide_along_one_face_is_never_zeroed() {
        // A floor whose normal leans up to 1e-4 across, and one wall's push split into 2 to 4
        // contacts whose normals differ by up to 1e-4, in any order, the push into the wall at
        // 5° to 85°; the wall cancels it and pops up to 1 cm.
        let mut seed = 0x0000_9a25_0c60_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 40) as f32) / ((1u64 << 24) as f32)
        };
        let before = crate::faults::credit_zeroed();
        for i in 0..20_000 {
            let face = std::f32::consts::TAU * next();
            let w = v(face.cos(), 0.0, face.sin());
            let along = v(-w.z, 0.0, w.x);
            let into = (5.0 + 80.0 * next()).to_radians();
            let c = (along * into.cos() - w * into.sin()) * (0.001 + 0.05 * next());
            let jitter = |r: f32, s: f32| (r * 2.0 - 1.0) * s;
            let k = 2 + (i % 3);
            let mut statics = Vec::new();
            let cancel = -c.dot(w) + 0.01 * next();
            for _ in 0..k {
                let n = w + along * jitter(next(), 1e-4) + UP * jitter(next(), 1e-4);
                statics.push(sp(n, cancel / k as f32));
            }
            let floor = sp(
                v(jitter(next(), 1e-4), 1.0, jitter(next(), 1e-4)),
                0.0005 * next(),
            );
            statics.insert(i % (k + 1), floor);
            let r = kept_character_push(c, &statics);
            assert!(r.is_finite(), "{c:?} {statics:?}");
            let (rh, ch) = (flat(r), flat(c));
            assert!(rh.length() <= ch.length() + 1e-6, "{c:?} {statics:?} {r:?}");
            let slide = along * ch.dot(along);
            assert!(
                (rh - slide).length() <= 1e-3 * ch.length() + 2e-6,
                "the slide, kept: {c:?} {statics:?} {r:?}"
            );
        }
        assert_eq!(crate::faults::credit_zeroed() - before, 0, "no zeroing");
    }

    /// What `depenetrate` records for a capsule sunk 5 mm into a slab whose face leans `deg`
    /// from level, with the walkable limit at `max_deg`.
    fn statics_on_a_slope(deg: f32, max_deg: f32) -> Vec<StaticPush> {
        use crate::{BodyDesc, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, ShapeRef};
        use euc_math::{DVec3, Quat, Vec3};
        let mut world = PhysicsWorld::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .unwrap();
        let a = deg.to_radians();
        // The face's normal; the slab's centre half its depth behind a face through the origin.
        let n = v(-a.sin(), a.cos(), 0.0);
        let slab = world
            .create_body(&BodyDesc {
                rotation: Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), a),
                ..BodyDesc::fixed(WorldPos(DVec3::new(
                    f64::from(-n.x) * 0.5,
                    f64::from(-n.y) * 0.5,
                    0.0,
                )))
            })
            .unwrap();
        world
            .attach_collider(
                slab,
                &ColliderDesc::new(ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0))),
            )
            .unwrap();
        let q = world.query();
        let shape = CharacterShape::default();
        let ctx = Ctx {
            query: &q,
            capsule: Capsule::new_y(shape.half_height, shape.radius),
            skin: shape.skin,
            cos_max_slope: max_deg.to_radians().cos(),
            filter: QueryFilter::default(),
            near: mover::Near::default(),
        };
        // The lower sphere's centre `radius − 5 mm` off the face: sunk 5 mm.
        let centre = n * (shape.radius - 0.005) + UP * shape.half_height;
        let (_, pushes) = ctx.depenetrate(centre);
        pushes.statics.as_slice().to_vec()
    }

    #[test]
    fn depenetration_marks_a_push_steep_by_the_moves_walkable_limit() {
        for (deg, max_deg, steep) in [
            (45.0, 50.0, false),
            (55.0, 50.0, true),
            (55.0, 60.0, false),
            (49.0, 48.0, true),
        ] {
            let statics = statics_on_a_slope(deg, max_deg);
            assert!(!statics.is_empty(), "{deg}° under {max_deg}°: pushed out");
            for s in &statics {
                assert_eq!(s.steep, steep, "{deg}° under {max_deg}°: {s:?}");
            }
        }
    }

    #[test]
    fn a_ramps_step_out_of_a_wall_is_within_the_tolerance() {
        // The wall first cancels the push into it, leaving the slide along it; then a 30° ramp
        // (walkable) whose direction across is 60° from the wall's takes back 2 mm of its push
        // and moves the credit 1 mm out of the wall: within the walkable sum, not zeroed.
        let c = v(0.01, 0.0, 0.01);
        let wall = sp(v(-1.0, 0.0, 0.0), 0.02);
        let a = 30f32.to_radians();
        let across = v(-0.5, 0.0, -(0.75f32.sqrt()));
        let ramp = sp(across * a.sin() + UP * a.cos(), 0.004);
        assert!(wall.steep && !ramp.steep);
        let r = kept_character_push(c, &[wall, ramp]);
        assert!(r.x < -0.0009, "out of the wall by the ramp's step: {r:?}");
        assert!(r.z > 0.008, "the slide kept: {r:?}");
    }
}
