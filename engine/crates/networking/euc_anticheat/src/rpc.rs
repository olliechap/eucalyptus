//! The RPC rejection counter (ACHT-04): replication's RPC refusals, turned into `Rpc`
//! violations.
//!
//! Replication has already done the per-packet work (REPL-05): an RPC with an unknown id, the
//! wrong direction, an oversize or malformed payload is a protocol error that disconnects the
//! client; a token bucket per connection and `ToServer` RPC limits the rate; each RPC's
//! validator checks its arguments. It counts every refusal per client in
//! [`RpcRejections::totals`]. This counter diffs those totals each tick (not the per-tick list,
//! which stops at 16 per connection under exactly the flood being measured) and reports, per
//! connection:
//!
//! - a protocol error: `RPC_PROTOCOL`, `Info` (the client is already gone, and a mismatched or
//!   buggy build makes the same errors; build mismatch is integrity's job). Replication drops
//!   the client in the same receive, so this reads the totals of the connections in
//!   [`InspectCtx::left`] as well before it forgets them;
//! - rate-limit refusals, once at least `anticheat.rpc_rate_strikes` land in the strike window:
//!   `RPC_RATE`, `Info` (an honest client's own limiter keeps it under the server's);
//! - a validator's refusal: `RPC_INVALID`, `Info`.
//!
//! An event carries counts and a reason code only, never the RPC's argument bytes: a `Chat`
//! flood puts no chat text into a case. It shares replication's buckets and counts instead of
//! keeping its own, and the scheduler rate-limits its events.

use std::collections::BTreeMap;

use euc_replication::{RpcRejectionTotals, RpcRejections};
use euc_transport::ConnectionId;

use crate::input::Window;
use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of `Rpc` events.
pub mod rpc_codes {
    /// An RPC that broke the protocol; the client was disconnected.
    pub const RPC_PROTOCOL: u16 = 1;
    /// RPCs over their rate limit, sustained.
    pub const RPC_RATE: u16 = 2;
    /// An RPC its validator refused.
    pub const RPC_INVALID: u16 = 3;
}
use rpc_codes::*;

/// The RPC counter's thresholds: `anticheat.*` settings rows, read by
/// [`crate::AntiCheatSettings::rpc_thresholds`]. The defaults are the rows' defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RpcThresholds {
    /// `anticheat.strike_window_s`.
    pub strike_window_s: f32,
    /// `anticheat.rpc_rate_strikes`.
    pub rate_strikes: u32,
}

impl Default for RpcThresholds {
    fn default() -> Self {
        crate::AntiCheatSettings::default().rpc_thresholds()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Conn {
    /// The totals at the last tick.
    seen: RpcRejectionTotals,
    rate: Window,
}

/// See the module docs.
#[derive(Debug, Default)]
pub struct RpcRejectionCounter {
    thresholds: RpcThresholds,
    conns: BTreeMap<ConnectionId, Conn>,
}

fn event(conn: ConnectionId, tick: u64, code: u16, observed: f32, limit: f32) -> ViolationEvent {
    ViolationEvent {
        at_tick: tick,
        subject: SubjectId::Connection(conn.0),
        kind: ViolationKind::Rpc,
        severity: Severity::Info,
        detail: ViolationDetail {
            code,
            observed,
            limit,
            suppressed: 0,
        },
    }
}

impl RpcRejectionCounter {
    pub fn new(thresholds: RpcThresholds) -> Self {
        Self {
            thresholds,
            conns: BTreeMap::new(),
        }
    }

    pub fn thresholds(&self) -> &RpcThresholds {
        &self.thresholds
    }

    /// Connections it keeps state for.
    pub fn connections(&self) -> usize {
        self.conns.len()
    }
}

impl ServerValidator for RpcRejectionCounter {
    fn name(&self) -> &'static str {
        "anticheat.rpc"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        if let Some(rejections) = ctx.world.resource::<RpcRejections>() {
            let tick = ctx.tick;
            let window = ctx.ticks(self.thresholds.strike_window_s);
            let strikes = u64::from(self.thresholds.rate_strikes.max(1));
            // Connections in id order, so the events come out in a fixed order. A client that
            // left this tick is still in the totals (replication prunes them at its next
            // receive): its last refusals count too, above all the protocol error replication
            // disconnected it for in the same receive.
            for (&conn, &now) in rejections.totals() {
                if ctx.connected.binary_search(&conn).is_err()
                    && ctx.left.binary_search(&conn).is_err()
                {
                    continue;
                }
                let c = self.conns.entry(conn).or_default();
                let before = std::mem::replace(&mut c.seen, now);
                let protocol = now.protocol.saturating_sub(before.protocol);
                let rate = now.rate_limited.saturating_sub(before.rate_limited);
                let invalid = now.invalid.saturating_sub(before.invalid);
                if protocol > 0 {
                    out.push(event(conn, tick, RPC_PROTOCOL, protocol as f32, 0.0));
                }
                if rate > 0 {
                    let n = c.rate.add(tick, window, rate);
                    if n >= strikes {
                        out.push(event(conn, tick, RPC_RATE, n as f32, strikes as f32));
                    }
                }
                if invalid > 0 {
                    out.push(event(conn, tick, RPC_INVALID, invalid as f32, 0.0));
                }
            }
        }
        // Then forget the ones that left.
        if !ctx.left.is_empty() || self.conns.len() > ctx.connected.len() {
            self.conns
                .retain(|c, _| ctx.connected.binary_search(c).is_ok());
        }
    }
}
