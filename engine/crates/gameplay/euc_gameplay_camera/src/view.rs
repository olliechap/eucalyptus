//! The active view (GAME-23): one camera the frame is drawn from, chosen among gameplay rigs,
//! cinematic, photo, spectator and replay cameras, and blended when the choice changes.
//!
//! Every camera that may become the view is an entity with a [`CameraView`] and a
//! [`ViewCandidate`]: its kind, its priority and whether it wants the view. A gameplay rig writes
//! its view itself; anything else (a sequence's camera, a photo or spectator camera) has its
//! owner write the `CameraView` each tick, for example with [`CameraView::looking_at`].
//!
//! Two halves, kept apart so the choice stays deterministic:
//!
//! - **The choice, on the tick** ([`ViewArbiter::choose`], from [`ViewArbitration::run`]). The
//!   enabled candidate with the highest priority wins; ties go to the lower entity id, whatever
//!   order the candidates come in. When the winner changes, the arbiter starts a blend from the
//!   old view to the new one, looked up in its [`ViewBlends`] table by the two kinds (or the new
//!   candidate's own `blend_in`), at its own clock, which moves only by the tick's `dt`. A blend
//!   of zero length is a cut. The choice reads only candidates and `dt`, so two runs with the
//!   same inputs make the same choices and blends at the same times, bit for bit.
//! - **The view, when drawn** ([`ViewArbiter::resolve`], from [`resolve_views`]). The blend's
//!   weight is evaluated at the drawn time (the tick's time, or between the last two ticks at
//!   physics' `TickAlpha`), so a blend moves every frame and at alpha 1 is the tick's. The
//!   outgoing camera keeps moving while it blends out; a blend that interrupts a blend starts from
//!   the mixed view it interrupted, frozen. Positions are mixed in `f64`, rotations by a
//!   normalised lerp along the short way (arithmetic and a square root only, so the mix is the
//!   same on every machine), the field of view linearly, and the mode switches at half way.
//!
//! **Cuts.** [`ActiveView::cuts`] is a wrapping count of the view's discontinuities, after
//! REND-28's `drawn_snaps`: a switch that cuts, and a cut of the camera being drawn (a rig's
//! [`CameraRig::cuts`], which grows on a teleport or a change of the rig's target, plus the
//! candidate's own [`ViewCandidate::cuts`], which the camera's owner bumps, for example on a
//! sequence's hard cut). A count and not a flag, so a frame that runs several ticks still sees
//! it. The renderer keeps motion history (previous view-projection, TAA, temporal upscaling),
//! so whatever draws the view keeps the count it last drew and, when it changes, draws that
//! frame as a camera cut: in `euc_client`, `client.renderer.reset_history()` and the world
//! features' `post.reset_history()`. A blend is never a cut: the view moves continuously and the
//! motion vectors are true. If the camera being drawn cuts in the middle of a blend into it, the
//! blend is dropped and the view jumps to it on that one cut.
//!
//! Everything here is presentation: nothing authoritative reads the view, and the arbiter is a
//! resource no snapshot or state hash holds.

use euc_ecs::{Component, Entity, QueryState, Resource, World};
use euc_math::{det, DVec3, Quat, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::{CameraError, CameraMode, CameraRig, CameraView};

/// What kind of camera a candidate is. Blend rules match on it; it also gives the default
/// priority. The engine names no game's cameras: a game with more kinds uses `Custom`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ViewKind {
    /// A rig following a pawn or a vehicle.
    Gameplay,
    /// A sequence's camera (narrative's `CinematicCamera`).
    Cinematic,
    /// The photo mode camera.
    Photo,
    /// A spectator's camera.
    Spectator,
    /// The replay viewer's camera.
    Replay,
    /// A game's own kind.
    Custom(u16),
}

impl ViewKind {
    /// The priority a candidate of this kind gets from [`ViewCandidate::new`]: gameplay 0,
    /// spectator 100, replay 200, cinematic 300, photo 400, a custom kind 0.
    pub fn default_priority(self) -> i32 {
        match self {
            ViewKind::Gameplay | ViewKind::Custom(_) => 0,
            ViewKind::Spectator => 100,
            ViewKind::Replay => 200,
            ViewKind::Cinematic => 300,
            ViewKind::Photo => 400,
        }
    }
}

