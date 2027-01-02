//! The relay in a server's frame.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_kernel::{App, EnginePlugin, FramePhase};
use euc_transport::{Endpoint, NetInstant, TransportEvents, TRANSPORT_PLUGIN};

use crate::{VoiceChannels, VoiceError, VoiceRelay, VoiceRelayConfig};

/// The plugin's name in the kernel.
pub const VOICE_PLUGIN: &str = "euc.voice";
/// After transport's poll (0) and everything that says who is in the match (10 to 30).
const RECEIVE_ORDER: i32 = 40;

/// The running relay, for the game's rules. Clones are the same relay.
#[derive(Clone)]
pub struct VoiceHandle(Arc<Mutex<VoiceRelay>>);

impl VoiceHandle {
    /// The relay. Hold it for a moment, in the tick: the server's receive waits for it.
    pub fn relay(&self) -> MutexGuard<'_, VoiceRelay> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs a [`VoiceRelay`] after the endpoint is polled. What the game changes in its tick is
/// sent in the next frame.
pub struct VoiceServerPlugin {
    endpoint: Arc<Mutex<Endpoint>>,
    events: Arc<Mutex<TransportEvents>>,
    poll_time: Arc<Mutex<NetInstant>>,
    relay: VoiceHandle,
}

impl VoiceServerPlugin {
    /// Over the endpoint and events the transport plugin was given, and its
    /// [`euc_transport::TransportPlugin::poll_time`]. Fails when the endpoint's layout has no
    /// voice channels ([`crate::voice_channels`]).
    pub fn new(
        endpoint: Arc<Mutex<Endpoint>>,
        events: Arc<Mutex<TransportEvents>>,
        poll_time: Arc<Mutex<NetInstant>>,
        config: VoiceRelayConfig,
    ) -> Result<Self, VoiceError> {
        let channels = {
            let endpoint = endpoint.lock().unwrap_or_else(PoisonError::into_inner);
            VoiceChannels::from_layout(endpoint.layout())?
        };
        Ok(Self {
            endpoint,
            events,
            poll_time,
            relay: VoiceHandle(Arc::new(Mutex::new(VoiceRelay::new(channels, config)))),
        })
    }

    pub fn handle(&self) -> VoiceHandle {
        self.relay.clone()
    }
}

impl EnginePlugin for VoiceServerPlugin {
    fn name(&self) -> &'static str {
        VOICE_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[TRANSPORT_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        let (endpoint, events) = (Arc::clone(&self.endpoint), Arc::clone(&self.events));
        let (time, relay) = (Arc::clone(&self.poll_time), self.relay.clone());
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RECEIVE_ORDER,
            "voice.server.receive",
            move |_| {
                // A poisoned lock is a panic elsewhere this frame; the other plugins stop too.
                let (Ok(now), Ok(mut endpoint), Ok(events)) =
                    (time.lock().map(|t| *t), endpoint.lock(), events.lock())
                else {
                    return;
                };
                relay.relay().receive(&mut endpoint, &events, now);
            },
        );
    }
}
