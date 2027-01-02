//! Server lag compensation (NETC-06): checking each client's view time and rewinding the
//! hit-relevant colliders to it.
//!
//! - **View time.** Each input frame carries its view lag (NETC-06's input message v2): how far
//!   its tick is ahead of the server tick the client was drawing. The server takes the frame for
//!   tick `S` and the view time is `S − lag`.
//! - **The ceiling, from what the server measures.** A client's lag is its arrival lead, its
//!   round trip and its interpolation delay. The server measures the first two and knows the
//!   delay's ceiling, so a lag above `(srtt + 2·rttvar + interp_delay_max) · hz + lead + slack`
//!   is clamped to it and counted (`ceiling_clamped`). The lead is the frame's arrival margin,
//!   held within the server's own buffer target plus a tick, so a client cannot raise it by
//!   sending early.
//! - **The band, against sudden jumps.** [`LagCompensator::observe`] keeps an average and mean
//!   deviation per connection (a plain average for the first 16 samples, then gains 0.05 and
//!   0.1), and after those 16 clamps a lag outside `average ± (k · deviation + slack)` into the
//!   band and counts it. `k` and `slack` are `netcode.view_time_deviation_k` and
//!   `netcode.view_time_slack_ticks`. The lag is never less than one tick: the newest state
//!   recorded when the systems for `S` run is `S − 1`'s. Clamping is per frame; escalation is
//!   anti-cheat's, from each connection's [`ConnectionViewStats`].
//! - **Window.** A lag past `netcode.server_rewind_ms` rewinds to the window's oldest tick (the
//!   shooter must lead the target) and is counted as too old.
//! - **No view time.** Before the warm-up, the shots trace the live world. After it, the
//!   connection's average lag stands in, clamped like any other, so a client cannot pick the
//!   rewound or the live world shot by shot.
//! - **Rewound views.** [`LagCompensator::view_at`] maps the view time onto physics' own tick
//!   count (the systems for tick `S` run before `S`'s physics step, so the rewind buffer's newest
//!   tick is `S − 1`) and returns physics' owned `RewoundView`. The live simulation is never moved.
//! - **Projectiles (NETC-07).** A client's projectile keeps its shot's rewind for its whole
//!   flight: each step sweeps a view [`LagCompensator::view_back`] that far behind the newest
//!   recorded tick, as the client sweeps its drawn poses.
//! - **Cover rule (NETC-07).** With `netcode.cover_grace_ms` above 0, a hit from a shot rewound
//!   further than the grace is refused (`Rejected(TargetInCover)`, no damage) when the target was
//!   in full cover at every tick of the last grace: [`CoverViews`], built once a tick.

use std::collections::BTreeMap;

use euc_ecs::Entity;
use euc_kernel::TickTime;
use euc_math::WorldPos;
use euc_physics::{ColliderHandle, LayerMask, PhysicsWorld, QueryFilter, Ray, RewoundView};
use euc_replication::NetEntity;
use euc_transport::ConnectionId;

use crate::claim::ShotClaim;

use crate::NetcodeError;

/// Lag samples before the band is enforced and a missing view time is estimated: until then
/// only the ceiling, the window and the one-tick floor apply.
pub const VIEW_WARMUP_SAMPLES: u32 = 16;
/// The average's gain per sample after the warm-up.
const MEAN_GAIN: f64 = 0.05;
/// The mean deviation's gain per sample after the warm-up.
const DEV_GAIN: f64 = 0.1;

/// The lag compensator's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LagCompensationConfig {
    pub tick_hz: u32,
    /// `netcode.server_rewind_ms`: the oldest view time a shot is checked at, and the favour
    /// cap (a hit claim from further back is rejected as too old), at 60 Hz or more. A slower
    /// server adds ticks to it ([`LagCompensator::max_rewind_ticks`]).
    pub server_rewind_ms: u32,
    /// `netcode.view_time_slack_ticks`: the band's and the ceiling's fixed part, in ticks.
    pub view_slack_ticks: f32,
    /// `netcode.view_time_deviation_k`: the band's multiple of the lag's mean deviation.
    pub view_deviation_k: f32,
    /// `netcode.interp_delay_max_ms`: the most interpolation delay a client draws with. The
    /// server plugin sets it from `NetcodeConfig::interpolation`.
    pub interp_delay_max_ms: f32,
    /// `netcode.claim_origin_tolerance_cm`: how far a hit claim's origin may be from the
    /// server's before the claim is rejected as `OriginMismatch`.
    pub claim_origin_tolerance_cm: f32,
    /// `netcode.cover_grace_ms`: how long a target must have been in full cover, when the shot
    /// is processed, for the hit to be refused. 0 turns the cover rule off; at most
    /// `server_rewind_ms` (the server plugin refuses more).
    pub cover_grace_ms: u32,
}

impl Default for LagCompensationConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            server_rewind_ms: 350,
            view_slack_ticks: 1.0,
            view_deviation_k: 2.0,
            interp_delay_max_ms: 100.0,
            claim_origin_tolerance_cm: 50.0,
            cover_grace_ms: 0,
        }
    }
}

/// What the server measures of one connection, for the lag ceiling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewMeasure {
    /// Transport's smoothed round trip and its variation (`TransportStats`).
    pub srtt_ms: f32,
    pub rttvar_ms: f32,
    /// How many ticks early the connection's newest frames arrive (`ServerInputBuffer`'s
    /// margin), if any have.
    pub arrival_lead_ticks: Option<f64>,
    /// The connection's input buffer target in ticks: the lead is held within it plus a tick.
    pub buffer_target_ticks: f64,
}

/// What [`LagCompensator::observe`] made of a frame's view time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ViewCheck {
    /// Inside the band and under the ceiling.
    Accepted,
    /// Outside the band or over the ceiling (or after the newest state): moved into it. The
    /// claimed time is kept.
    Clamped { claimed: TickTime },
    /// Older than the rewind window, after any clamp: rewound to the window's oldest tick.
    TooOld,
    /// No view time after the warm-up: the connection's average lag, clamped.
    Estimated,
    /// No view time before the warm-up: shots trace the live world.
    Missing,
    /// A rewound view was refused because a static dropped from physics' rewind window would
    /// have changed it (ACHT-17, [`NetcodeError::DegradedView`]): the shot traced the live
    /// world, and its claim is left out of agreement. Set by the caller that asked for the view,
    /// never by [`LagCompensator::observe`].
    Degraded,
}

/// One connection's view time for the tick being simulated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotView {
    /// The time to rewind to. For `Missing`, the tick before the one being simulated.
    pub view: TickTime,
    pub check: ViewCheck,
    /// The frame was synthesised by the server (the client's was missing).
    pub synthesized: bool,
}

impl ShotView {
    /// Whether a shot from this frame is checked in a rewound view.
    pub fn rewinds(&self) -> bool {
        !matches!(self.check, ViewCheck::Missing | ViewCheck::Degraded)
    }