/// How a blend's weight moves from 0 to 1 over its length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendCurve {
    Linear,
    /// Slow out of the old view and into the new one (`3t² − 2t³`).
    #[default]
    SmoothStep,
    /// Slow out of the old view (`t²`).
    EaseIn,
    /// Slow into the new view (`1 − (1 − t)²`).
    EaseOut,
}

impl BlendCurve {
    /// The weight at `t` in `[0, 1]`. Polynomials only, so the same on every machine.
    pub fn eval(self, t: f32) -> f32 {
        let t = if t.is_nan() { 1.0 } else { t.clamp(0.0, 1.0) };
        match self {
            BlendCurve::Linear => t,
            BlendCurve::SmoothStep => t * t * (3.0 - 2.0 * t),
            BlendCurve::EaseIn => t * t,
            BlendCurve::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
        }
    }
}

/// A blend from one view to another: its length and curve. Data: a game's blend table is RON.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewBlend {
    /// Seconds of simulation time. 0 (or less, or not finite) is a cut.
    pub duration_s: f32,
    pub curve: BlendCurve,
}

impl Default for ViewBlend {
    fn default() -> Self {
        Self {
            duration_s: 0.5,
            curve: BlendCurve::SmoothStep,
        }
    }
}

impl ViewBlend {
    /// A cut: the new view at once.
    pub const CUT: Self = Self {
        duration_s: 0.0,
        curve: BlendCurve::Linear,
    };

    pub fn new(duration_s: f32, curve: BlendCurve) -> Self {
        Self { duration_s, curve }
    }

    /// Whether this blend is a cut.
    pub fn is_cut(&self) -> bool {
        !(self.duration_s.is_finite() && self.duration_s > 0.0)
    }

    /// The new view's weight `elapsed_s` seconds into the blend: 0 at or before its start, 1 at
    /// or after its end, and 1 for a cut.
    pub fn weight(&self, elapsed_s: f64) -> f32 {
        if self.is_cut() {
            return 1.0;
        }
        let t = (elapsed_s / f64::from(self.duration_s)) as f32;
        self.curve.eval(t)
    }
}

/// One entry of a [`ViewBlends`] table: the blend from a kind to a kind. `None` matches any.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlendRule {
    #[serde(default)]
    pub from: Option<ViewKind>,
    #[serde(default)]
    pub to: Option<ViewKind>,
    pub blend: ViewBlend,
}

/// The blend table: which blend runs when the view changes from one kind of camera to another.
/// Data, loaded from a game's RON or built in code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewBlends {
    /// The blend no rule matches.
    pub default: ViewBlend,
    pub rules: Vec<BlendRule>,
}

impl Default for ViewBlends {
    /// Half a second of smooth step, and cuts into and out of photo mode, which pauses the world
    /// and with it the clock blends run on.
    fn default() -> Self {
        Self {
            default: ViewBlend::default(),
            rules: vec![
                BlendRule {
                    from: None,
                    to: Some(ViewKind::Photo),
                    blend: ViewBlend::CUT,
                },
                BlendRule {
                    from: Some(ViewKind::Photo),
                    to: None,
                    blend: ViewBlend::CUT,
                },
            ],
        }
    }
}

impl ViewBlends {
    /// The blend from a `from` camera to a `to` one: the first rule naming both kinds, else the
    /// first naming `to` with any `from`, else the first naming `from` with any `to`, else the
    /// first matching any to any, else [`Self::default`].
    pub fn find(&self, from: ViewKind, to: ViewKind) -> ViewBlend {
        let first = |f: Option<Option<ViewKind>>, t: Option<Option<ViewKind>>| {
            self.rules
                .iter()
                .find(|r| f.is_none_or(|f| r.from == f) && t.is_none_or(|t| r.to == t))
                .map(|r| r.blend)
        };
        first(Some(Some(from)), Some(Some(to)))
            .or_else(|| first(Some(None), Some(Some(to))))
            .or_else(|| first(Some(Some(from)), Some(None)))
            .or_else(|| first(Some(None), Some(None)))
            .unwrap_or(self.default)
    }

