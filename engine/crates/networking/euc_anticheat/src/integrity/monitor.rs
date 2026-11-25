//! The server side of build integrity: `IntegrityMonitor` (ACHT-06).
//!
//! Pure and clock-free. The caller passes `now_ms`, its own monotonic milliseconds, and `tick`,
//! which only becomes an event's `at_tick`. The monitor disconnects nothing itself (AC-D1): it
//! returns verdicts, and the caller acts on `disconnect`.

use std::collections::BTreeMap;

use crate::event::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};
use crate::settings::AntiCheatSettings;

use super::manifest::{BuildDigest, BuildManifest, ManifestError};
use super::wire::{Attestation, Heartbeat, IntegrityStamp};

/// [`ViolationDetail::code`] of an integrity event: the attested manifest is not one the
/// server accepts (a stale install or another build).
pub const UNKNOWN_MANIFEST: u16 = 1;
/// The executable does not match the accepted manifest.
pub const EXECUTABLE: u16 = 2;
/// A listed module is replaced or missing.
pub const MODULES: u16 = 3;
/// A dev attestation on a server that does not accept one.
pub const DEV_REFUSED: u16 = 4;
/// No attestation within twice `anticheat.heartbeat_s` of connecting.
pub const NOT_ATTESTED: u16 = 5;
/// No heartbeat for twice `anticheat.heartbeat_s`.
pub const HEARTBEAT_STOPPED: u16 = 6;

/// What the server enforces. Built from [`AntiCheatSettings`]; whether a dev attestation is
/// acceptable is not a setting. Non-exhaustive, so a struct literal elsewhere cannot break when
/// the `tools` feature adds `accept_dev`: start from [`IntegrityPolicy::from_settings`] or
/// `Default` and set fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct IntegrityPolicy {
    /// `anticheat.integrity_required`: a mismatch, a refused dev build, no attestation or a
    /// stopped heartbeat disconnects.
    pub required: bool,
    /// `anticheat.heartbeat_s`; the liveness window is twice this.
    pub heartbeat_s: u32,
    /// Accept a dev attestation without disconnecting: editor, PIE and dev servers. Only builds
    /// with the `tools` feature have this field, and only the code that builds the server sets
    /// it; it is never read from a setting, so no saved value, remote config, player or agent
    /// turns it on. Shipping profiles refuse `tools`, so a shipping server never accepts `Dev`.
    #[cfg(feature = "tools")]
    pub accept_dev: bool,
}

impl Default for IntegrityPolicy {
    fn default() -> Self {
        Self::from_settings(&AntiCheatSettings::default())
    }
}

impl IntegrityPolicy {
    pub fn from_settings(settings: &AntiCheatSettings) -> Self {
        Self {
            required: settings.integrity_required,
            heartbeat_s: settings.heartbeat_s,
            #[cfg(feature = "tools")]
            accept_dev: false,
        }
    }

    /// Twice `heartbeat_s`, in milliseconds (at least 1 s).
    pub fn window_ms(&self) -> u64 {
        2 * u64::from(self.heartbeat_s.max(1)) * 1000
    }

    fn accepts_dev(&self) -> bool {
        #[cfg(feature = "tools")]
        {
            self.accept_dev
        }
        #[cfg(not(feature = "tools"))]
        {
            false
        }
    }
}

/// One accepted manifest, with the module-set digest a matching client attests.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Accepted {
    executable: BuildDigest,
    modules: BuildDigest,
}

/// The manifests a server accepts, keyed by [`BuildManifest::manifest_digest`]: one per client
/// platform package, and during a client patch the old and the new build. The host provides
/// them (packaging places them in the server image).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AcceptedManifests {
    by_id: BTreeMap<BuildDigest, Accepted>,
}

impl AcceptedManifests {
    pub fn new() -> Self {
        Self::default()
    }

    /// Accepts `manifest` and returns its id. The manifest is checked first
    /// ([`BuildManifest::check`]), so one built by hand with public fields cannot slip past the
    /// rules `new` and `from_ron` enforce.
    pub fn insert(&mut self, manifest: &BuildManifest) -> Result<BuildDigest, ManifestError> {
        manifest.check()?;
        let id = manifest.manifest_digest();
        self.by_id.insert(
            id,
            Accepted {
                executable: manifest.executable.1,
                modules: manifest.module_digest(),
            },
        );
        Ok(id)
    }