    /// This frame after its rewound view was refused as degraded (ACHT-17): its shots trace
    /// the live world and their claims are counted as `degraded`.
    pub fn degraded(self) -> Self {
        Self {
            check: ViewCheck::Degraded,
            ..self
        }
    }
}

/// Counts since the server started, over every connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LagCompensationStats {
    /// Frames observed with a view time.
    pub observed: u64,
    /// Frames whose view time was moved into the band or under the ceiling.
    pub clamped: u64,
    /// Of those, frames over the measured ceiling.
    pub ceiling_clamped: u64,
    /// Frames whose view time was past the rewind window, rewound to its oldest tick.
    pub too_old: u64,
    /// Frames with no view time (estimated after the warm-up).
    pub missing: u64,
    /// Rewound views built.
    pub views: u64,
    /// Rewound views refused (no rewind history, or a time outside physics' window).
    pub view_failures: u64,
    /// Views asked for at a time a static dropped from physics' window would have changed
    /// (`RewindBuffer::misses_dropped_static`), where the view would miss a removed static or
    /// see a changed one at its live pose (NETC-52). A shot's or projectile's view is refused
    /// ([`NetcodeError::DegradedView`]) and its shot traces the live world (ACHT-17); a cover
    /// view is still built, used and counted in `views`, since it only ever refuses a hit. A
    /// refused view counts in neither `views` nor `view_failures`.
    pub degraded: u64,
    /// Firing steps from a client traced in the live world because no rewound view was
    /// available or the connection had not warmed up.
    pub live_fallbacks: u64,
    /// Ticks that a passenger's weapon had no trigger, as the vehicle was not on record at the time
    /// the passenger saw (GAME-78).
    pub seats_unseen: u64,
    /// Firing steps from a vehicle's seat with more on board than [`HitTrace::through`] holds: their
    /// hits carry no trace, so anti-cheat samples none of them.
    pub untraced: u64,
    /// Verdicts on every connection's hit claims.
    pub verdicts: VerdictCounts,
    /// Every connection's late claims (NETC-25 PR 2).
    pub late_claims: LateClaimCounts,
}

/// One connection's counts, for anti-cheat (ACHT-01) to read: signals, never a punishment here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConnectionViewStats {
    pub observed: u64,
    pub clamped: u64,
    pub ceiling_clamped: u64,
    pub too_old: u64,
    pub missing: u64,
    /// Firing steps checked, and those from synthesised frames (a lag switch's burst).
    pub shots: u64,
    pub synthesized_shots: u64,
    /// The share of recent frames clamped or too old, averaged over about a second.
    pub recent_clamp_rate: f32,
    /// The newest measured ceiling, in ticks.
    pub ceiling_ticks: f64,
    /// Verdicts on this connection's hit claims.
    pub verdicts: VerdictCounts,
    /// This connection's late claims (NETC-25 PR 2), apart from `verdicts`.
    pub late_claims: LateClaimCounts,
}

/// Buckets of [`LateClaimCounts::delay_ticks`]: 0 to 15 ticks, and 16 or more.
pub const LATE_DELAY_BUCKETS: usize = 17;

/// What became of a connection's late claims (NETC-25 PR 2): claims from frames that arrived
/// after their tick ran synthesised. Each claim lands in exactly one of `matched`, `expired`,
/// `unmatched`, `duplicate`; `overflow` also counts the claims a full queue let go (each also
/// classified as below). A matched claim's verdict is judged against the values the server
/// stored at the shot's tick; it never changes damage.
///
/// Anti-cheat's accounting (the delegated review's Resolution, 2026-11-19, with its amendment of
/// 2026-11-20 for `expired` and `duplicate`): a late claim counts where its on-time twin would,
/// or worse. A matched verdict that disagrees (`ServerOnly`, any
/// `Rejected`) goes into [`VerdictCounts`] as on time; one that agrees (`Confirmed`, `Adjusted`,
/// `Miss`) goes only into `agreed` here, so it never improves agreement. Unmatched late claims
/// go into [`VerdictCounts::unmatched`] too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LateClaimCounts {
    /// Matched to a shot the server fired, and judged.
    pub matched: u64,
    /// Of `matched`: verdicts that agreed (`Confirmed`, `Adjusted`, `Miss`), counted here only.
    pub agreed: u64,
    /// Of `matched`: `Rejected(FireRate)`, on a shot that overdrew its weapon's bucket.
    pub fire_rate: u64,
    /// No verdict, naming a shot fired with no claim inside the claim's own match window (one a
    /// record was made for): counted once per shot, and the shot stays unclaimed.
    pub expired: u64,
    /// Every other claim with no verdict (a shot never fired, one already claimed or already
    /// counted `expired`, one outside the window): also in [`VerdictCounts::unmatched`], as on
    /// time.
    pub unmatched: u64,
    /// A second copy of a frame the input buffer flagged `repeat` (different claims for a tick
    /// already handed over): no verdict.
    pub duplicate: u64,
    /// Let go by a full queue, oldest first (each also classified as above).
    pub overflow: u64,
    /// Matched verdicts by delay in ticks from the claim's frame tick: `[k]` for k ticks, the last
    /// bucket for 16 or more.
    pub delay_ticks: [u64; LATE_DELAY_BUCKETS],
}

/// What became of one late claim, for [`LagCompensator::note_late_claim`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LateClaimFate {
    Expired,
    Unmatched,
    Duplicate,
}

/// Verdicts by kind, and the client's shots the server traced with no claim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerdictCounts {
    pub confirmed: u64,
    pub adjusted: u64,
    pub misses: u64,
    pub server_only: u64,
    pub no_hit: u64,
    pub origin_mismatch: u64,
    pub too_old: u64,
    /// Claims on a hit the cover rule refused: left out of agreement, as `too_old` is.
    pub in_cover: u64,
    /// Claims on a shot that overdrew its weapon's fire bucket (ACHT-02): a fault in the
    /// server's own fire path, refused and left out of agreement.
    pub fire_rate: u64,
    /// Claims judged before the connection's view times warmed up, traced in the live world:
    /// counted here only, apart from the kinds above and from agreement.
    pub warmup: u64,
    /// Claims on a shot whose rewound view was refused as degraded (ACHT-17), traced in the
    /// live world: counted here only, apart from the kinds above and from agreement, as
    /// `warmup` is. A server trace there is not the one the client saw, so a disagreement is no
    /// signal.
    pub degraded: u64,
    /// Shots the server traced with no claim.
    pub unclaimed: u64,
    /// Claims that matched no shot the server fired that tick (a different shot number, a shot
    /// the server did not fire, or a fabricated claim): disagreements, and ACHT-01's signal.
    pub unmatched: u64,
    /// A remote shooter's projectile hits on an entity, which carry no claim (NETC-07): applied,
    /// and refused by the cover rule. Apart from the claims above.
    pub projectile_hits: u64,
    pub projectile_in_cover: u64,
}