    /// Every length is finite and 0 or more.
    pub fn validate(&self) -> Result<(), CameraError> {
        let ok = |b: &ViewBlend| b.duration_s.is_finite() && b.duration_s >= 0.0;
        if ok(&self.default) && self.rules.iter().all(|r| ok(&r.blend)) {
            Ok(())
        } else {
            Err(CameraError::Invalid(
                "blend lengths must be finite and 0 or more".into(),
            ))
        }
    }
}

/// On an entity with a [`CameraView`]: it may become the active view.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewCandidate {
    pub kind: ViewKind,
    /// Higher wins; ties go to the lower entity id.
    pub priority: i32,
    /// Whether it wants the view now. A sequence that ends, or photo mode that closes, clears
    /// it (or removes the component), and the view goes back to the next candidate.
    pub enabled: bool,
    /// The blend into this camera, over the table's.
    pub blend_in: Option<ViewBlend>,
    /// Discontinuities of this camera besides a rig's own: its owner bumps it with
    /// [`Self::cut`] when the view jumps, such as on a sequence's hard cut. Wrapping.
    pub cuts: u32,
}

impl Default for ViewCandidate {
    fn default() -> Self {
        Self::new(ViewKind::Gameplay)
    }
}

impl Component for ViewCandidate {}

impl ViewCandidate {
    /// An enabled candidate of `kind` at its default priority.
    pub fn new(kind: ViewKind) -> Self {
        Self {
            kind,
            priority: kind.default_priority(),
            enabled: true,
            blend_in: None,
            cuts: 0,
        }
    }

    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_blend_in(mut self, blend: ViewBlend) -> Self {
        self.blend_in = Some(blend);
        self
    }

    /// The view this camera gives jumps: the frame that draws it is a cut.
    pub fn cut(&mut self) {
        self.cuts = self.cuts.wrapping_add(1);
    }
}

/// A blend the arbiter is running. Simulation-side, deterministic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewBlendState {
    /// The camera blended out of; `None` when it was a blend that this one interrupted, which
    /// blends out of the mixed view it had reached.
    pub from: Option<Entity>,
    /// The arbiter's time when it started, seconds.
    pub started_s: f64,
    pub blend: ViewBlend,
    /// Counts blends started, so the view side sees a new one.
    id: u32,
}

impl ViewBlendState {
    /// The new view's weight at time `t_s`.
    pub fn weight_at(&self, t_s: f64) -> f32 {
        self.blend.weight(t_s - self.started_s)
    }
}

/// The view a frame is drawn from, as [`resolve_views`] leaves it in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveView {
    pub view: CameraView,
    /// The camera the view is (or is blending into).
    pub source: Entity,
    /// The camera blended out of, when it is still one camera, and the new view's weight; `None`
    /// when no blend runs.
    pub blend: Option<(Option<Entity>, f32)>,
    /// The view's discontinuities so far, wrapping: see the module docs.
    pub cuts: u32,
}

impl Resource for ActiveView {}

impl ActiveView {
    /// Whether this view is a cut from the one drawn with `seen` cuts; updates `seen`. What a
    /// drawer calls once a frame before it draws.
    pub fn cut_since(&self, seen: &mut Option<u32>) -> bool {
        let cut = seen.is_some_and(|s| s != self.cuts);
        *seen = Some(self.cuts);
        cut
    }
}

/// What the view side remembers between frames. Cosmetic.
#[derive(Clone, Copy, Debug, Default)]
struct Drawn {
    /// The view last resolved.
    last: Option<CameraView>,
    cuts: u32,
    /// The arbiter's switch cuts last seen.
    switch_cuts: u32,
    /// The drawn camera and its cut count last seen.
    source: Option<(Entity, u32)>,
    /// The blend last seen and whether a cut of its camera dropped it.
    blend_id: u32,
    dropped: bool,
    /// What the blend mixes from when its outgoing camera is not live: the view it started from,
    /// then the outgoing camera's last view.
    frozen: Option<CameraView>,
    /// The outgoing camera's cut count during the blend, and whether it is held (it cut or went).
    from_cuts: Option<u32>,
    from_held: bool,
}

/// One active view and its blends. A resource; see the module docs.
#[derive(Clone, Debug)]
pub struct ViewArbiter {
    /// The blend table.
    pub blends: ViewBlends,
    time_s: f64,
    last_dt: f64,
    active: Option<(Entity, ViewKind)>,
    blend: Option<ViewBlendState>,
    blends_started: u32,
    switch_cuts: u32,
    drawn: Drawn,
}

