//! `euc_telemetry`: operational data off the machine and signed live config back.
//!
//! - An event registry with typed schemas ([`EventRegistry`], [`ENGINE_EVENTS`]); a schema lint
//!   refuses prop names and values that look like personal data.
//! - Sinks ([`TelemetrySink`]): [`BatchingSink`] checks consent and sampling and keeps events in
//!   a fixed ring that drops performance events first and never drops crashes; [`NullSink`] and
//!   [`MemorySink`].
//! - Consent levels ([`Consent`], `telemetry.consent`): nothing is kept or sent without consent,
//!   and `telemetry.upload` switches everything off.
//! - Upload over a [`Transport`] ([`HttpsTransport`] over TLS through `euc_tls` with the `https`
//!   feature; [`HttpTransport`] talks plain HTTP to loopback only), in batches, with a local disk
//!   [`Spool`] for what could not be sent.
//! - Local crash reports, read from the files diagnostics writes ([`find_reports`]), uploaded as
//!   [`CrashUpload`]s and symbolicated by build id ([`SymbolIndex`]); the crash-free session
//!   figure ([`CrashFree`]).
//! - Signed remote config ([`ConfigCache`], [`SignedConfig`]) with locked cvars, rollouts and a
//!   disk cache.
//! - [`IngestServer`], a local ingest service for tests and local runs. It drops events beyond
//!   the consent a request declares, keeps each residency region's data apart, refuses regions it
//!   does not serve and expires data by each region's [`RegionPolicy`] (TELE-10).
//!
//! [`TelemetryClient`] puts them together for a game client:
//!
//! ```no_run
//! use euc_telemetry::*;
//! # fn main() -> Result<(), TelemetryError> {
//! let settings = TelemetrySettings::from_settings(|_| None);
//! let mut client = TelemetryClient::new(EventRegistry::engine()?, settings, BuildId(1), SessionId(42));
//! client.emit("session.start", 0.0, &[("mode", Prop::Str("mission".into()))])?;
//! // Each frame:
//! client.frame(0.016, 16.0, 8.3, 0);
//! let _ = client.tick(0.016, |_, _| Ok(()));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

mod config;
mod consent;
mod crash;
mod event;
mod ingest;
mod policy;
mod sink;
mod upload;

use std::path::Path;
use std::sync::Arc;

use euc_reflect::settings::SettingValue;

pub use config::{
    public_key, rollout_bucket, ApplyReport, ConfigCache, ConfigEntry, RemoteConfig, SignedConfig,
    LOCKED_CVARS,
};
pub use consent::{
    Consent, TelemetrySettings, BATCH_S_KEY, CONFIG_POLL_S_KEY, CONSENT_KEY, PERF_HZ_KEY,
    UPLOAD_KEY,
};
pub use crash::{find_reports, CrashFree, CrashUpload, SymbolIndex, SymbolicatedCrash};
pub use euc_diagnostics::CrashReport;
#[cfg(feature = "https")]
pub use euc_tls::TlsRoots;
pub use event::{
    looks_personal_name, looks_personal_value, AccountId, BuildId, EventClass, EventId,
    EventRegistry, EventSchema, Prop, PropKind, SessionId, TelemetryEvent, ENGINE_EVENTS,
    EVENTS_ASSET, MAX_PROPS, MAX_STR,
};
pub use ingest::{
    IngestClock, IngestConfig, IngestServer, IngestStore, RegionStore, StoredCrash, StoredEvent,
    LOCAL_REGION,
};
pub use policy::{valid_region, RegionPolicies, RegionPolicy, MAX_REGION_LEN};
pub use sink::{BatchingSink, MemorySink, NullSink, SinkStats, TelemetrySink, RING_EVENTS};
#[cfg(feature = "https")]
pub use upload::HttpsTransport;
pub use upload::{
    encode_batch, HttpTransport, Method, Request, Response, Spool, SpoolKind, Transport,
    UploadReport, Uploader, BATCH_BYTES, BATCH_CONTENT_TYPE, BATCH_ZSTD_CONTENT_TYPE,
    BATCH_ZSTD_LEVEL, CONFIG_PATH, CONSENT_HEADER, CRASH_PATH, EVENTS_PATH, JSON_FALLBACK_RETRY_S,
    MAX_BATCH_BYTES, REGION_HEADER,
};

/// Errors at the crate boundary.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum TelemetryError {
    #[error("event registry: {0}")]
    Registry(String),
    #[error("{0} is not a registered event")]
    UnknownEvent(String),
    #[error("{event}: {message}")]
    BadProps { event: String, message: String },
    #[error("{event}: the value of {prop} looks like personal data")]
    Personal { event: String, prop: String },
    #[error("batch: {0}")]
    Batch(String),
    #[error("transport: {0}")]
    Transport(String),
    #[error("{path}: {message}")]
    Io { path: String, message: String },
    #[error("symbols: {0}")]
    Symbols(String),
    #[error("remote config: {0}")]
    Config(String),
    #[error("the remote config signature does not verify")]
    BadSignature,
    #[error("remote config generation {got} is not newer than {have}")]
    StaleConfig { got: u64, have: u64 },
    #[error("the player has not consented to this")]
    NoConsent,
    #[error("no transport is set")]
    NoTransport,
    #[error("region policy: {0}")]
    Policy(String),
}