/// Sums every count, so a total over connections misses none (ACHT-17's review): the
/// destructuring fails to compile when a field is added and not summed.
impl std::ops::AddAssign for VerdictCounts {
    fn add_assign(&mut self, o: Self) {
        let VerdictCounts {
            confirmed,
            adjusted,
            misses,
            server_only,
            no_hit,
            origin_mismatch,
            too_old,
            in_cover,
            fire_rate,
            warmup,
            degraded,
            unclaimed,
            unmatched,
            projectile_hits,
            projectile_in_cover,
        } = o;
        self.confirmed += confirmed;
        self.adjusted += adjusted;
        self.misses += misses;
        self.server_only += server_only;
        self.no_hit += no_hit;
        self.origin_mismatch += origin_mismatch;
        self.too_old += too_old;
        self.in_cover += in_cover;
        self.fire_rate += fire_rate;
        self.warmup += warmup;
        self.degraded += degraded;
        self.unclaimed += unclaimed;
        self.unmatched += unmatched;
        self.projectile_hits += projectile_hits;
        self.projectile_in_cover += projectile_in_cover;
    }
}

impl VerdictCounts {
    /// Claims matched to a shot and judged.
    pub fn claims(&self) -> u64 {
        self.confirmed
            + self.adjusted
            + self.misses
            + self.server_only
            + self.no_hit
            + self.origin_mismatch
            + self.too_old
            + self.in_cover
            + self.fire_rate
            + self.warmup
            + self.degraded
    }

    /// Claims on which the client's trace and the server's agreed on what was hit (the same
    /// target, in any zone, or both nothing), of those judged inside the rewind window after the
    /// warm-up, and the unmatched claims, which count as disagreements.
    pub fn agreement(&self) -> Option<f64> {
        let judged = self.claims()
            - self.too_old
            - self.in_cover
            - self.fire_rate
            - self.warmup
            - self.degraded
            + self.unmatched;
        (judged > 0).then(|| (self.confirmed + self.adjusted + self.misses) as f64 / judged as f64)
    }

    fn add(&mut self, verdict: &HitVerdict, check: ViewCheck) {
        if check == ViewCheck::Missing
            && !matches!(verdict, HitVerdict::Rejected(HitRejectReason::TooOld))
        {
            self.warmup += 1;
            return;
        }
        if check == ViewCheck::Degraded {
            self.degraded += 1;
            return;
        }
        match verdict {
            HitVerdict::Confirmed { .. } => self.confirmed += 1,
            HitVerdict::Adjusted { .. } => self.adjusted += 1,
            HitVerdict::Miss => self.misses += 1,
            HitVerdict::ServerOnly { .. } => self.server_only += 1,
            HitVerdict::Rejected(HitRejectReason::NoHit) => self.no_hit += 1,
            HitVerdict::Rejected(HitRejectReason::OriginMismatch) => self.origin_mismatch += 1,
            HitVerdict::Rejected(HitRejectReason::TooOld) => self.too_old += 1,
            HitVerdict::Rejected(HitRejectReason::TargetInCover) => self.in_cover += 1,
            HitVerdict::Rejected(HitRejectReason::FireRate) => self.fire_rate += 1,
        }
    }
}

/// Why a hit claim was rejected. Damage is always the server's own trace; a rejection says only
/// that the claim was wrong (or untrusted), for statistics and anti-cheat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitRejectReason {
    /// The shot's view time was past the rewind window.
    TooOld,
    /// The claim hit a target the server's trace did not.
    NoHit,
    /// The claim's origin was further than `netcode.claim_origin_tolerance_cm` from the
    /// server's.
    OriginMismatch,
    /// The server's trace hit a target that had been in full cover for longer than
    /// `netcode.cover_grace_ms` when the shot was processed (NETC-07): no damage.
    TargetInCover,
    /// The shot overdrew its weapon's [`crate::FireBucket`] (ACHT-02): the server's own fire
    /// path fired faster than the weapon's rate. No damage.
    FireRate,
}

/// The server's verdict on one hit claim, against its own trace of the shot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitVerdict {
    /// The same target and zone.
    Confirmed {
        target: NetEntity,
        zone: u8,
    },
    /// The same target, another zone (the server's stands).
    Adjusted {
        target: NetEntity,
        zone: u8,
        claimed_zone: u8,
    },
    /// Both traces hit no target.
    Miss,
    /// The server's trace hit a target the claim did not.
    ServerOnly {
        target: NetEntity,
        zone: u8,
    },
    Rejected(HitRejectReason),
}

impl HitVerdict {
    /// The verdict on `claim` against the server's own result for the shot: its target and zone
    /// (`None` for no target), and its origin offset from the shooter in centimetres, under
    /// `check` (the shooter's view time check).
    pub fn judge(
        claim: &ShotClaim,
        server: Option<(NetEntity, u8)>,
        server_origin_cm: [i16; 3],
        check: ViewCheck,
        tolerance_cm: f32,
    ) -> Self {
        if check == ViewCheck::TooOld {
            return HitVerdict::Rejected(HitRejectReason::TooOld);
        }
        let d2: f32 = claim
            .origin_cm
            .iter()
            .zip(server_origin_cm)
            .map(|(&c, s)| {
                let d = f32::from(c) - f32::from(s);
                d * d
            })
            .sum();
        if d2.sqrt() > tolerance_cm.max(0.0) {
            return HitVerdict::Rejected(HitRejectReason::OriginMismatch);
        }
        match (claim.target, server) {
            (None, None) => HitVerdict::Miss,
            (None, Some((target, zone))) => HitVerdict::ServerOnly { target, zone },
            (Some(c), Some((target, zone))) if c == target => {
                if claim.zone == zone {
                    HitVerdict::Confirmed { target, zone }
                } else {
                    HitVerdict::Adjusted {
                        target,
                        zone,
                        claimed_zone: claim.zone,
                    }
                }
            }
            (Some(_), _) => HitVerdict::Rejected(HitRejectReason::NoHit),
        }
    }
}

/// The cover rule's views for one server tick (NETC-07): the newest recorded tick and each tick
/// back through `netcode.cover_grace_ms`, from [`LagCompensator::cover_views`].
///
/// A target is in full cover at a tick when every ray from the eye to its sample points (each
/// of its colliders' centres, where they were then) is blocked by fixed geometry: statics,
/// including cover destroyed since, which the rewind buffer keeps. Pawns and other movers never
/// count as cover (`QueryFilter::skip_rewound`), nor do props that are not hit-relevant.
pub struct CoverViews {
    /// Index `k` is `k` ticks behind the newest.
    views: Vec<RewoundView>,
    rays: std::sync::atomic::AtomicU64,
}

