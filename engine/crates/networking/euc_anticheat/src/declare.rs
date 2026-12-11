//! The player's aim-assist choices, declared to the server (ACHT-21), filed by the #983 review
//! (`reviews/p4m-pr983-review.md`, ruling 1 and condition 5).
//!
//! The player's tier (`input.aim_assist.tier`) and gyro toggle (`input.aim_assist.gyro`) are
//! theirs to choose, so the server cannot know them; before ACHT-21 the [`crate::AimAssistAuditor`]
//! accepted any tier the mode allows on every frame, and a client could hop tiers frame by frame
//! (`Off` while flicking away, `High` while tracking). Now the client declares them once a
//! session and on change, in an [`AimAssistDeclaration`], a reliable `ToServer` RPC, and the
//! auditor recomputes each frame at the tier and toggle declared for that frame's tick.
//!
//! - **On the client**, an [`AssistDeclarer`] per session sits between the player's settings and
//!   the client's `AimAssistRunner`: the first tick it sees goes out at once, and a change goes
//!   out no sooner than `anticheat.assist_declare_interval_s` after the one before. Until it goes
//!   out, the runner keeps the tier and toggle last declared, so every frame is computed at
//!   what the server was told. Each declaration names the first frame tick it applies to.
//! - **On the wire**, replication's RPC limit, [`AimAssistDeclaration::MAX_PER_SECOND`] (4, the
//!   most the shortest interval sends), refuses a flood before the auditor sees it.
//! - **On the server**, the auditor reads replication's [`euc_replication::RpcInbox`] each tick.
//!   A declaration whose first tick comes sooner than the interval after the last one it took is
//!   refused (`ASSIST_DECLARE_RATE`, `Info`), so a client cannot hop faster by declaring; the
//!   interval is counted in the client's own frame ticks, so network clumping never trips it. A
//!   change of tier or toggle after the first declaration is counted in
//!   [`crate::AssistAuditStats::tier_changes`].
//!
//! [`register_assist_declaration`] registers the RPC; both ends call it at the same point.

use euc_ecs::World;
use euc_input::{AimAssistSettings, AssistTier};
use euc_replication::{rpc, ReplicationRegistryBuilder, RpcRejectReason};
use euc_transport::{ConnectionId, NetCodec};

/// The player's aim-assist choices, from frame tick `from_tick` on: to the server, reliable.
#[rpc(to_server, reliable, max_per_second = 4)]
#[derive(NetCodec, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AimAssistDeclaration {
    /// The first frame tick the client's assist runs with these choices.
    pub from_tick: u64,
    /// The player's [`AssistTier`], weakest first: 0 `Off` to 3 `High` ([`tier_code`]).
    #[net(range = 0..=3)]
    pub tier: u8,
    /// `input.aim_assist.gyro`: whether gyro look gets assist.
    pub gyro: bool,
}

/// Netcode's highest wire tick (2^53): a declaration from past it is refused.
const MAX_FROM_TICK: u64 = 1 << 53;

impl AimAssistDeclaration {
    /// The declared tier.
    pub fn assist_tier(&self) -> AssistTier {
        match self.tier {
            0 => AssistTier::Off,
            1 => AssistTier::Low,
            2 => AssistTier::Standard,
            _ => AssistTier::High,
        }
    }
}

/// `tier` as [`AimAssistDeclaration::tier`] carries it.
pub fn tier_code(tier: AssistTier) -> u8 {
    match tier {
        AssistTier::Off => 0,
        AssistTier::Low => 1,
        AssistTier::Standard => 2,
        AssistTier::High => 3,
    }
}

/// Registers [`AimAssistDeclaration`] with its validator, which refuses a first tick past the
/// wire's. Both ends call it at the same point, so their registries agree.
pub fn register_assist_declaration(
    b: &mut ReplicationRegistryBuilder,
) -> Result<(), euc_replication::RegistryError> {
    b.register_rpc_validated::<AimAssistDeclaration>(
        |_: ConnectionId, rpc: &AimAssistDeclaration, _: &World| -> Result<(), RpcRejectReason> {
            if rpc.from_tick >= MAX_FROM_TICK {
                return Err(RpcRejectReason::Invalid(
                    "anticheat: aim assist declared past the wire's ticks",
                ));
            }
            Ok(())
        },
    )
}

/// Ticks in `seconds` at `tick_rate`, at least 1: the interval both ends count.
pub(crate) fn interval_ticks(seconds: f32, tick_rate: u32) -> u64 {
    let s = if seconds.is_finite() {
        seconds.clamp(MIN_INTERVAL_S, MAX_INTERVAL_S)
    } else {
        DEFAULT_INTERVAL_S
    };
    ((f64::from(s) * f64::from(tick_rate.max(1))).ceil() as u64).max(1)
}

/// `anticheat.assist_declare_interval_s`: its default and range.
pub const DEFAULT_INTERVAL_S: f32 = 1.0;
const MIN_INTERVAL_S: f32 = 0.25;
const MAX_INTERVAL_S: f32 = 10.0;

/// The client's side of the declaration, one per session: see the module docs.
#[derive(Clone, Debug)]
pub struct AssistDeclarer {
    interval_ticks: u64,
    /// The last declaration sent.
    sent: Option<AimAssistDeclaration>,
}

impl AssistDeclarer {
    /// `interval_s` is `anticheat.assist_declare_interval_s` (0.25 to 10 s), `tick_rate` the
    /// server's.
    pub fn new(interval_s: f32, tick_rate: u32) -> Self {
        Self {
            interval_ticks: interval_ticks(interval_s, tick_rate),
            sent: None,
        }
    }

    /// Called each tick before the client's assist runs on the frame for `tick`, with the
    /// player's own `settings`. Sets their tier and toggle to the ones declared for this tick,
    /// which the client's runner must use, and returns a declaration to send when one goes out
    /// from this tick: the first tick of the session, and a change once the interval since the
    /// last has passed. A change sooner waits, and the latest choice goes out then.
    pub fn apply(
        &mut self,
        tick: u64,
        settings: &mut AimAssistSettings,
    ) -> Option<AimAssistDeclaration> {
        let wanted = AimAssistDeclaration {
            from_tick: tick,
            tier: tier_code(settings.tier),
            gyro: settings.gyro,
        };
        let out = match self.sent {
            None => Some(wanted),
            Some(last) if (last.tier, last.gyro) == (wanted.tier, wanted.gyro) => None,
            Some(last) if tick >= last.from_tick.saturating_add(self.interval_ticks) => {
                Some(wanted)
            }
            Some(_) => None,
        };
        if let Some(d) = out {
            self.sent = Some(d);
        }
        if let Some(in_force) = self.sent {
            settings.tier = in_force.assist_tier();
            settings.gyro = in_force.gyro;
        }
        out
    }

    /// The last declaration sent, if any.
    pub fn declared(&self) -> Option<AimAssistDeclaration> {
        self.sent
    }
}