impl Resource for ViewArbiter {}

impl Default for ViewArbiter {
    fn default() -> Self {
        Self::new(ViewBlends::default())
    }
}

/// The view a camera gives and its cut count, as [`ViewArbiter::resolve`] takes them.
pub type SourceView = (CameraView, u32);

impl ViewArbiter {
    pub fn new(blends: ViewBlends) -> Self {
        Self {
            blends,
            time_s: 0.0,
            last_dt: 0.0,
            active: None,
            blend: None,
            blends_started: 0,
            switch_cuts: 0,
            drawn: Drawn::default(),
        }
    }

    /// The arbiter's clock: the sum of the `dt`s [`Self::choose`] was given, seconds.
    pub fn time_s(&self) -> f64 {
        self.time_s
    }

    /// The camera that has the view, and its kind.
    pub fn active(&self) -> Option<(Entity, ViewKind)> {
        self.active
    }

    /// The blend running, if any.
    pub fn blend(&self) -> Option<ViewBlendState> {
        self.blend
    }

    /// Switches that cut, wrapping.
    pub fn switch_cuts(&self) -> u32 {
        self.switch_cuts
    }

    /// The time a frame draws at: the clock, or at `alpha` below 1 that far between the last two
    /// choices.
    pub fn drawn_time(&self, alpha: Option<f32>) -> f64 {
        match alpha {
            Some(a) if a.is_finite() && a < 1.0 => {
                self.time_s - f64::from(1.0 - a.max(0.0)) * self.last_dt
            }
            _ => self.time_s,
        }
    }

    /// One tick's choice. Moves the clock by `dt` seconds (nothing for 0, a negative or a
    /// non-finite `dt`), ends a blend that has run its length, and when the winner among
    /// `candidates` changes, starts the blend into it, or cuts. The order of `candidates` does not
    /// matter.
    pub fn choose(&mut self, candidates: &[(Entity, ViewCandidate)], dt: f64) {
        if dt.is_finite() && dt > 0.0 {
            self.time_s += dt;
            self.last_dt = dt;
        }
        if let Some(b) = self.blend
            && b.weight_at(self.time_s) >= 1.0
        {
            self.blend = None;
        }
        let winner = candidates
            .iter()
            .filter(|(_, c)| c.enabled)
            .max_by(|(a, ca), (b, cb)| {
                ca.priority
                    .cmp(&cb.priority)
                    .then(b.to_bits().cmp(&a.to_bits()))
            })
            .map(|(e, c)| (*e, *c));
        let now = winner.map(|(e, c)| (e, c.kind));
        if now.map(|(e, _)| e) == self.active.map(|(e, _)| e) {
            // The same camera; its kind may have changed, which starts no blend.
            self.active = now;
            return;
        }
        let blend = match (self.active, winner) {
            (Some((_, from)), Some((_, c))) => {
                c.blend_in.unwrap_or_else(|| self.blends.find(from, c.kind))
            }
            _ => ViewBlend::CUT,
        };
        if blend.is_cut() {
            self.blend = None;
            self.switch_cuts = self.switch_cuts.wrapping_add(1);
        } else {
            self.blends_started = self.blends_started.wrapping_add(1);
            self.blend = Some(ViewBlendState {
                from: if self.blend.is_some() {
                    None
                } else {
                    self.active.map(|(e, _)| e)
                },
                started_s: self.time_s,
                blend,
                id: self.blends_started,
            });
        }
        self.active = now;
    }

    /// Ends the blend that runs, if one does: the camera that has the view is drawn as it is,
    /// in one cut. For a view that changes while no time passes, in which a blend would never
    /// move.
    pub fn cut(&mut self) {
        if self.blend.take().is_some() {
            self.switch_cuts = self.switch_cuts.wrapping_add(1);
        }
    }