impl CoverViews {
    /// Ticks covered, the newest included.
    pub fn len(&self) -> usize {
        self.views.len()
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    /// Rays cast so far, for the cost bench.
    pub fn rays(&self) -> u64 {
        self.rays.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the target made of `colliders` was in full cover from `eye` at every tick these
    /// views hold. A target with no recorded collider at some tick is not in cover then.
    pub fn in_cover(
        &self,
        physics: &PhysicsWorld,
        eye: WorldPos,
        colliders: &[ColliderHandle],
    ) -> bool {
        let Some(rewind) = physics.rewind() else {
            return false;
        };
        let live = physics.query();
        // Each collider's centre in its own frame, from its live pose.
        let centres: Vec<(ColliderHandle, euc_math::Vec3)> = colliders
            .iter()
            .filter_map(|&c| {
                let info = live.collider_info(c)?;
                let mid = info.min.offset(info.max.relative_to(info.min) * 0.5);
                Some((
                    c,
                    info.rotation
                        .inverse()
                        .rotate(mid.relative_to(info.position)),
                ))
            })
            .collect();
        if centres.is_empty() {
            return false;
        }
        let filter = QueryFilter::default().skip_rewound();
        // Newest first: a target seen at the newest tick is out of cover, which ends most checks
        // after one tick.
        self.views.iter().all(|view| {
            let at = view.view_time();
            let mut any = false;
            for (c, local) in &centres {
                let Some((pos, rot)) = rewind.pose_at(*c, at) else {
                    continue;
                };
                any = true;
                let point = pos.offset(rot.rotate(*local));
                let to = point.relative_to(eye);
                let dist = to.length();
                if !(dist.is_finite() && dist > 1e-3) {
                    return false;
                }
                self.rays.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let blocked = view
                    .raycast(&Ray::new(eye, to * (1.0 / dist), dist), &filter)
                    .is_some_and(|h| h.distance < dist - 0.01);
                if !blocked {
                    return false;
                }
            }
            any
        })
    }
}

/// Sent on the server for each client shot resolved against its claim: for gameplay's hit
/// markers and anti-cheat. Damage was already applied from the server's own trace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitResolved {
    pub shooter: ConnectionId,
    pub weapon: Entity,
    pub shot_seq: u32,
    pub claim: ShotClaim,
    pub verdict: HitVerdict,
    /// How far the shot was rewound.
    pub rewind_ms: f32,
    /// 0 for a verdict on time; for a late claim's (NETC-25 PR 2), the ticks from the claim's
    /// frame tick to the verdict's, 1 to the window `h`. A late verdict never changes damage, and anti-cheat keeps it apart
    /// from on-time ones.
    pub late_by_ticks: u32,
    /// The server's own trace of the hit, for anti-cheat's line-of-sight sampler (ACHT-05):
    /// set for a `Confirmed` or `Adjusted` hitscan hit traced in a rewound view, `None` for every
    /// other verdict. Projectiles send no `HitResolved`: they are judged where they land
    /// (NETC-07). Server-local: never sent to a client.
    pub trace: Option<HitTrace>,
}

impl euc_ecs::Event for HitResolved {}

/// The most entities in [`HitTrace::through`]. A hit out of a vehicle with more on board has no
/// trace.
pub const MAX_THROUGH: usize = 8;

/// Where the server's trace of a confirmed hit ran (ACHT-05).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitTrace {
    /// The time the verdict's rewound view stood at: the shooter's view time after NETC-06's
    /// clamps, as [`LagCompensator::view_at`] rewound to it.
    pub view: TickTime,
    pub origin: WorldPos,
    /// Where the trace hit the target.
    pub end: WorldPos,
    /// The shooter's pawn and the entity hit (the pawn, for a hit on one of its hit zones), whose
    /// colliders, and those of entities under them by `ChildOf`, do not block the line.
    pub shooter: Entity,
    pub target: Entity,
    /// What else the shot went through, and so does not block it either: the vehicle that the
    /// shooter sat in then, and who else did.
    pub through: [Option<Entity>; MAX_THROUGH],
    /// The layers the weapon's trace saw (solids only, as every bullet trace).
    pub layers: LayerMask,
}

#[derive(Clone, Copy, Debug, Default)]
struct LagEstimate {
    mean: f64,
    dev: f64,
    samples: u32,
    stats: ConnectionViewStats,
}

/// The server's lag compensation: one per server world, a resource the netcode server plugin
/// inserts. Gameplay asks it for a rewound view at a shooter's [`ShotView`].
#[derive(Debug)]
pub struct LagCompensator {
    config: LagCompensationConfig,
    estimates: BTreeMap<ConnectionId, LagEstimate>,
    stats: LagCompensationStats,
    /// Each unclaimed shot's server trace, while a soak records them (NETC-25); `None`
    /// records and allocates nothing.
    unclaimed: Option<Vec<UnclaimedShot>>,
}

/// A shot the server traced with no claim, in a soak's record (NETC-25): its shooter, tick
/// and sequence number, and whether the server's own trace hit a replicated target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnclaimedShot {
    pub conn: ConnectionId,
    pub tick: u64,
    pub shot_seq: u32,
    pub server_hit: bool,
}

impl euc_ecs::Resource for LagCompensator {}

impl LagCompensator {
    pub fn new(config: LagCompensationConfig) -> Self {
        Self {
            config,
            estimates: BTreeMap::new(),
            stats: LagCompensationStats::default(),
            unclaimed: None,
        }
    }

    /// Turns the record of unclaimed shots on or off (NETC-25, for a soak).
    pub fn set_unclaimed_record(&mut self, on: bool) {
        match (on, self.unclaimed.is_some()) {
            (true, false) => self.unclaimed = Some(Vec::new()),
            (false, true) => self.unclaimed = None,
            _ => {}
        }
    }

    /// Moves the unclaimed shots recorded since the last drain into `out`.
    pub fn drain_unclaimed(&mut self, out: &mut Vec<UnclaimedShot>) {
        if let Some(rows) = &mut self.unclaimed {
            out.append(rows);
        }
    }

    pub fn config(&self) -> &LagCompensationConfig {
        &self.config
    }

    /// `netcode.server_rewind_ms` in ticks, rounded down. Below 60 Hz it is longer, so that it
    /// favours the same round trips at every rate: 350 ms is 21 ticks at 60 Hz and 13 at 30
    /// (NETC-64).
    pub fn max_rewind_ticks(&self) -> u32 {
        crate::window_ticks(self.config.server_rewind_ms, self.config.tick_hz)
    }

    /// The window of [`Self::max_rewind_ticks`] in ms, at least `netcode.server_rewind_ms`.
    pub fn max_rewind_ms(&self) -> u32 {
        let ms = self.max_rewind_ticks() * 1000 / self.config.tick_hz.max(1);
        ms.max(self.config.server_rewind_ms)
    }

