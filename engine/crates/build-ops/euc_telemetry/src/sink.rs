//! Sinks: where `emit` puts an event.
//!
//! [`BatchingSink`] is the default. Its ring is allocated once; `emit` checks consent and
//! sampling, then moves the event into the ring under a short lock and returns. When the ring
//! is full a droppable event (performance first) makes room; crash and economy events are never
//! dropped. The upload job drains it in batches ([`BatchingSink::drain`]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use crate::consent::Consent;
use crate::event::{EventClass, EventRegistry, TelemetryEvent};

/// The ring's capacity in events.
pub const RING_EVENTS: usize = 4096;

/// Where events go.
pub trait TelemetrySink: Send + Sync + 'static {
    /// Non-blocking. Returns false if the event was not kept (consent, sampling, a full ring).
    fn emit(&self, event: TelemetryEvent) -> bool;
}

/// Keeps nothing. The sink when consent is off or upload is switched off.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullSink;

impl TelemetrySink for NullSink {
    fn emit(&self, _event: TelemetryEvent) -> bool {
        false
    }
}

/// Keeps every event in memory, for tests.
#[derive(Debug, Default)]
pub struct MemorySink {
    events: Mutex<Vec<TelemetryEvent>>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    /// The events emitted so far.
    pub fn events(&self) -> Vec<TelemetryEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }
}

impl TelemetrySink for MemorySink {
    fn emit(&self, event: TelemetryEvent) -> bool {
        match self.events.lock() {
            Ok(mut e) => {
                e.push(event);
                true
            }
            Err(_) => false,
        }
    }
}

/// Counters a [`BatchingSink`] keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SinkStats {
    pub kept: u64,
    /// Refused because consent does not cover the event's class.
    pub refused: u64,
    /// Skipped by the event's sampling.
    pub sampled_out: u64,
    /// Dropped because the ring was full (performance and other droppable events only).
    pub dropped: u64,
}

/// The default sink: consent, sampling and a fixed ring that the upload job drains.
pub struct BatchingSink {
    registry: Arc<EventRegistry>,
    consent: AtomicU8,
    ring: Mutex<VecDeque<TelemetryEvent>>,
    capacity: usize,
    counters: Vec<AtomicU32>,
    kept: AtomicU64,
    refused: AtomicU64,
    sampled_out: AtomicU64,
    dropped: AtomicU64,
}

impl BatchingSink {
    /// A sink for `registry`'s events with a ring of [`RING_EVENTS`].
    pub fn new(registry: Arc<EventRegistry>, consent: Consent) -> Self {
        Self::with_capacity(registry, consent, RING_EVENTS)
    }