    /// A set of these manifests, each checked.
    pub fn from_manifests<'a>(
        manifests: impl IntoIterator<Item = &'a BuildManifest>,
    ) -> Result<Self, ManifestError> {
        let mut out = Self::new();
        for manifest in manifests {
            out.insert(manifest)?;
        }
        Ok(out)
    }

    /// Stops accepting the manifest with this id. Connections already attested keep their
    /// verdict.
    pub fn remove(&mut self, id: &BuildDigest) -> bool {
        self.by_id.remove(id).is_some()
    }

    pub fn contains(&self, id: &BuildDigest) -> bool {
        self.by_id.contains_key(id)
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// The accepted manifest ids, sorted.
    pub fn ids(&self) -> Vec<BuildDigest> {
        self.by_id.keys().copied().collect()
    }
}

/// What the monitor found about one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrityOutcome {
    /// A signed attestation that matches an accepted manifest.
    Ok,
    /// A signed attestation that does not match; the code is [`UNKNOWN_MANIFEST`],
    /// [`EXECUTABLE`] or [`MODULES`].
    Mismatch(u16),
    /// A dev attestation on a server that accepts one (editor, PIE, dev).
    DevAccepted,
    /// A dev attestation on a server that does not accept one.
    DevRefused,
    /// No attestation within twice `heartbeat_s` of connecting.
    NotAttested,
    /// No heartbeat for twice `heartbeat_s`.
    HeartbeatStopped,
}

/// A verdict for the caller to act on. The monitor itself disconnects nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct IntegrityVerdict {
    pub subject: SubjectId,
    pub outcome: IntegrityOutcome,
    /// The session stamp the server recorded: `Signed` only after an `Ok` verdict on a signed
    /// attestation, `Dev` after a dev attestation (accepted or refused), `None` while the
    /// connection is unattested or its signed attestation did not match. Online services reads
    /// this, never the client's byte.
    pub stamp: Option<IntegrityStamp>,
    /// True only when the policy requires integrity and the outcome is neither `Ok` nor
    /// `DevAccepted`, and never for a `HeartbeatStopped` on a connection stamped `Dev` under
    /// `accept_dev` (a PIE client paused in a debugger).
    pub disconnect: bool,
    /// The `Integrity` event to record, if any. Never `Severity::Restrict`.
    pub event: Option<ViolationEvent>,
}

/// Counters for things the monitor ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntegrityCounts {
    /// Connections being watched.
    pub connections: u32,
    /// Attestations after a connection's first, which are ignored.
    pub repeat_attestations: u64,
    /// Attestations from a connection the monitor does not know (never connected, or already
    /// disconnected), which are ignored.
    pub unknown_attestations: u64,
    /// Heartbeats whose `seq` did not increase, that came before an attestation, or from a
    /// connection the monitor does not know.
    pub ignored_heartbeats: u64,
}

#[derive(Clone, Debug)]
struct Conn {
    /// The first verdict, which stands.
    verdict: Option<(IntegrityOutcome, Option<IntegrityStamp>)>,
    /// When the connection last showed its provider is running: its attestation or its last
    /// accepted heartbeat.
    alive_ms: u64,
    last_seq: u32,
    /// The current stop (no attestation, or no heartbeat) was reported; a heartbeat re-arms it.
    reported: bool,
}

/// Checks attestations and heartbeats per connection (anti-cheat spec, Integrity).
#[derive(Clone, Debug)]
pub struct IntegrityMonitor {
    policy: IntegrityPolicy,
    accepted: AcceptedManifests,
    conns: BTreeMap<SubjectId, Conn>,
    counts: IntegrityCounts,
}

impl IntegrityMonitor {
    pub fn new(policy: IntegrityPolicy, accepted: AcceptedManifests) -> Self {
        Self {
            policy,
            accepted,
            conns: BTreeMap::new(),
            counts: IntegrityCounts::default(),
        }
    }

    pub fn policy(&self) -> IntegrityPolicy {
        self.policy
    }

    pub fn accepted(&self) -> &AcceptedManifests {
        &self.accepted
    }

    /// Changes the accepted set, for a client patch. Connections already attested keep their
    /// verdict.
    pub fn accepted_mut(&mut self) -> &mut AcceptedManifests {
        &mut self.accepted
    }