    /// The most lag a connection with `measure` can have, in ticks (see the module docs).
    pub fn ceiling_ticks(&self, measure: &ViewMeasure) -> f64 {
        let hz = f64::from(self.config.tick_hz);
        let finite = |v: f32| {
            if v.is_finite() {
                f64::from(v.max(0.0))
            } else {
                0.0
            }
        };
        let rtt_ms = finite(measure.srtt_ms) + 2.0 * finite(measure.rttvar_ms);
        let target = if measure.buffer_target_ticks.is_finite() {
            measure.buffer_target_ticks.max(0.0)
        } else {
            0.0
        };
        let lead = measure
            .arrival_lead_ticks
            .filter(|l| l.is_finite())
            .unwrap_or(target)
            .clamp(0.0, target + 1.0);
        let ceiling = (rtt_ms + finite(self.config.interp_delay_max_ms)) * hz / 1000.0
            + lead
            + f64::from(self.config.view_slack_ticks);
        ceiling.max(1.0)
    }

    /// Checks one connection's view time for the frame taken for `tick` (`None` when the frame
    /// carried none), against `measure`, and returns the time its shots rewind to. Once a tick
    /// per connection, in the take; it updates the connection's lag estimate and counts.
    pub fn observe(
        &mut self,
        conn: ConnectionId,
        tick: u64,
        claimed: Option<TickTime>,
        measure: &ViewMeasure,
        synthesized: bool,
    ) -> ShotView {
        let now = tick as f64;
        let ceiling = self.ceiling_ticks(measure);
        let window = f64::from(self.max_rewind_ticks()).max(1.0);
        let mut e = self.estimates.get(&conn).copied().unwrap_or_default();
        e.stats.ceiling_ticks = ceiling;
        let warm = e.samples >= VIEW_WARMUP_SAMPLES;
        let lag = match claimed {
            Some(c) => Some(now - c.as_ticks_f64()),
            None if warm => Some(e.mean),
            None => None,
        };
        let Some(lag) = lag else {
            self.stats.missing += 1;
            e.stats.missing += 1;
            self.estimates.insert(conn, e);
            return ShotView {
                view: TickTime::new(tick.saturating_sub(1), 0.0),
                check: ViewCheck::Missing,
                synthesized,
            };
        };
        let (mut low, mut high) = (1.0, ceiling);
        if warm {
            let band = f64::from(self.config.view_deviation_k) * e.dev
                + f64::from(self.config.view_slack_ticks);
            low = (e.mean - band).max(1.0);
            high = (e.mean + band).min(ceiling).max(low);
        }
        let mut kept = if lag.is_finite() {
            lag.clamp(low, high)
        } else {
            low
        };
        let clamped = kept != lag;
        if claimed.is_some() {
            self.stats.observed += 1;
            e.stats.observed += 1;
            if clamped {
                self.stats.clamped += 1;
                e.stats.clamped += 1;
                if lag > ceiling {
                    self.stats.ceiling_clamped += 1;
                    e.stats.ceiling_clamped += 1;
                }
            }
            // The estimate follows the kept lag, so a lie moves it a band at a time at most
            // and never past the ceiling. A plain average while warming up.
            e.samples = e.samples.saturating_add(1);
            if e.samples <= VIEW_WARMUP_SAMPLES {
                let n = f64::from(e.samples);
                e.dev += ((kept - e.mean).abs() - e.dev) / n;
                e.mean += (kept - e.mean) / n;
            } else {
                e.dev += ((kept - e.mean).abs() - e.dev) * DEV_GAIN;
                e.mean += (kept - e.mean) * MEAN_GAIN;
            }
        } else {
            self.stats.missing += 1;
            e.stats.missing += 1;
        }
        let too_old = kept > window;
        if too_old {
            kept = window;
            self.stats.too_old += 1;
            e.stats.too_old += 1;
        }
        let flagged = if clamped || too_old { 1.0 } else { 0.0 };
        e.stats.recent_clamp_rate +=
            (flagged - e.stats.recent_clamp_rate) / self.config.tick_hz.max(1) as f32;
        self.estimates.insert(conn, e);
        ShotView {
            view: TickTime::from_ticks_f64(now - kept),
            check: match claimed {
                _ if too_old => ViewCheck::TooOld,
                None => ViewCheck::Estimated,
                Some(claimed) if clamped => ViewCheck::Clamped { claimed },
                Some(_) => ViewCheck::Accepted,
            },
            synthesized,
        }
    }

    /// Keeps the estimates of the connections `keep` names and drops the rest (those that left).
    pub fn retain(&mut self, mut keep: impl FnMut(ConnectionId) -> bool) {
        self.estimates.retain(|c, _| keep(*c));
    }

    /// A connection's lag estimate in ticks, `(average, mean deviation, samples)`.
    pub fn lag_estimate(&self, conn: ConnectionId) -> Option<(f64, f64, u32)> {
        self.estimates
            .get(&conn)
            .map(|e| (e.mean, e.dev, e.samples))
    }

    /// One connection's counts, for anti-cheat.
    pub fn connection_stats(&self, conn: ConnectionId) -> Option<ConnectionViewStats> {
        self.estimates.get(&conn).map(|e| e.stats)
    }

    /// Counts a client's firing step checked against `shot`.
    pub fn note_shot(&mut self, conn: ConnectionId, shot: &ShotView) {
        if let Some(e) = self.estimates.get_mut(&conn) {
            e.stats.shots += 1;
            if shot.synthesized {
                e.stats.synthesized_shots += 1;
            }
        }
    }

    /// The hit-relevant colliders where they were at `view` (a server tick), and the rest of
    /// the world as it is, while the systems for `tick` run (before its physics step). Refuses a
    /// world without rewind history (`physics.rewind_ticks` 0), a time outside its window or
    /// after `tick − 1`, and a time a static dropped from the window would have changed
    /// ([`NetcodeError::DegradedView`], ACHT-17).
    pub fn view_at(
        &mut self,
        physics: &PhysicsWorld,
        tick: u64,
        view: TickTime,
    ) -> Result<RewoundView, NetcodeError> {
        let back = tick.saturating_sub(1) as f64 - view.as_ticks_f64();
        self.view_rewound(physics, back, view.tick, tick)
    }

    /// The time [`Self::view_at`] rewinds to for `view` while the systems for `tick` run: `view`
    /// measured back from the newest tick physics recorded. `None` without rewind history.
    pub fn rewound_time(physics: &PhysicsWorld, tick: u64, view: TickTime) -> Option<TickTime> {
        let newest = physics.rewind()?.newest_tick() as f64;
        let back = tick.saturating_sub(1) as f64 - view.as_ticks_f64();
        Some(TickTime::from_ticks_f64(newest - back))
    }

    /// The hit-relevant colliders `back` ticks (fractional) behind the newest tick physics
    /// recorded, and the rest of the world as it is: a projectile's view at each step, with the
    /// rewind its shot was fired with (NETC-07). The same refusals as [`Self::view_at`].
    pub fn view_back(
        &mut self,
        physics: &PhysicsWorld,
        back: f64,
    ) -> Result<RewoundView, NetcodeError> {
        let newest = physics.rewind().map_or(0, |r| r.newest_tick());
        let view_tick = (newest as f64 - back).floor().max(0.0) as u64;
        self.view_rewound(physics, back, view_tick, newest + 1)
    }