    /// The view drawn at `drawn_s` ([`Self::drawn_time`]). `to` is the active camera's view and
    /// cut count, and `from` the outgoing camera's while a blend from it runs; `None` for a camera
    /// with no view (yet). Returns `None` while no camera has the view, or the active one has
    /// none yet and nothing was drawn before.
    pub fn resolve(
        &mut self,
        drawn_s: f64,
        to: Option<SourceView>,
        from: Option<SourceView>,
    ) -> Option<ActiveView> {
        let (source, _) = self.active?;
        let d = &mut self.drawn;
        let Some((to, to_cuts)) = to else {
            // The camera has no view yet: hold the last one. A cut switch to it is counted on
            // the frame that draws it.
            return d.last.map(|view| ActiveView {
                view,
                source,
                blend: None,
                cuts: d.cuts,
            });
        };
        let mut cut = d.switch_cuts != self.switch_cuts;
        d.switch_cuts = self.switch_cuts;
        if let Some(b) = self.blend
            && b.id != d.blend_id
        {
            d.blend_id = b.id;
            d.dropped = false;
            d.from_cuts = None;
            d.from_held = false;
            // An interrupted blend starts from the mix it reached, and any blend falls back on
            // the last view drawn while its outgoing camera has none.
            d.frozen = d.last;
        }
        if let Some((seen, cuts)) = d.source
            && seen == source
            && cuts != to_cuts
        {
            // A blend into a camera that cuts is dropped: the view jumps once, to it.
            cut = true;
            d.dropped = true;
        }
        d.source = Some((source, to_cuts));
        let mut out = to;
        let mut blend_out = None;
        if let Some(b) = self.blend
            && !d.dropped
        {
            let from_view = match (b.from, from) {
                (Some(_), Some((view, cuts)))
                    if !d.from_held && d.from_cuts.is_none_or(|seen| seen == cuts) =>
                {
                    d.from_cuts = Some(cuts);
                    d.frozen = Some(view);
                    Some(view)
                }
                (Some(_), _) => {
                    // The outgoing camera cut or went: hold its last view.
                    d.from_held = true;
                    d.frozen
                }
                (None, _) => d.frozen,
            };
            if let Some(from_view) = from_view {
                let w = b.weight_at(drawn_s);
                out = mix(&from_view, &to, w);
                blend_out = Some((b.from, w));
            }
        }
        if cut {
            d.cuts = d.cuts.wrapping_add(1);
        }
        d.last = Some(out);
        Some(ActiveView {
            view: out,
            source,
            blend: blend_out,
            cuts: d.cuts,
        })
    }
}

fn nlerp(a: Quat, b: Quat, t: f32) -> Quat {
    let dot = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    let l = |x: f32, y: f32| x + (y * s - x) * t;
    let q = Quat {
        x: l(a.x, b.x),
        y: l(a.y, b.y),
        z: l(a.z, b.z),
        w: l(a.w, b.w),
    };
    let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if len.is_finite() && len > 1e-6 {
        Quat {
            x: q.x / len,
            y: q.y / len,
            z: q.z / len,
            w: q.w / len,
        }
    } else {
        b
    }
}

/// `a` blended toward `b` by `w`: exact at 0 and 1.
pub fn mix(a: &CameraView, b: &CameraView, w: f32) -> CameraView {
    if w <= 0.0 {
        return *a;
    }
    if w >= 1.0 || w.is_nan() {
        return *b;
    }
    let wd = f64::from(w);
    let l = |x: f64, y: f64| x + (y - x) * wd;
    let (pa, pb) = (a.position.0, b.position.0);
    CameraView {
        position: WorldPos(DVec3::new(l(pa.x, pb.x), l(pa.y, pb.y), l(pa.z, pb.z))),
        rotation: nlerp(a.rotation, b.rotation, w),
        fov_deg: a.fov_deg + (b.fov_deg - a.fov_deg) * w,
        mode: if w < 0.5 { a.mode } else { b.mode },
    }
}

impl CameraView {
    /// A third-person view at `position` looking at `target` with +Y up, the way a rig turns
    /// (yaw about +Y, then pitch about +X, looking down −Z): what a sequence's camera
    /// (`position`, `look_at`, `fov_deg`) or a spectator's becomes. Looking straight up or down,
    /// or at itself, it keeps a yaw of 0.
    pub fn looking_at(position: WorldPos, target: WorldPos, fov_deg: f32) -> Self {
        let d = target.relative_to(position);
        let flat = (d.x * d.x + d.z * d.z).sqrt();
        let yaw = if flat > 1e-6 {
            det::atan2(-d.x, -d.z)
        } else {
            0.0
        };
        let pitch = if flat > 1e-6 || d.y.abs() > 1e-6 {
            det::atan2(d.y, flat)
        } else {
            0.0
        };
        Self {
            position,
            rotation: Quat::from_axis_angle(Vec3::UP, yaw) * Quat::from_axis_angle(Vec3::X, pitch),
            fov_deg,
            mode: CameraMode::ThirdPerson,
        }
    }
}