/// The props of `settings.applied`, and no others: player settings publishes them when a
/// document commits and the game client hands them here. Bindings, centimetres per turn and DPI
/// are never props.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsApplied {
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub upscaler: String,
    pub frame_cap: String,
    pub hdr: bool,
    pub device_kind: String,
}

/// Samples frame time: one `perf.frame` per `1 / perf_hz` seconds and a `perf.hitch` for every
/// frame over twice its budget.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfSampler {
    next_sample_s: f64,
}

/// What one frame produced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PerfOut {
    pub sample: bool,
    pub hitch: bool,
}

impl PerfSampler {
    /// Whether this frame records a steady sample and a hitch.
    pub fn frame(&mut self, now_s: f64, frame_ms: f64, budget_ms: f64, perf_hz: u32) -> PerfOut {
        let hitch = budget_ms > 0.0 && frame_ms > 2.0 * budget_ms;
        let sample = now_s >= self.next_sample_s;
        if sample {
            let step = 1.0 / f64::from(perf_hz.max(1));
            self.next_sample_s = if now_s - self.next_sample_s > step {
                now_s + step
            } else {
                self.next_sample_s + step
            };
        }
        PerfOut { sample, hitch }
    }
}

/// What one [`TelemetryClient::tick`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TickReport {
    pub upload: Option<UploadReport>,
    pub config: Option<Result<ApplyReport, TelemetryError>>,
}

/// The client side put together: registry, sink, settings, uploader, perf sampling and remote
/// config.
pub struct TelemetryClient {
    registry: Arc<EventRegistry>,
    sink: Arc<BatchingSink>,
    settings: TelemetrySettings,
    build: BuildId,
    session: SessionId,
    account: Option<AccountId>,
    region: String,
    uploader: Option<Uploader>,
    config: Option<ConfigCache>,
    last_poll_s: Option<f64>,
    perf: PerfSampler,
    killed: bool,
}

impl TelemetryClient {
    /// A client with no transport yet (nothing is sent until [`TelemetryClient::set_uploader`]).
    pub fn new(
        registry: EventRegistry,
        settings: TelemetrySettings,
        build: BuildId,
        session: SessionId,
    ) -> Self {
        let registry = Arc::new(registry);
        let sink = Arc::new(BatchingSink::new(
            registry.clone(),
            settings.effective_consent(),
        ));
        Self {
            registry,
            sink,
            settings,
            build,
            session,
            account: None,
            region: String::new(),
            uploader: None,
            config: None,
            last_poll_s: None,
            perf: PerfSampler::default(),
            killed: false,
        }
    }

    /// The account and region online services gave the session. The region goes with every
    /// upload (TELE-10); one that is not a region id ([`valid_region`]) sends none. Events still
    /// in the ring from an earlier region are spooled under it, or dropped, never sent under the
    /// new one ([`Uploader::set_region`]).
    pub fn set_account(&mut self, account: Option<AccountId>, region: &str) {
        self.account = account;
        let new = valid_region(region).then_some(region);
        match self.uploader.as_mut() {
            Some(uploader) => uploader.set_region(new, &self.sink),
            None => {
                let old = valid_region(&self.region).then_some(self.region.as_str());
                if old.is_some() && old != new {
                    while !self.sink.drain(RING_EVENTS).is_empty() {}
                }
            }
        }
        self.region = region.to_string();
    }

    /// Sets the uploader; it sends under the session's region.
    pub fn set_uploader(&mut self, mut uploader: Uploader) {
        let region = valid_region(&self.region).then_some(self.region.as_str());
        uploader.set_region(region, &self.sink);
        self.uploader = Some(uploader);
    }

    pub fn set_config_cache(&mut self, cache: ConfigCache) {
        self.config = Some(cache);
    }

    pub fn registry(&self) -> &Arc<EventRegistry> {
        &self.registry
    }

    /// The sink, for code that emits built events itself.
    pub fn sink(&self) -> &Arc<BatchingSink> {
        &self.sink
    }

    pub fn settings(&self) -> TelemetrySettings {
        self.settings
    }

    /// The consent in force: the player's, unless upload is off or live ops switched it off.
    pub fn consent(&self) -> Consent {
        if self.killed {
            Consent::None
        } else {
            self.settings.effective_consent()
        }
    }

    /// Applies new settings (the player changed consent, or the game read its config again).
    pub fn apply_settings(&mut self, settings: TelemetrySettings) {
        self.settings = settings;
        self.sink.set_consent(self.consent());
    }

    /// Builds and emits an event. `Ok(false)` when it was not kept (consent, sampling, full).
    pub fn emit(
        &self,
        name: &str,
        time_s: f64,
        props: &[(&str, Prop)],
    ) -> Result<bool, TelemetryError> {
        let event =
            self.registry
                .event(name, time_s, self.session, self.account, self.build, props)?;
        Ok(self.sink.emit(event))
    }

