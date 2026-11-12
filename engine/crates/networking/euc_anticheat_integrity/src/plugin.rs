//! The client's integrity plugin (ACHT-10): attests once and heartbeats on the `anticheat`
//! channel, beside replication.
//!
//! [`IntegrityClientPlugin`] holds the provider ([`ProviderSource`]). A [`SignedBuild`] is
//! hashed on a kernel `Background` job when the plugin is built, at app start and never at
//! connect, so the digests are ready long before the server's window (twice its `heartbeat_s`)
//! runs out. A hash that fails logs the local path and attests nothing, which the server reports
//! as not attested.
//!
//! In `NetReceive`, after replication's receive:
//! - it reads the server's `Policy` (the heartbeat interval, clamped to the setting's range, 5
//!   to 120 s, so a hostile or broken server cannot make the client heartbeat every millisecond)
//!   and `Notice` (why the server is about to disconnect it); a message that does not decode,
//!   of an unknown version, or of a kind only a client sends is counted and ignored;
//! - once replication's `Hello` has passed, the provider is ready and a `Policy` has arrived, it
//!   sends the attestation, once per connection;
//! - then a heartbeat every `heartbeat_s`, timed on transport's poll time. The interval is the
//!   server's, never a local setting.
//!
//! A new connection starts over. The last `Notice` is kept after the disconnect, until the next
//! connect: the game reads [`IntegrityClient::notice`] when the connection drops with `Kicked`
//! and tells the player to verify or repair the install. The reason is coarse; which digest
//! failed stays on the server.
//!
//! Lock order: the replication core, then this plugin's state, then the endpoint, then the
//! events.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use euc_anticheat::integrity::{
    BuildManifest, IntegrityChannels, IntegrityLayoutError, IntegrityMessage, IntegrityNotice,
    MAX_INTEGRITY_MESSAGE,
};
use euc_kernel::{App, EnginePlugin, FramePhase, JobDesc, TaskPriority};
use euc_replication::{ReplicationClient, ReplicationHost, ReplicationPlugin, REPLICATION_PLUGIN};
use euc_transport::{ChannelId, ConnectionId, Endpoint, NetInstant};

use crate::{IntegrityProvider, SignedBuild};

/// The plugin's name in the kernel.
pub const INTEGRITY_CLIENT_PLUGIN: &str = "euc.anticheat.integrity";
/// `anticheat.heartbeat_s`'s declared range: what a server's `Policy` is clamped to.
pub const HEARTBEAT_S_RANGE: (u16, u16) = (5, 120);

/// After netcode's receive (20), which is after replication's (10).
const RECEIVE_ORDER: i32 = 30;

const HASH_JOB: JobDesc = JobDesc {
    name: "euc.anticheat.hash",
    priority: TaskPriority::Background,
    tag: euc_memory::MemTag::Untagged,
};

/// Where the client's provider comes from.
pub enum ProviderSource {
    /// A provider that is ready now: [`crate::DevNull`] for editor, PIE and dev clients.
    Ready(Box<dyn IntegrityProvider>),
    /// A shipping client: [`SignedBuild`] hashed on a background job when the plugin is built.
    /// `exe` is the running executable; `None` is `std::env::current_exe()`.
    SignedBuild {
        exe: Option<PathBuf>,
        root: PathBuf,
        manifest: BuildManifest,
    },
}

impl std::fmt::Debug for ProviderSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderSource::Ready(p) => f.debug_tuple("Ready").field(&p.name()).finish(),
            ProviderSource::SignedBuild { manifest, .. } => f
                .debug_struct("SignedBuild")
                .field("build_id", &manifest.build_id)
                .finish_non_exhaustive(),
        }
    }
}

/// Why the plugin was refused.
#[derive(Debug, thiserror::Error)]
pub enum IntegrityPluginError {
    #[error("the replication plugin does not run a client")]
    NotClient,
    #[error(transparent)]
    Layout(#[from] IntegrityLayoutError),
    #[error("the {0} lock is poisoned")]
    Poisoned(&'static str),
    #[error("{0}")]
    Kernel(String),
}

/// What the client plugin has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntegrityClientCounts {
    /// Attestations sent: one per connection.
    pub attestations_sent: u64,
    pub heartbeats_sent: u64,
    /// `Policy` messages read.
    pub policies: u64,
    /// Messages that did not decode, of an unknown version, or that only a client sends.
    pub ignored: u64,
    /// Sends the endpoint refused.
    pub send_failures: u64,
}

enum Provider {
    /// The hash job has not finished.
    Pending,
    Ready(Box<dyn IntegrityProvider>),
    /// The hash failed: nothing is attested.
    Failed,
}

struct ClientState {
    provider: Provider,
    channel: ChannelId,
    poll_time: Arc<Mutex<NetInstant>>,
    /// The connection the rest is about.
    connection: Option<ConnectionId>,
    /// The server's interval, clamped, in seconds.
    heartbeat_s: Option<u16>,
    attested: bool,
    next_beat_ms: u64,
    notice: Option<IntegrityNotice>,
    paused: bool,
    counts: IntegrityClientCounts,
    buf: Vec<u8>,
}

/// The client's integrity plugin; see the module docs. Add it after replication.
pub struct IntegrityClientPlugin {
    host: ReplicationHost,
    core: Arc<Mutex<ReplicationClient>>,
    state: Arc<Mutex<ClientState>>,
    /// The hash to run when the plugin is built.
    job: Mutex<Option<(Option<PathBuf>, PathBuf, BuildManifest)>>,
}

impl std::fmt::Debug for IntegrityClientPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntegrityClientPlugin")
            .finish_non_exhaustive()
    }
}