    fn view_rewound(
        &mut self,
        physics: &PhysicsWorld,
        back: f64,
        view_tick: u64,
        now: u64,
    ) -> Result<RewoundView, NetcodeError> {
        let Some(rewind) = physics.rewind() else {
            self.stats.view_failures += 1;
            return Err(NetcodeError::NoRewind);
        };
        let at = rewind.newest_tick() as f64 - back;
        let max_ticks = self.max_rewind_ticks();
        let out = || NetcodeError::OutsideRewindWindow {
            view_tick,
            now,
            max_ticks,
        };
        if !(back >= 0.0 && at >= rewind.oldest_tick() as f64) {
            self.stats.view_failures += 1;
            return Err(out());
        }
        let at = TickTime::from_ticks_f64(at);
        // ACHT-17: a view that would miss a dropped static is refused, not judged through, so a
        // wall removed with enough others to push it out of the window cannot be shot through.
        if rewind.misses_dropped_static(at) {
            self.stats.degraded += 1;
            return Err(NetcodeError::DegradedView { view_tick });
        }
        match rewind.view_at(&physics.query(), at) {
            Ok(v) => {
                self.stats.views += 1;
                Ok(v)
            }
            Err(_) => {
                self.stats.view_failures += 1;
                Err(out())
            }
        }
    }

    /// The cover rule's grace in ticks, rounded; 0 when the rule is off.
    pub fn cover_ticks(&self) -> u32 {
        ((f64::from(self.config.cover_grace_ms) * f64::from(self.config.tick_hz)) / 1000.0).round()
            as u32
    }

    /// Whether the cover rule looks at a shot rewound `back` ticks: the rule is on and the
    /// shot is older than the grace (a target cannot have been in cover longer than the shot is
    /// old, since the shooter saw it).
    pub fn cover_applies(&self, back: f64) -> bool {
        let grace = self.cover_ticks();
        grace > 0 && back > f64::from(grace)
    }