    /// Emits `settings.applied`.
    pub fn settings_applied(
        &self,
        time_s: f64,
        s: &SettingsApplied,
    ) -> Result<bool, TelemetryError> {
        self.emit(
            "settings.applied",
            time_s,
            &[
                ("preset", Prop::Str(s.preset.clone())),
                ("width", Prop::Int(i64::from(s.width))),
                ("height", Prop::Int(i64::from(s.height))),
                ("upscaler", Prop::Str(s.upscaler.clone())),
                ("frame_cap", Prop::Str(s.frame_cap.clone())),
                ("hdr", Prop::Bool(s.hdr)),
                ("device_kind", Prop::Str(s.device_kind.clone())),
            ],
        )
    }

    /// Records a frame: a steady `perf.frame` at `telemetry.perf_hz` and a `perf.hitch` when the
    /// frame took more than twice its budget.
    pub fn frame(&mut self, now_s: f64, frame_ms: f64, budget_ms: f64, cell: i64) -> PerfOut {
        if self.consent() != Consent::Full {
            return PerfOut::default();
        }
        let out = self
            .perf
            .frame(now_s, frame_ms, budget_ms, self.settings.perf_hz);
        if out.sample {
            let _ = self.emit(
                "perf.frame",
                now_s,
                &[
                    ("frame_ms", Prop::Float(frame_ms)),
                    ("hitch", Prop::Bool(out.hitch)),
                    ("cell", Prop::Int(cell)),
                    ("tick_us", Prop::Int(0)),
                    ("down_bytes", Prop::Int(0)),
                ],
            );
        }
        if out.hitch {
            let _ = self.emit(
                "perf.hitch",
                now_s,
                &[
                    ("frame_ms", Prop::Float(frame_ms)),
                    ("budget_ms", Prop::Float(budget_ms)),
                    ("cell", Prop::Int(cell)),
                ],
            );
        }
        out
    }

    /// Runs the background work that is due: a batch upload every `telemetry.batch_s` (sooner
    /// when the ring is half full) and a config fetch every `telemetry.config_poll_s`. Call it
    /// from a background job, not the sim tick. Nothing is sent without consent.
    pub fn tick(
        &mut self,
        now_s: f64,
        validate: impl Fn(&str, &SettingValue) -> Result<(), String>,
    ) -> TickReport {
        let mut report = TickReport::default();
        if self.settings.effective_consent() == Consent::None {
            return report;
        }
        let Some(uploader) = self.uploader.as_mut() else {
            return report;
        };
        let poll_due = self
            .last_poll_s
            .is_none_or(|t| now_s - t >= f64::from(self.settings.config_poll_s));
        if let (true, Some(cache)) = (poll_due, self.config.as_mut()) {
            self.last_poll_s = Some(now_s);
            let result = cache.fetch(uploader.transport(), validate);
            if result.is_ok() {
                self.killed = cache
                    .values(self.account, &self.region, self.build)
                    .iter()
                    .rev()
                    .find(|(k, _)| k == UPLOAD_KEY)
                    .and_then(|(_, v)| v.as_bool())
                    == Some(false);
                let consent = if self.killed {
                    Consent::None
                } else {
                    self.settings.effective_consent()
                };
                self.sink.set_consent(consent);
            }
            report.config = Some(result);
        }
        if uploader.due(&self.sink, now_s, f64::from(self.settings.batch_s)) {
            report.upload = Some(uploader.flush(&self.sink, now_s));
        }
        report
    }

    /// The remote overrides that apply to this session, to write into cvars.
    pub fn config_values(&self) -> Vec<(String, SettingValue)> {
        self.config
            .as_ref()
            .map(|c| c.values(self.account, &self.region, self.build))
            .unwrap_or_default()
    }

    /// Uploads the local crash reports in `dir` (this build's crash folder) and removes each one
    /// that was sent. Returns the symbolicated crashes.
    pub fn upload_crash_reports(
        &mut self,
        dir: &Path,
        gpu: &str,
        recent_spans: &[&str],
    ) -> Result<Vec<SymbolicatedCrash>, TelemetryError> {
        let consent = self.consent();
        if !consent.allows_crashes() {
            return Err(TelemetryError::NoConsent);
        }
        let uploader = self.uploader.as_mut().ok_or(TelemetryError::NoTransport)?;
        let mut out = Vec::new();
        for (path, report) in find_reports(dir)? {
            let upload = CrashUpload::from_report(&report, gpu, recent_spans);
            match uploader.upload_crash(consent, &upload) {
                Ok(crash) => {
                    let _ = std::fs::remove_file(&path);
                    out.push(crash);
                }
                // The upload is in the spool and retries from there.
                Err(TelemetryError::Transport(_)) if uploader.spool().is_some() => {
                    let _ = std::fs::remove_file(&path);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }
}