fn lock<'a, T>(m: &'a Mutex<T>, what: &str) -> Option<MutexGuard<'a, T>> {
    match m.lock() {
        Ok(g) => Some(g),
        Err(_) => {
            tracing::warn!("integrity skipped a frame: the {what} lock is poisoned");
            None
        }
    }
}

impl IntegrityClientPlugin {
    /// Refuses a replication plugin that is not a client and a layout without the `anticheat`
    /// channel (`euc_anticheat::integrity::anticheat_channels`). `poll_time` is the transport
    /// plugin's (`TransportPlugin::poll_time`).
    pub fn new(
        replication: &ReplicationPlugin,
        poll_time: Arc<Mutex<NetInstant>>,
        source: ProviderSource,
    ) -> Result<Self, IntegrityPluginError> {
        let core = replication
            .client()
            .ok_or(IntegrityPluginError::NotClient)?;
        let host = replication.host().clone();
        let channel = {
            let endpoint = host
                .endpoint()
                .lock()
                .map_err(|_| IntegrityPluginError::Poisoned("endpoint"))?;
            IntegrityChannels::from_layout(endpoint.layout())?.anticheat
        };
        let (provider, job) = match source {
            ProviderSource::Ready(p) => (Provider::Ready(p), None),
            ProviderSource::SignedBuild {
                exe,
                root,
                manifest,
            } => (Provider::Pending, Some((exe, root, manifest))),
        };
        let state = ClientState {
            provider,
            channel,
            poll_time,
            connection: None,
            heartbeat_s: None,
            attested: false,
            next_beat_ms: 0,
            notice: None,
            paused: false,
            counts: IntegrityClientCounts::default(),
            buf: Vec::with_capacity(MAX_INTEGRITY_MESSAGE),
        };
        Ok(Self {
            host,
            core,
            state: Arc::new(Mutex::new(state)),
            job: Mutex::new(job),
        })
    }

    /// Adds the plugin; a [`ProviderSource::SignedBuild`] starts hashing now.
    pub fn install(&self, app: &mut App) -> Result<(), IntegrityPluginError> {
        app.add_plugin(self)
            .map_err(|e| IntegrityPluginError::Kernel(e.to_string()))
    }

    /// A handle on the running plugin, for the game and tests.
    pub fn handle(&self) -> IntegrityClient {
        IntegrityClient {
            state: Arc::clone(&self.state),
        }
    }
}

impl ClientState {
    fn send(&mut self, endpoint: &mut Endpoint, conn: ConnectionId, msg: IntegrityMessage) -> bool {
        msg.encode_into(&mut self.buf);
        match endpoint
            .connection_mut(conn)
            .map(|c| c.send(self.channel, &self.buf))
        {
            Some(Ok(_)) => true,
            Some(Err(e)) => {
                self.counts.send_failures += 1;
                tracing::debug!("integrity: no {msg:?} for the server: {e}");
                false
            }
            None => false,
        }
    }

    fn receive(
        &mut self,
        hello_passed: bool,
        endpoint: &mut Endpoint,
        events: &euc_transport::TransportEvents,
    ) {
        let now = self
            .poll_time
            .lock()
            .map(|t| t.as_micros() / 1000)
            .unwrap_or(0);
        let current = endpoint
            .connections()
            .find(|c| c.is_connected())
            .map(|c| c.id());
        if current != self.connection {
            // A new connection starts over; the last notice is kept until then.
            if current.is_some() {
                self.notice = None;
            }
            self.connection = current;
            self.heartbeat_s = None;
            self.attested = false;
        }
        for msg in events.messages.iter().filter(|m| m.channel == self.channel) {
            match IntegrityMessage::decode(&msg.payload) {
                Ok(IntegrityMessage::Policy { heartbeat_s }) => {
                    self.counts.policies += 1;
                    let (lo, hi) = HEARTBEAT_S_RANGE;
                    self.heartbeat_s = Some(heartbeat_s.clamp(lo, hi));
                }
                Ok(IntegrityMessage::Notice(notice)) => {
                    tracing::warn!(
                        "integrity: the server is disconnecting this client ({notice:?})"
                    );
                    self.notice = Some(notice);
                }
                Ok(_) | Err(_) => self.counts.ignored += 1,
            }
        }
        let (Some(conn), Some(heartbeat_s)) = (self.connection, self.heartbeat_s) else {
            return;
        };
        if !hello_passed || self.paused {
            return;
        }
        let interval_ms = u64::from(heartbeat_s) * 1000;
        if !self.attested {
            let Provider::Ready(provider) = &self.provider else {
                return;
            };
            let attestation = provider.attest();
            if self.send(endpoint, conn, IntegrityMessage::Attest(attestation)) {
                self.attested = true;
                self.counts.attestations_sent += 1;
                self.next_beat_ms = now.saturating_add(interval_ms);
            }
        } else if now >= self.next_beat_ms {
            let Provider::Ready(provider) = &self.provider else {
                return;
            };
            let heartbeat = provider.heartbeat();
            if self.send(endpoint, conn, IntegrityMessage::Heartbeat(heartbeat)) {
                self.counts.heartbeats_sent += 1;
            }
            // From now, not from the missed beat: a client back from a stall sends one beat.
            self.next_beat_ms = now.saturating_add(interval_ms);
        }
    }
}