/// The view and cut count of the camera on `e`: its [`CameraView`], and its candidate's cuts
/// plus its rig's.
pub fn source_view(world: &World, e: Entity) -> Option<SourceView> {
    let view = *world.get::<CameraView>(e)?;
    let cuts = world
        .get::<ViewCandidate>(e)
        .map_or(0, |c| c.cuts)
        .wrapping_add(world.get::<CameraRig>(e).map_or(0, |r| r.cuts));
    Some((view, cuts))
}

/// The tick's choice over every [`ViewCandidate`] in the world, with cached queries: does
/// nothing without a [`ViewArbiter`] resource. Gameplay's `gameplay.view` system keeps one.
#[derive(Default)]
pub struct ViewArbitration {
    query: Option<QueryState<(Entity, &'static ViewCandidate)>>,
    found: Vec<(Entity, ViewCandidate)>,
}

impl std::fmt::Debug for ViewArbitration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewArbitration").finish_non_exhaustive()
    }
}

impl ViewArbitration {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`ViewArbiter::choose`] over the world's candidates, moving the clock by `dt`.
    pub fn run(&mut self, world: &mut World, dt: f64) {
        if world.resource::<ViewArbiter>().is_none() {
            return;
        }
        let query = self.query.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(query.iter(world).map(|(e, c)| (e, *c)));
        if let Some(arbiter) = world.resource_mut::<ViewArbiter>() {
            arbiter.choose(&self.found, dt);
        }
    }
}

/// Resolves the [`ViewArbiter`]'s view at the drawn time (physics' [`TickAlpha`] when the
/// world has one) and writes it as the [`ActiveView`] resource; removes that resource while no
/// camera has the view. Does nothing without an arbiter, and allocates nothing.
///
/// [`TickAlpha`]: euc_physics::TickAlpha
pub fn resolve_views(world: &mut World) {
    let Some(arbiter) = world.resource::<ViewArbiter>() else {
        return;
    };
    let alpha = world.resource::<euc_physics::TickAlpha>().map(|a| a.0);
    let drawn = arbiter.drawn_time(alpha);
    let to = arbiter.active().and_then(|(e, _)| source_view(world, e));
    let from = arbiter
        .blend()
        .and_then(|b| b.from)
        .and_then(|e| source_view(world, e));
    let Some(arbiter) = world.resource_mut::<ViewArbiter>() else {
        return;
    };
    match arbiter.resolve(drawn, to, from) {
        Some(view) => {
            if let Some(active) = world.resource_mut::<ActiveView>() {
                *active = view;
            } else {
                world.insert_resource(view);
            }
        }
        None => {
            let _ = world.remove_resource::<ActiveView>();
        }
    }
}

/// On a rig's entity: the entity it framed last and that entity's `drawn_snaps`. Cosmetic,
/// sparse, never reflected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RigFollowed {
    target: Entity,
    snaps: u32,
}

impl Component for RigFollowed {}

const RIG_FOLLOWED_NAME: &str = "euc_gameplay_camera::RigFollowed";

/// Counts a cut on `rig` (the rig on `rig_entity`, about to frame `target`) when `target` is not
/// the entity it framed last, or has snapped since (physics' `drawn_snaps`: a teleport, a
/// respawn, a correction past the snap distance). Bumps [`CameraRig::cuts`] only; whether the
/// rig's lag resets is its caller's. Gameplay calls it for every rig it frames, on the tick and
/// on the frame. The first target a rig frames is not a cut.
pub fn note_followed(world: &mut World, rig_entity: Entity, rig: &mut CameraRig, target: Entity) {
    let now = RigFollowed {
        target,
        snaps: euc_physics::drawn_snaps(world, target),
    };
    let last = world.get::<RigFollowed>(rig_entity).copied();
    if last == Some(now) {
        return;
    }
    if last.is_some() {
        rig.cuts = rig.cuts.wrapping_add(1);
    }
    world.register_component::<RigFollowed>(RIG_FOLLOWED_NAME, true);
    let _ = world.insert(rig_entity, now);
}