    /// Starts watching a connection: called when replication's `Hello` passes, exactly once per
    /// transport connection. A connection that does not attest within twice `heartbeat_s` is
    /// reported by [`IntegrityMonitor::poll`]. Connecting an id already watched starts it again,
    /// unattested, which would allow a fresh attestation: the caller must not do that for a live
    /// connection.
    pub fn connect(&mut self, subject: SubjectId, now_ms: u64) {
        self.conns.insert(
            subject,
            Conn {
                verdict: None,
                alive_ms: now_ms,
                last_seq: 0,
                reported: false,
            },
        );
    }

    /// Stops watching a connection: called when the transport connection closes, including when
    /// the caller acts on a verdict's `disconnect`; otherwise the connection is reported again
    /// later as `HeartbeatStopped`. A reused id starts unattested.
    pub fn disconnect(&mut self, subject: SubjectId) {
        self.conns.remove(&subject);
    }

    /// Checks a connection's attestation. Only the first counts: a second one is ignored and
    /// counted, and the first verdict is returned again without an event, so a client cannot
    /// attest `Dev` and then `Signed`, or the reverse. An attestation from a connection the
    /// monitor does not know (never connected, or already disconnected, for example one still
    /// queued when the connection closed) is ignored and counted, and gives `None`: it never
    /// starts tracking a connection.
    pub fn attest(
        &mut self,
        subject: SubjectId,
        attestation: &Attestation,
        tick: u64,
        now_ms: u64,
    ) -> Option<IntegrityVerdict> {
        let Some(conn) = self.conns.get(&subject) else {
            self.counts.unknown_attestations += 1;
            return None;
        };
        let (outcome, stamp) = match conn.verdict {
            Some(first) => {
                self.counts.repeat_attestations += 1;
                return Some(self.verdict(subject, first.0, first.1, None));
            }
            None => self.judge(attestation),
        };
        if let Some(conn) = self.conns.get_mut(&subject) {
            conn.verdict = Some((outcome, stamp));
            conn.alive_ms = now_ms;
            conn.reported = false;
        }
        let event = event_for(outcome).map(|(severity, code)| ViolationEvent {
            at_tick: tick,
            subject,
            kind: ViolationKind::Integrity,
            severity,
            detail: ViolationDetail {
                code,
                observed: 0.0,
                limit: 0.0,
                suppressed: 0,
            },
        });
        Some(self.verdict(subject, outcome, stamp, event))
    }

    /// Records a heartbeat. One whose `seq` does not increase, one before the connection's
    /// attestation, or one from a connection the monitor does not know is ignored and counted.
    pub fn heartbeat(&mut self, subject: SubjectId, heartbeat: &Heartbeat, now_ms: u64) {
        match self.conns.get_mut(&subject) {
            Some(conn) if conn.verdict.is_some() && heartbeat.seq > conn.last_seq => {
                conn.last_seq = heartbeat.seq;
                conn.alive_ms = conn.alive_ms.max(now_ms);
                conn.reported = false;
            }
            _ => self.counts.ignored_heartbeats += 1,
        }
    }

    /// Reports connections that did not attest within twice `heartbeat_s` of connecting
    /// (`NotAttested`) or whose heartbeats stopped for twice `heartbeat_s` (`HeartbeatStopped`),
    /// each stop once. Apply every heartbeat received first: [`IntegrityMonitor::step`] does
    /// both, so a server hitch does not flag everyone.
    pub fn poll(&mut self, tick: u64, now_ms: u64) -> Vec<IntegrityVerdict> {
        let window = self.policy.window_ms();
        let limit_s = window as f32 / 1000.0;
        let mut found = Vec::new();
        for (subject, conn) in &mut self.conns {
            if conn.reported {
                continue;
            }
            let since = now_ms.saturating_sub(conn.alive_ms);
            if since < window {
                continue;
            }
            conn.reported = true;
            let (outcome, code, stamp) = match conn.verdict {
                None => (IntegrityOutcome::NotAttested, NOT_ATTESTED, None),
                Some((_, stamp)) => (IntegrityOutcome::HeartbeatStopped, HEARTBEAT_STOPPED, stamp),
            };
            let event = ViolationEvent {
                at_tick: tick,
                subject: *subject,
                kind: ViolationKind::Integrity,
                severity: Severity::Info,
                detail: ViolationDetail {
                    code,
                    observed: since as f32 / 1000.0,
                    limit: limit_s,
                    suppressed: 0,
                },
            };
            found.push((*subject, outcome, stamp, event));
        }
        found
            .into_iter()
            .map(|(subject, outcome, stamp, event)| {
                self.verdict(subject, outcome, stamp, Some(event))
            })
            .collect()
    }