impl EnginePlugin for IntegrityClientPlugin {
    fn name(&self) -> &'static str {
        INTEGRITY_CLIENT_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[REPLICATION_PLUGIN]
    }

    fn build(&self, app: &mut App) {
        if let Some((exe, root, manifest)) = self.job.lock().ok().and_then(|mut j| j.take()) {
            let state = Arc::clone(&self.state);
            // Detached: the job stores its result, and the plugin reads it when it is there.
            let _ = app.jobs().spawn(HASH_JOB, move || {
                let built = match &exe {
                    Some(exe) => SignedBuild::from_files(exe, &root, &manifest),
                    None => SignedBuild::from_current_exe(&root, &manifest),
                };
                let provider = match built {
                    Ok(build) => {
                        if !build.missing_modules().is_empty() {
                            tracing::warn!(
                                "integrity: modules the manifest lists could not be read: {:?}",
                                build.missing_modules()
                            );
                        }
                        Provider::Ready(Box::new(build))
                    }
                    Err(e) => {
                        // The path stays in the local log; nothing is attested.
                        tracing::error!("integrity: {e}");
                        Provider::Failed
                    }
                };
                if let Ok(mut st) = state.lock() {
                    st.provider = provider;
                }
            });
        }
        let (host, state, core) = (
            self.host.clone(),
            Arc::clone(&self.state),
            Arc::clone(&self.core),
        );
        app.frame_loop_mut().add_phase_callback(
            FramePhase::NetReceive,
            RECEIVE_ORDER,
            "anticheat.client.receive",
            move |_| {
                let Some(core) = lock(&core, "client") else {
                    return;
                };
                let Some(mut st) = lock(&state, "integrity") else {
                    return;
                };
                let Some(mut endpoint) = lock(host.endpoint(), "endpoint") else {
                    return;
                };
                let Some(events) = lock(host.events(), "events") else {
                    return;
                };
                st.receive(core.server_tick().is_some(), &mut endpoint, &events);
            },
        );
    }
}

/// A handle on the running client plugin.
#[derive(Clone)]
pub struct IntegrityClient {
    state: Arc<Mutex<ClientState>>,
}

impl std::fmt::Debug for IntegrityClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IntegrityClient").finish_non_exhaustive()
    }
}

impl IntegrityClient {
    fn with<R>(&self, f: impl FnOnce(&mut ClientState) -> R) -> Option<R> {
        lock(&self.state, "integrity").map(|mut st| f(&mut st))
    }

    /// Why the server disconnected this client for integrity, if it said so: kept from the
    /// `Notice` until the next connect. Read it when the connection drops with `Kicked`.
    pub fn notice(&self) -> Option<IntegrityNotice> {
        self.with(|st| st.notice).flatten()
    }

    /// True once the provider is ready to attest (the hash job finished).
    pub fn provider_ready(&self) -> bool {
        self.with(|st| matches!(st.provider, Provider::Ready(_)))
            .unwrap_or(false)
    }

    /// True when the hash failed: this client attests nothing.
    pub fn provider_failed(&self) -> bool {
        self.with(|st| matches!(st.provider, Provider::Failed))
            .unwrap_or(false)
    }

    /// True once this connection's attestation was sent.
    pub fn attested(&self) -> bool {
        self.with(|st| st.attested).unwrap_or(false)
    }

    /// The server's heartbeat interval for this connection, clamped to [`HEARTBEAT_S_RANGE`].
    pub fn heartbeat_s(&self) -> Option<u16> {
        self.with(|st| st.heartbeat_s).flatten()
    }

    pub fn counts(&self) -> IntegrityClientCounts {
        self.with(|st| st.counts).unwrap_or_default()
    }

    /// Stops or resumes the attestation and the heartbeats, as a client held in a debugger
    /// stops them: for tools and tests. A paused client is reported by the server like any
    /// other whose heartbeats stop.
    pub fn set_paused(&self, paused: bool) {
        self.with(|st| st.paused = paused);
    }
}