    /// The views the cover rule checks this tick: one for each tick from the newest recorded
    /// back through the grace. Built once a tick and shared by every shot (NETC-07). `None`
    /// with the rule off or no rewind history.
    pub fn cover_views(&mut self, physics: &PhysicsWorld) -> Option<CoverViews> {
        let grace = self.cover_ticks();
        if grace == 0 {
            return None;
        }
        let rewind = physics.rewind()?;
        let newest = rewind.newest_tick();
        let oldest = rewind.oldest_tick();
        let statics = physics.query();
        let views: Vec<RewoundView> = (0..=u64::from(grace))
            .map_while(|k| newest.checked_sub(k).filter(|t| *t >= oldest))
            .filter_map(|t| {
                let at = TickTime::new(t, 0.0);
                let view = rewind.view_at(&statics, at).ok()?;
                self.stats.degraded += u64::from(rewind.misses_dropped_static(at));
                Some(view)
            })
            .collect();
        self.stats.views += views.len() as u64;
        (!views.is_empty()).then_some(CoverViews {
            views,
            rays: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Counts a projectile's hit on a target from `conn` (NETC-07): applied, or refused by the
    /// cover rule.
    pub fn note_projectile_hit(&mut self, conn: ConnectionId, in_cover: bool) {
        let bump = |v: &mut VerdictCounts| {
            if in_cover {
                v.projectile_in_cover += 1;
            } else {
                v.projectile_hits += 1;
            }
        };
        bump(&mut self.stats.verdicts);
        if let Some(e) = self.estimates.get_mut(&conn) {
            bump(&mut e.stats.verdicts);
        }
    }

    /// Counts a verdict on one of `conn`'s claims.
    ///
    /// A claim judged under `ViewCheck::Missing` (before the warm-up, traced live) is counted
    /// as `warmup` only, and one under `ViewCheck::Degraded` (ACHT-17) as `degraded` only.
    pub fn note_verdict(&mut self, conn: ConnectionId, verdict: &HitVerdict, check: ViewCheck) {
        self.stats.verdicts.add(verdict, check);
        if let Some(e) = self.estimates.get_mut(&conn) {
            e.stats.verdicts.add(verdict, check);
        }
    }

    /// Counts `n` of `conn`'s claims that matched no shot the server fired.
    pub fn note_unmatched(&mut self, conn: ConnectionId, n: u64) {
        self.stats.verdicts.unmatched += n;
        if let Some(e) = self.estimates.get_mut(&conn) {
            e.stats.verdicts.unmatched += n;
        }
    }

    /// Counts a shot of `conn`'s the server traced with no claim.
    pub fn note_unclaimed(&mut self, conn: ConnectionId) {
        self.stats.verdicts.unclaimed += 1;
        if let Some(e) = self.estimates.get_mut(&conn) {
            e.stats.verdicts.unclaimed += 1;
        }
    }

    /// [`Self::note_unclaimed`], and the shot's server trace while a soak records them.
    pub fn note_unclaimed_shot(
        &mut self,
        conn: ConnectionId,
        tick: u64,
        shot_seq: u32,
        server_hit: bool,
    ) {
        self.note_unclaimed(conn);
        if let Some(rows) = &mut self.unclaimed {
            rows.push(UnclaimedShot {
                conn,
                tick,
                shot_seq,
                server_hit,
            });
        }
    }

    /// Counts a late claim matched to `conn`'s shot and judged `verdict` under `check`, `delay`
    /// ticks after the shot (NETC-25 PR 2). A shot traced with no claim (`unclaimed`) leaves
    /// that count; an overdrawn shot (`Rejected(FireRate)`) never entered it. A verdict that
    /// agrees is counted in [`LateClaimCounts::agreed`] only; any other in [`VerdictCounts`] as
    /// on time.
    pub fn note_late_verdict(
        &mut self,
        conn: ConnectionId,
        verdict: &HitVerdict,
        check: ViewCheck,
        delay: u64,
    ) {
        let overdrawn = matches!(verdict, HitVerdict::Rejected(HitRejectReason::FireRate));
        let agreed = matches!(
            verdict,
            HitVerdict::Confirmed { .. } | HitVerdict::Adjusted { .. } | HitVerdict::Miss
        );
        let bump = |v: &mut VerdictCounts, l: &mut LateClaimCounts| {
            if !overdrawn {
                v.unclaimed = v.unclaimed.saturating_sub(1);
            }
            if agreed {
                l.agreed += 1;
            } else {
                v.add(verdict, check);
            }
            if overdrawn {
                l.fire_rate += 1;
            }
            l.matched += 1;
            l.delay_ticks[(delay as usize).min(LATE_DELAY_BUCKETS - 1)] += 1;
        };
        bump(&mut self.stats.verdicts, &mut self.stats.late_claims);
        if let Some(e) = self.estimates.get_mut(&conn) {
            bump(&mut e.stats.verdicts, &mut e.stats.late_claims);
        }
    }

    /// Counts a late claim of `conn`'s that got no verdict (NETC-25 PR 2): an unmatched one in
    /// [`VerdictCounts::unmatched`] too, as on time. `overflow` when a full queue let it go.
    pub fn note_late_claim(&mut self, conn: ConnectionId, fate: LateClaimFate, overflow: bool) {
        let bump = |v: &mut VerdictCounts, l: &mut LateClaimCounts| {
            match fate {
                LateClaimFate::Expired => l.expired += 1,
                LateClaimFate::Unmatched => {
                    l.unmatched += 1;
                    v.unmatched += 1;
                }
                LateClaimFate::Duplicate => l.duplicate += 1,
            }
            if overflow {
                l.overflow += 1;
            }
        };
        bump(&mut self.stats.verdicts, &mut self.stats.late_claims);
        if let Some(e) = self.estimates.get_mut(&conn) {
            bump(&mut e.stats.verdicts, &mut e.stats.late_claims);
        }
    }

    /// Counts a client's firing step traced in the live world.
    pub fn note_live_fallback(&mut self) {
        self.stats.live_fallbacks += 1;
    }

    /// Counts a tick that a passenger could not shoot from the vehicle as they saw it, for want of
    /// a record of it then.
    pub fn note_seat_unseen(&mut self) {
        self.stats.seats_unseen += 1;
    }

    /// Counts a firing step whose hits carry no trace.
    pub fn note_untraced(&mut self) {
        self.stats.untraced += 1;
    }

    pub fn stats(&self) -> LagCompensationStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> ConnectionId {
        ConnectionId(1)
    }

    fn at(ticks: f64) -> Option<TickTime> {
        Some(TickTime::from_ticks_f64(ticks))
    }

    /// A 200 ms round trip: a ceiling of 20 ticks, inside the 21-tick window.
    fn far() -> ViewMeasure {
        ViewMeasure {
            srtt_ms: 200.0,
            rttvar_ms: 0.0,
            arrival_lead_ticks: Some(1.0),
            buffer_target_ticks: 1.0,
        }
    }

    /// A 50 ms round trip: (50 + 2·5 + 100) ms is 9.6 ticks, + 1 lead + 1 slack = 11.6.
    fn near() -> ViewMeasure {
        ViewMeasure {
            srtt_ms: 50.0,
            rttvar_ms: 5.0,
            arrival_lead_ticks: Some(1.0),
            buffer_target_ticks: 1.0,
        }
    }

    #[test]
    fn the_ceiling_comes_from_measurements_and_the_lead_is_held() {
        let lc = LagCompensator::new(LagCompensationConfig::default());
        assert!((lc.ceiling_ticks(&near()) - 11.6).abs() < 1e-9);
        // Sending 18 ticks early does not raise it: the lead is held within the target + 1.
        let early = ViewMeasure {
            arrival_lead_ticks: Some(18.0),
            ..near()
        };
        assert!((lc.ceiling_ticks(&early) - 12.6).abs() < 1e-9);
        // No margin yet: the target stands in. Nonsense measures give the floor's sense.
        let none = ViewMeasure {
            arrival_lead_ticks: None,
            ..near()
        };
        assert!((lc.ceiling_ticks(&none) - 11.6).abs() < 1e-9);
        let bad = ViewMeasure {
            srtt_ms: f32::NAN,
            rttvar_ms: -5.0,
            arrival_lead_ticks: Some(f64::INFINITY),
            buffer_target_ticks: f64::NAN,
        };
        assert!((lc.ceiling_ticks(&bad) - 7.0).abs() < 1e-9);
    }

    #[test]
    fn a_steady_lag_is_accepted_and_an_outlier_clamped() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        for tick in 1000..1100u64 {
            let v = lc.observe(conn(), tick, at(tick as f64 - 6.25), &far(), false);
            assert_eq!(v.check, ViewCheck::Accepted, "tick {tick}");
            assert!((v.view.as_ticks_f64() - (tick as f64 - 6.25)).abs() < 1e-3);
        }
        // Backtracking 8 ticks further: clamped to the band (deviation 0, slack 1 tick).
        let v = lc.observe(conn(), 1100, at(1100.0 - 14.25), &far(), false);
        assert!(matches!(v.check, ViewCheck::Clamped { .. }));
        let lag = 1100.0 - v.view.as_ticks_f64();
        assert!((lag - 7.25).abs() < 0.05, "lag {lag}");
        assert_eq!(lc.stats().clamped, 1);
        assert_eq!(lc.stats().ceiling_clamped, 0);
        // A view after the newest state is moved back to it.
        let mut fresh = LagCompensator::new(LagCompensationConfig::default());
        let v = fresh.observe(conn(), 50, at(52.0), &far(), false);
        assert!(matches!(v.check, ViewCheck::Clamped { .. }));
        assert_eq!(v.view, TickTime::new(49, 0.0));
    }

    #[test]
    fn the_largest_lag_from_connect_is_clamped_to_the_ceiling() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        for tick in 100..400u64 {
            let v = lc.observe(conn(), tick, at(tick as f64 - 15.0), &near(), false);
            assert!(matches!(v.check, ViewCheck::Clamped { .. }), "tick {tick}");
            let lag = tick as f64 - v.view.as_ticks_f64();
            assert!((lag - 11.6).abs() < 1e-3, "tick {tick}: lag {lag}");
        }
        let c = lc.connection_stats(conn()).unwrap();
        assert_eq!((c.observed, c.clamped, c.ceiling_clamped), (300, 300, 300));
        assert!(c.recent_clamp_rate > 0.99);
        assert!((lc.lag_estimate(conn()).unwrap().0 - 11.6).abs() < 1e-3);
    }

    #[test]
    fn a_slow_drift_stops_at_the_ceiling_and_shows_in_its_counts() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        let mut lag = 6.0;
        let mut kept = Vec::new();
        for tick in 1000..1000 + 60 * 30u64 {
            let v = lc.observe(conn(), tick, at(tick as f64 - lag), &near(), false);
            kept.push(tick as f64 - v.view.as_ticks_f64());
            // Half a tick a second.
            lag += 0.5 / 60.0;
        }
        assert!(kept.iter().all(|&k| k <= 11.6 + 1e-3));
        assert!(*kept.last().unwrap() > 11.5, "it reached the ceiling");
        let c = lc.connection_stats(conn()).unwrap();
        // Past 11.6 ticks from 6: the last ~19 s are over the ceiling.
        assert!(c.ceiling_clamped > 60 * 18, "{c:?}");
        assert!(c.recent_clamp_rate > 0.99, "{c:?}");
        assert_eq!(lc.connection_stats(ConnectionId(2)), None);
    }