    /// Applies every heartbeat received since the last call, then polls. The order is the
    /// point: after a server stall the backlog's heartbeats count before anyone is judged.
    pub fn step(
        &mut self,
        heartbeats: impl IntoIterator<Item = (SubjectId, Heartbeat)>,
        tick: u64,
        now_ms: u64,
    ) -> Vec<IntegrityVerdict> {
        for (subject, heartbeat) in heartbeats {
            self.heartbeat(subject, &heartbeat, now_ms);
        }
        self.poll(tick, now_ms)
    }

    /// The session stamp the server recorded for a connection (see [`IntegrityVerdict::stamp`]).
    pub fn stamp(&self, subject: SubjectId) -> Option<IntegrityStamp> {
        self.conns
            .get(&subject)
            .and_then(|c| c.verdict)
            .and_then(|v| v.1)
    }

    /// The connection's first verdict, if it attested.
    pub fn outcome(&self, subject: SubjectId) -> Option<IntegrityOutcome> {
        self.conns
            .get(&subject)
            .and_then(|c| c.verdict)
            .map(|v| v.0)
    }

    pub fn counts(&self) -> IntegrityCounts {
        IntegrityCounts {
            connections: u32::try_from(self.conns.len()).unwrap_or(u32::MAX),
            ..self.counts
        }
    }

    fn judge(&self, attestation: &Attestation) -> (IntegrityOutcome, Option<IntegrityStamp>) {
        match attestation.stamp {
            IntegrityStamp::Dev if self.policy.accepts_dev() => {
                (IntegrityOutcome::DevAccepted, Some(IntegrityStamp::Dev))
            }
            IntegrityStamp::Dev => (IntegrityOutcome::DevRefused, Some(IntegrityStamp::Dev)),
            IntegrityStamp::Signed => match self.accepted.by_id.get(&attestation.manifest) {
                None => (IntegrityOutcome::Mismatch(UNKNOWN_MANIFEST), None),
                Some(a) if a.executable != attestation.executable => {
                    (IntegrityOutcome::Mismatch(EXECUTABLE), None)
                }
                Some(a) if a.modules != attestation.modules => {
                    (IntegrityOutcome::Mismatch(MODULES), None)
                }
                Some(_) => (IntegrityOutcome::Ok, Some(IntegrityStamp::Signed)),
            },
        }
    }

    fn verdict(
        &self,
        subject: SubjectId,
        outcome: IntegrityOutcome,
        stamp: Option<IntegrityStamp>,
        event: Option<ViolationEvent>,
    ) -> IntegrityVerdict {
        // A dev build on a server that accepts one (editor, PIE, a dev server) is never
        // disconnected for a stopped heartbeat: a client paused in a debugger stops beating
        // (ACHT-10). The event is still filed. Only a `tools` build accepts dev at all.
        let dev_pause = outcome == IntegrityOutcome::HeartbeatStopped
            && stamp == Some(IntegrityStamp::Dev)
            && self.policy.accepts_dev();
        let passes = dev_pause
            || matches!(
                outcome,
                IntegrityOutcome::Ok | IntegrityOutcome::DevAccepted
            );
        IntegrityVerdict {
            subject,
            outcome,
            stamp,
            disconnect: self.policy.required && !passes,
            event,
        }
    }
}

/// The severity and reason code of an attestation's event. A mismatch against a known manifest
/// is `Review`; everything else is `Info`, since it is usually a stale install or the network
/// and the disconnect is its only automatic consequence. Never `Restrict`.
fn event_for(outcome: IntegrityOutcome) -> Option<(Severity, u16)> {
    match outcome {
        IntegrityOutcome::Ok | IntegrityOutcome::DevAccepted => None,
        IntegrityOutcome::Mismatch(code @ (EXECUTABLE | MODULES)) => Some((Severity::Review, code)),
        IntegrityOutcome::Mismatch(code) => Some((Severity::Info, code)),
        IntegrityOutcome::DevRefused => Some((Severity::Info, DEV_REFUSED)),
        IntegrityOutcome::NotAttested => Some((Severity::Info, NOT_ATTESTED)),
        IntegrityOutcome::HeartbeatStopped => Some((Severity::Info, HEARTBEAT_STOPPED)),
    }
}
