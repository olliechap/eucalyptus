//! The kernel plugin: poll in `NetReceive`, flush in `NetSend`.

use std::sync::{Arc, Mutex};

use euc_kernel::{App, EnginePlugin, FramePhase};

use crate::{Endpoint, NetInstant, TransportEvents};

/// Which clock the plugin passes to the endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetClock {
    /// Microseconds since the Unix epoch, as connect tokens expect.
    Wall,
    /// `start` plus the sum of frame times, for headless and deterministic runs.
    Simulated { start: NetInstant },
}

/// Polls an endpoint before simulation and flushes it after. The game reads `events` in its
/// tick and sends through the endpoint's connections.
pub struct TransportPlugin {
    endpoint: Arc<Mutex<Endpoint>>,
    events: Arc<Mutex<TransportEvents>>,
    clock: NetClock,
    /// The time of the newest poll.
    time: Arc<Mutex<NetInstant>>,
}

/// The plugin's name in the kernel.
pub const TRANSPORT_PLUGIN: &str = "euc.transport";

impl TransportPlugin {
    pub fn new(
        endpoint: Arc<Mutex<Endpoint>>,
        events: Arc<Mutex<TransportEvents>>,
        clock: NetClock,
    ) -> Self {
        let time = Arc::new(Mutex::new(match clock {
            NetClock::Wall => NetInstant::now(),
            NetClock::Simulated { start } => start,
        }));
        Self {
            endpoint,
            events,
            clock,
            time,
        }
    }

    /// The time the plugin passed to the newest `poll` (this frame's, once `transport.poll` has
    /// run), on the endpoint's clock. Netcode's server reads it to put each input's
    /// `received_at` on the tick grid (NETC-13).
    pub fn poll_time(&self) -> Arc<Mutex<NetInstant>> {
        Arc::clone(&self.time)
    }
}

impl EnginePlugin for TransportPlugin {
    fn name(&self) -> &'static str {
        TRANSPORT_PLUGIN
    }

    fn build(&self, app: &mut App) {
        let time = Arc::clone(&self.time);
        let clock = self.clock;
        let (endpoint, events, now) = (
            Arc::clone(&self.endpoint),
            Arc::clone(&self.events),
            Arc::clone(&time),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            0,
            "transport.poll",
            move |ctx| {
                let Ok(mut now) = now.lock() else {
                    return;
                };
                *now = match clock {
                    NetClock::Wall => NetInstant::now(),
                    NetClock::Simulated { .. } => {
                        now.add_micros((ctx.frame.dt.max(0.0) * 1e6) as u64)
                    }
                };
                // A poisoned lock means a panic elsewhere this frame; skip the poll.
                let (Ok(mut endpoint), Ok(mut events)) = (endpoint.lock(), events.lock()) else {
                    return;
                };
                if let Err(e) = endpoint.poll(*now, &mut events) {
                    tracing::warn!("transport poll failed: {e}");
                }
            },
        );
        let (endpoint, now) = (Arc::clone(&self.endpoint), time);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetSend,
            0,
            "transport.flush",
            move |_| {
                let (Ok(now), Ok(mut endpoint)) = (now.lock(), endpoint.lock()) else {
                    return;
                };
                if let Err(e) = endpoint.flush(*now) {
                    tracing::warn!("transport flush failed: {e}");
                }
            },
        );
    }
}