    #[test]
    fn a_lag_past_the_window_rewinds_to_its_oldest_tick() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        // 350 ms at 60 Hz.
        assert_eq!((lc.max_rewind_ticks(), lc.max_rewind_ms()), (21, 350));
        // NETC-64: three ticks more at 30 Hz.
        let slow = LagCompensator::new(LagCompensationConfig {
            tick_hz: 30,
            ..LagCompensationConfig::default()
        });
        assert_eq!((slow.max_rewind_ticks(), slow.max_rewind_ms()), (13, 433));
        // A 300 ms round trip: a ceiling past the window.
        let very_far = ViewMeasure {
            srtt_ms: 300.0,
            ..far()
        };
        let v = lc.observe(conn(), 100, at(100.0 - 24.0), &very_far, false);
        assert_eq!(v.check, ViewCheck::TooOld);
        assert!(v.rewinds());
        assert_eq!(v.view, TickTime::new(79, 0.0));
        // ACHT-17: once its view is refused as degraded, the shot no longer rewinds.
        let d = v.degraded();
        assert_eq!((d.check, d.view), (ViewCheck::Degraded, v.view));
        assert!(!d.rewinds());
        let s = lc.stats();
        assert_eq!((s.too_old, s.observed), (1, 1));
        assert_eq!(lc.connection_stats(conn()).unwrap().too_old, 1);
    }

    #[test]
    fn a_missing_view_time_is_live_until_warm_then_estimated() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        let v = lc.observe(conn(), 100, None, &far(), true);
        assert_eq!(v.check, ViewCheck::Missing);
        assert!(!v.rewinds() && v.synthesized);
        for tick in 101..140u64 {
            lc.observe(conn(), tick, at(tick as f64 - 7.5), &far(), false);
        }
        // Dropping the presence bit after the warm-up: the average lag, rewound.
        let v = lc.observe(conn(), 140, None, &far(), false);
        assert_eq!(v.check, ViewCheck::Estimated);
        assert!(v.rewinds());
        assert!((v.view.as_ticks_f64() - 132.5).abs() < 1e-3, "{:?}", v.view);
        let c = lc.connection_stats(conn()).unwrap();
        assert_eq!((c.missing, c.observed), (2, 39));
        lc.note_shot(conn(), &v);
        lc.note_shot(
            conn(),
            &ShotView {
                synthesized: true,
                ..v
            },
        );
        let c = lc.connection_stats(conn()).unwrap();
        assert_eq!((c.shots, c.synthesized_shots), (2, 1));
    }

    #[test]
    fn the_band_follows_a_real_change_of_lag() {
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        let mut tick = 0u64;
        for _ in 0..200 {
            tick += 1;
            lc.observe(
                conn(),
                tick + 100,
                at((tick + 100) as f64 - 5.0),
                &far(),
                false,
            );
        }
        // The route gets 6 ticks longer: clamped at first, accepted within a few seconds.
        let mut first_accept = None;
        for i in 0..600 {
            tick += 1;
            let v = lc.observe(
                conn(),
                tick + 100,
                at((tick + 100) as f64 - 11.0),
                &far(),
                false,
            );
            if v.check == ViewCheck::Accepted && first_accept.is_none() {
                first_accept = Some(i);
            }
        }
        let i = first_accept.expect("the band never reached the new lag");
        assert!(i > 0 && i < 180, "accepted after {i} frames");
    }

    #[test]
    fn a_claim_is_judged_against_the_servers_own_trace() {
        let a = NetEntity::new(4, 1).unwrap();
        let b = NetEntity::new(5, 1).unwrap();
        let claim = |target, zone| ShotClaim {
            slot: 0,
            shot: 9,
            target,
            zone,
            origin_cm: [10, 160, 0],
        };
        let near = [12, 158, 30];
        let judge = |c: &ShotClaim, server, origin, check| {
            HitVerdict::judge(c, server, origin, check, 50.0)
        };
        let ok = ViewCheck::Accepted;
        assert_eq!(
            judge(&claim(Some(a), 1), Some((a, 1)), near, ok),
            HitVerdict::Confirmed { target: a, zone: 1 }
        );
        assert_eq!(
            judge(&claim(Some(a), 0), Some((a, 1)), near, ok),
            HitVerdict::Adjusted {
                target: a,
                zone: 1,
                claimed_zone: 0
            }
        );
        assert_eq!(judge(&claim(None, 0), None, near, ok), HitVerdict::Miss);
        assert_eq!(
            judge(&claim(None, 0), Some((b, 2)), near, ok),
            HitVerdict::ServerOnly { target: b, zone: 2 }
        );
        let no_hit = HitVerdict::Rejected(HitRejectReason::NoHit);
        assert_eq!(judge(&claim(Some(a), 1), Some((b, 1)), near, ok), no_hit);
        assert_eq!(judge(&claim(Some(a), 1), None, near, ok), no_hit);
        // The origin is checked first: a claim from 60 cm away is refused even when it agrees.
        assert_eq!(
            judge(&claim(Some(a), 1), Some((a, 1)), [70, 160, 0], ok),
            HitVerdict::Rejected(HitRejectReason::OriginMismatch)
        );
        // A view past the window is refused before anything else.
        assert_eq!(
            judge(
                &claim(Some(a), 1),
                Some((a, 1)),
                [999, 0, 0],
                ViewCheck::TooOld
            ),
            HitVerdict::Rejected(HitRejectReason::TooOld)
        );
        // Counted per connection and in total; agreement leaves out the too-old.
        let mut lc = LagCompensator::new(LagCompensationConfig::default());
        lc.observe(conn(), 100, at(94.0), &far(), false);
        for v in [
            HitVerdict::Confirmed { target: a, zone: 1 },
            HitVerdict::Miss,
            no_hit,
            HitVerdict::Rejected(HitRejectReason::TooOld),
        ] {
            lc.note_verdict(conn(), &v, ViewCheck::Accepted);
        }
        lc.note_unclaimed(conn());
        // A claim before the warm-up is counted apart; one matching no shot is a disagreement.
        lc.note_verdict(conn(), &no_hit, ViewCheck::Missing);
        // ACHT-17: so is a claim whose rewound view was refused as degraded, whatever its verdict.
        lc.note_verdict(conn(), &no_hit, ViewCheck::Degraded);
        lc.note_verdict(conn(), &HitVerdict::Miss, ViewCheck::Degraded);
        lc.note_unmatched(conn(), 1);
        let v = lc.connection_stats(conn()).unwrap().verdicts;
        assert_eq!(
            (v.confirmed, v.misses, v.no_hit, v.too_old, v.unclaimed),
            (1, 1, 1, 1, 1)
        );
        assert_eq!((v.warmup, v.degraded, v.unmatched), (1, 2, 1));
        assert_eq!(v.claims(), 7);
        assert!((v.agreement().unwrap() - 2.0 / 4.0).abs() < 1e-9);
        assert_eq!(lc.stats().verdicts, v);
        // A sum over connections keeps every count, `degraded` among them.
        let mut twice = v;
        twice += v;
        assert_eq!((twice.degraded, twice.warmup, twice.claims()), (4, 2, 14));
    }
}
