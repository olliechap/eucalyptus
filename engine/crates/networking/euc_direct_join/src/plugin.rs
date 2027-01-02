//! The desk in a server's frame.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_platform::joining::{StoreMessages, TicketChecks};
use euc_transport::{Endpoint, NetInstant, TransportEvents, TRANSPORT_PLUGIN};

use crate::{DeskNews, JoinDesk};

/// The plugin's name in the kernel.
pub const DIRECT_JOIN_PLUGIN: &str = "euc.direct_join";
/// Right after transport's poll (0), before anything reads who connected (5 and on).
const ADMIT_ORDER: i32 = 1;

/// Runs [`JoinDesk::admit_events`] after every poll, before any other part of the server sees the
/// events. The store stays on the thread that started it, so the server's own loop pumps it, and
/// then the desk with [`DeskHandle::pump`]: once a tick, in `DedicatedServerHost::run`'s
/// `on_tick`.
pub struct DirectJoinPlugin {
    events: Arc<Mutex<TransportEvents>>,
    desk: DeskHandle,
}

/// The running desk. Clones are the same desk.
#[derive(Clone)]
pub struct DeskHandle {
    desk: Arc<Mutex<JoinDesk>>,
    endpoint: Arc<Mutex<Endpoint>>,
    poll_time: Arc<Mutex<NetInstant>>,
}

impl DeskHandle {
    /// The desk, to ban or to change its limits. Hold it for a moment.
    pub fn desk(&self) -> MutexGuard<'_, JoinDesk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// [`JoinDesk::pump`], after the store's own pump, at the time of the server's last poll.
    pub fn pump<S: StoreMessages + TicketChecks>(&self, store: &mut S, news: &mut Vec<DeskNews>) {
        let now = *self
            .poll_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // The order the plugin locks in: the endpoint, then the desk.
        let Ok(mut endpoint) = self.endpoint.lock() else {
            return;
        };
        self.desk().pump(store, &mut endpoint, now, news);
    }
}

impl DirectJoinPlugin {
    /// Over the endpoint, events and poll time of the server's host. The endpoint was made with
    /// this desk's key and [`JoinDesk::public_address`].
    pub fn new(
        endpoint: Arc<Mutex<Endpoint>>,
        events: Arc<Mutex<TransportEvents>>,
        poll_time: Arc<Mutex<NetInstant>>,
        desk: JoinDesk,
    ) -> Self {
        Self {
            events,
            desk: DeskHandle {
                desk: Arc::new(Mutex::new(desk)),
                endpoint,
                poll_time,
            },
        }
    }

    pub fn handle(&self) -> DeskHandle {
        self.desk.clone()
    }
}

impl EnginePlugin for DirectJoinPlugin {
    fn name(&self) -> &'static str {
        DIRECT_JOIN_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[TRANSPORT_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        let (events, handle) = (Arc::clone(&self.events), self.desk.clone());
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            ADMIT_ORDER,
            "direct_join.admit",
            move |_| {
                // A poisoned lock is a panic elsewhere this frame; the other plugins stop too.
                let (Ok(mut endpoint), Ok(mut events)) = (handle.endpoint.lock(), events.lock())
                else {
                    return;
                };
                handle.desk().admit_events(&mut endpoint, &mut events);
            },
        );
    }
}