    /// A sink with a ring of `capacity` events (at least 2).
    pub fn with_capacity(registry: Arc<EventRegistry>, consent: Consent, capacity: usize) -> Self {
        let capacity = capacity.max(2);
        let counters = registry
            .schemas()
            .iter()
            .map(|_| AtomicU32::new(0))
            .collect();
        Self {
            registry,
            consent: AtomicU8::new(consent.to_u8()),
            ring: Mutex::new(VecDeque::with_capacity(capacity)),
            capacity,
            counters,
            kept: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            sampled_out: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }

    /// The registry the sink checks against.
    pub fn registry(&self) -> &Arc<EventRegistry> {
        &self.registry
    }

    /// Changes the consent level. Lowering it also discards events the new level does not cover.
    pub fn set_consent(&self, consent: Consent) {
        self.consent.store(consent.to_u8(), Ordering::Relaxed);
        if let Ok(mut ring) = self.ring.lock() {
            let registry = &self.registry;
            ring.retain(|e| {
                registry
                    .schema(e.name)
                    .is_some_and(|s| consent.allows(s.class))
            });
        }
    }

    pub fn consent(&self) -> Consent {
        Consent::from_u8(self.consent.load(Ordering::Relaxed))
    }

    /// Events waiting in the ring.
    pub fn len(&self) -> usize {
        self.ring.lock().map(|r| r.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// True once the ring is half full: the upload job should not wait for its interval.
    pub fn half_full(&self) -> bool {
        self.len() * 2 >= self.capacity
    }

    pub fn stats(&self) -> SinkStats {
        SinkStats {
            kept: self.kept.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
            sampled_out: self.sampled_out.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
        }
    }

    /// Takes up to `max` events, oldest first, crash and economy events ahead of the rest.
    pub fn drain(&self, max: usize) -> Vec<TelemetryEvent> {
        let Ok(mut ring) = self.ring.lock() else {
            return Vec::new();
        };
        let registry = &self.registry;
        let critical = |e: &TelemetryEvent| {
            registry
                .schema(e.name)
                .is_some_and(|s| !s.class.droppable())
        };
        let mut out = Vec::with_capacity(max.min(ring.len()));
        let mut i = 0;
        while i < ring.len() && out.len() < max {
            if critical(&ring[i]) {
                if let Some(e) = ring.remove(i) {
                    out.push(e);
                }
            } else {
                i += 1;
            }
        }
        while out.len() < max {
            match ring.pop_front() {
                Some(e) => out.push(e),
                None => break,
            }
        }
        out
    }

    /// Puts events back at the front (an upload that failed and was not spooled).
    pub fn requeue(&self, events: Vec<TelemetryEvent>) {
        if let Ok(mut ring) = self.ring.lock() {
            for e in events.into_iter().rev() {
                ring.push_front(e);
            }
        }
    }
}

impl TelemetrySink for BatchingSink {
    fn emit(&self, event: TelemetryEvent) -> bool {
        let Some(schema) = self.registry.schema(event.name) else {
            self.refused.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        if !self.consent().allows(schema.class) {
            self.refused.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        if schema.sample_every > 1 {
            let n = self.counters[usize::from(event.name.0)].fetch_add(1, Ordering::Relaxed);
            if !n.is_multiple_of(schema.sample_every) {
                self.sampled_out.fetch_add(1, Ordering::Relaxed);
                return false;
            }
        }
        let class = schema.class;
        let Ok(mut ring) = self.ring.lock() else {
            return false;
        };
        if ring.len() >= self.capacity {
            let registry = &self.registry;
            let class_of = |e: &TelemetryEvent| {
                registry
                    .schema(e.name)
                    .map_or(EventClass::Perf, |s| s.class)
            };
            // Room comes from the oldest performance event, then (for anything but a new
            // performance sample) the oldest droppable one.
            let oldest_perf = ring.iter().position(|e| class_of(e) == EventClass::Perf);
            let victim = if class == EventClass::Perf {
                oldest_perf
            } else {
                oldest_perf.or_else(|| ring.iter().position(|e| class_of(e).droppable()))
            };
            match victim {
                Some(i) => {
                    ring.remove(i);
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
                None if class.droppable() => {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                    return false;
                }
                // Every event in the ring must be kept and so must this one: the ring grows.
                None => {}
            }
        }
        ring.push_back(event);
        self.kept.fetch_add(1, Ordering::Relaxed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{BuildId, Prop, SessionId};

    fn perf(r: &EventRegistry, t: f64) -> TelemetryEvent {
        r.event(
            "perf.hitch",
            t,
            SessionId(1),
            None,
            BuildId(1),
            &[
                ("frame_ms", Prop::Float(40.0)),
                ("budget_ms", Prop::Float(16.0)),
                ("cell", Prop::Int(0)),
            ],
        )
        .unwrap()
    }

    fn crash(r: &EventRegistry, t: f64) -> TelemetryEvent {
        r.event(
            "crash",
            t,
            SessionId(1),
            None,
            BuildId(1),
            &[
                ("top_frame", Prop::Str("main".into())),
                ("frames", Prop::Int(3)),
            ],
        )
        .unwrap()
    }

    #[test]
    fn consent_off_keeps_nothing() {
        let r = Arc::new(EventRegistry::engine().unwrap());
        let sink = BatchingSink::new(r.clone(), Consent::None);
        assert!(!sink.emit(perf(&r, 0.0)));
        assert!(!sink.emit(crash(&r, 0.0)));
        assert!(sink.is_empty());
        sink.set_consent(Consent::Crashes);
        assert!(!sink.emit(perf(&r, 0.0)));
        assert!(sink.emit(crash(&r, 0.0)));
        assert_eq!(sink.stats().refused, 3);
        assert!(!NullSink.emit(perf(&r, 0.0)));
    }

    #[test]
    fn a_full_ring_drops_performance_and_never_crashes() {
        let r = Arc::new(EventRegistry::engine().unwrap());
        let sink = BatchingSink::with_capacity(r.clone(), Consent::Full, 4);
        for i in 0..4 {
            assert!(sink.emit(perf(&r, i as f64)));
        }
        assert!(sink.half_full());
        // A crash pushes out the oldest perf event; a fifth perf event pushes out the next.
        assert!(sink.emit(crash(&r, 9.0)));
        assert!(sink.emit(perf(&r, 10.0)));
        assert_eq!(sink.stats().dropped, 2);
        for i in 0..6 {
            assert!(sink.emit(crash(&r, 20.0 + i as f64)));
        }
        assert!(
            !sink.emit(perf(&r, 30.0)),
            "only crashes left: perf is dropped"
        );
        let drained = sink.drain(100);
        assert_eq!(
            drained
                .iter()
                .filter(|e| r.schema(e.name).unwrap().class == EventClass::Crash)
                .count(),
            7
        );
        assert!(sink.is_empty());
    }

    #[test]
    fn drain_takes_crashes_first_and_requeue_restores_order() {
        let r = Arc::new(EventRegistry::engine().unwrap());
        let sink = BatchingSink::new(r.clone(), Consent::Full);
        sink.emit(perf(&r, 1.0));
        sink.emit(perf(&r, 2.0));
        sink.emit(crash(&r, 3.0));
        let first = sink.drain(2);
        assert_eq!(first[0].time_s, 3.0);
        assert_eq!(first[1].time_s, 1.0);
        sink.requeue(first);
        let all = sink.drain(10);
        assert_eq!(
            all.iter().map(|e| e.time_s).collect::<Vec<_>>(),
            [3.0, 1.0, 2.0]
        );
    }

    #[test]
    fn sampling_keeps_one_in_n() {
        let mut reg = EventRegistry::new();
        reg.extend(
            r#"[(name: "game.step", owner: "game", class: Gameplay, sample_every: 4, props: [])]"#,
        )
        .unwrap();
        let r = Arc::new(reg);
        let sink = BatchingSink::new(r.clone(), Consent::Full);
        let kept = (0..16)
            .filter(|_| {
                sink.emit(
                    r.event("game.step", 0.0, SessionId(1), None, BuildId(1), &[])
                        .unwrap(),
                )
            })
            .count();
        assert_eq!(kept, 4);
        assert_eq!(sink.stats().sampled_out, 12);
    }

    /// What `bench_emit` times, checked in every `cargo test` without a clock (VER-29): 4,000
    /// built `perf.*` events into a ring with room for them are each kept, in order, and none
    /// is refused, sampled out or dropped.
    #[test]
    fn emit_keeps_every_event_in_a_ring_with_room() {
        let r = Arc::new(EventRegistry::engine().unwrap());
        let sink = BatchingSink::new(r.clone(), Consent::Full);
        for i in 0..4000 {
            assert!(sink.emit(perf(&r, i as f64)), "event {i}");
        }
        assert_eq!(
            sink.stats(),
            SinkStats {
                kept: 4000,
                refused: 0,
                sampled_out: 0,
                dropped: 0,
            }
        );
        let times: Vec<f64> = sink.drain(usize::MAX).iter().map(|e| e.time_s).collect();
        assert_eq!(times, (0..4000).map(f64::from).collect::<Vec<_>>());
    }

    /// The module spec's Performance budgets row "`emit` on the sim or frame thread" (≤ 200 ns,
    /// hard limit 1 µs): `BatchingSink::emit` of a built `perf.*` event into a ring with room,
    /// recorded per emit (VER-29). Run it optimised:
    /// `cargo test --release -p euc_telemetry --lib -- --ignored bench_emit`.
    #[test]
    #[ignore = "a benchmark: run it with --release -- --ignored"]
    #[allow(clippy::disallowed_methods)] // Times the sink on the wall clock; not sim code.
    fn bench_emit() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        const EMITS: usize = 4000;
        let r = Arc::new(EventRegistry::engine().unwrap());
        let sink = BatchingSink::new(r.clone(), Consent::Full);
        let pass = || {
            // Built and the ring emptied outside the timed part: the row times `emit` alone.
            let events: Vec<_> = (0..EMITS).map(|i| perf(&r, i as f64)).collect();
            sink.drain(usize::MAX);
            let start = web_time::Instant::now();
            for e in events {
                std::hint::black_box(sink.emit(e));
            }
            start.elapsed().as_secs_f64() * 1.0e9 / EMITS as f64
        };
        pass();
        let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
            .map(|_| pass())
            .collect();
        euc_verify_harness::bench::record("euc_telemetry::bench_emit", "ns", &samples);
    }
}
