//! The metric catalogue: which `euc.<module>.<name>` metrics exist, their kind and unit.
//!
//! Modules register their metric descriptions at startup (transport registers the
//! `euc.net.transport.*` set); this crate supplies the registry and does not invent module
//! metrics. Names are static strings checked for the `euc.<module>.<name>` shape, and the
//! catalogue is capped at [`MAX_METRICS`], so per-entity or per-player names cannot creep in.
//! Values live in [`Metrics`]; [`MetricRegistry::snapshot`] joins the two.

use std::sync::Mutex;

use crate::{MetricKey, Metrics, Recorded};

/// The most metrics one registry holds.
pub const MAX_METRICS: usize = 4096;

/// How a metric's value behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MetricKind {
    /// Only goes up; read with [`Metrics::get`].
    Counter,
    /// The last value set; read with [`Metrics::gauge`].
    Gauge,
    /// Samples recorded with [`Metrics::record`] and bucketed; read with [`Metrics::recorded`].
    Histogram,
}

/// One registered metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetricDesc {
    pub name: &'static str,
    pub kind: MetricKind,
    /// `count`, `bytes`, `us`, `bytes/s`, `permille` and so on.
    pub unit: &'static str,
    pub help: &'static str,
}

impl MetricDesc {
    pub const fn counter(name: &'static str, unit: &'static str, help: &'static str) -> Self {
        Self {
            name,
            kind: MetricKind::Counter,
            unit,
            help,
        }
    }

    pub const fn gauge(name: &'static str, unit: &'static str, help: &'static str) -> Self {
        Self {
            name,
            kind: MetricKind::Gauge,
            unit,
            help,
        }
    }

    pub const fn histogram(name: &'static str, unit: &'static str, help: &'static str) -> Self {
        Self {
            name,
            kind: MetricKind::Histogram,
            unit,
            help,
        }
    }
}

/// Why a registration was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetricError {
    /// The name is not `euc.<module>.<name>` in lower case.
    BadName(&'static str),
    /// The name is registered with a different kind or unit.
    Conflict(&'static str),
    /// The registry holds [`MAX_METRICS`] already.
    Full,
}

impl std::fmt::Display for MetricError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MetricError::BadName(name) => {
                write!(f, "metric name {name} is not euc.<module>.<name>")
            }
            MetricError::Conflict(name) => {
                write!(f, "metric {name} is already registered differently")
            }
            MetricError::Full => write!(f, "the metric registry is full ({MAX_METRICS})"),
        }
    }
}

impl std::error::Error for MetricError {}

/// True for `euc.<module>.<name>`: at least three dot-separated parts of `a-z`, `0-9` and `_`,
/// starting with `euc`.
pub fn is_valid_metric_name(name: &str) -> bool {
    let mut parts = name.split('.');
    if parts.next() != Some("euc") {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    rest.len() >= 2
        && rest.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// One row of a [`MetricRegistry::snapshot`].
#[derive(Clone, Debug, PartialEq)]
pub struct MetricRow {
    pub name: &'static str,
    pub kind: MetricKind,
    pub unit: &'static str,
    /// A counter's count (named increments plus recorded samples' sum), a gauge's value, or a
    /// histogram's number of samples.
    pub value: f64,
    /// False for a gauge with no value right now, such as the GPU frame time while passes are
    /// not timed: its `value` is 0 and means nothing.
    pub measured: bool,
    /// The merged samples of a histogram, or of a counter that was recorded by key.
    pub recorded: Option<Recorded>,
}

/// The catalogue of registered metrics.
#[derive(Default)]
pub struct MetricRegistry {
    descs: Mutex<Vec<MetricDesc>>,
}

impl MetricRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers one metric. Registering the same description again is a no-op, so two
    /// endpoints in one process can both register transport's set.
    pub fn register(&self, desc: MetricDesc) -> Result<(), MetricError> {
        if !is_valid_metric_name(desc.name) {
            return Err(MetricError::BadName(desc.name));
        }
        let mut descs = self.descs.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = descs.iter().find(|d| d.name == desc.name) {
            return if existing.kind == desc.kind && existing.unit == desc.unit {
                Ok(())
            } else {
                Err(MetricError::Conflict(desc.name))
            };
        }
        if descs.len() >= MAX_METRICS {
            return Err(MetricError::Full);
        }
        descs.push(desc);
        Ok(())
    }

    /// Registers a module's whole set; stops at the first refusal.
    pub fn register_all(&self, descs: &[MetricDesc]) -> Result<(), MetricError> {
        descs.iter().try_for_each(|d| self.register(*d))
    }

    /// The interned key of a registered metric, for [`Metrics::record`]. Keys stay valid for
    /// the registry's life: metrics are never unregistered.
    pub fn key(&self, name: &'static str) -> Option<MetricKey> {
        let descs = self.descs.lock().unwrap_or_else(|p| p.into_inner());
        let index = descs.iter().position(|d| d.name == name)?;
        u32::try_from(index).ok().map(MetricKey)
    }

    /// The metric a key names.
    pub fn desc(&self, key: MetricKey) -> Option<MetricDesc> {
        let descs = self.descs.lock().unwrap_or_else(|p| p.into_inner());
        descs.get(key.index()).copied()
    }

    pub fn get(&self, name: &str) -> Option<MetricDesc> {
        let descs = self.descs.lock().unwrap_or_else(|p| p.into_inner());
        descs.iter().find(|d| d.name == name).copied()
    }

    /// Registered metrics whose names start with `prefix`, sorted by name.
    pub fn list(&self, prefix: &str) -> Vec<MetricDesc> {
        let descs = self.descs.lock().unwrap_or_else(|p| p.into_inner());
        let mut out: Vec<MetricDesc> = descs
            .iter()
            .filter(|d| d.name.starts_with(prefix))
            .copied()
            .collect();
        out.sort_by_key(|d| d.name);
        out
    }

    pub fn len(&self) -> usize {
        self.descs.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The current value of every registered metric under `prefix`, read from `metrics`.
    /// Recorded samples count as of the last [`Metrics::merge`].
    pub fn snapshot(&self, metrics: &Metrics, prefix: &str) -> Vec<MetricRow> {
        self.list(prefix)
            .into_iter()
            .map(|d| {
                let recorded = self
                    .key(d.name)
                    .map(|key| metrics.recorded(key))
                    .filter(|r| r.count > 0 || d.kind == MetricKind::Histogram);
                let value = match d.kind {
                    MetricKind::Counter => {
                        metrics.get(d.name) as f64 + recorded.as_ref().map_or(0.0, |r| r.sum)
                    }
                    MetricKind::Gauge => metrics.gauge(d.name) as f64,
                    MetricKind::Histogram => recorded.as_ref().map_or(0.0, |r| r.count as f64),
                };
                MetricRow {
                    name: d.name,
                    kind: d.kind,
                    unit: d.unit,
                    value,
                    measured: d.kind != MetricKind::Gauge || metrics.has_gauge(d.name),
                    recorded,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENT: MetricDesc = MetricDesc::counter("euc.net.transport.packets_sent", "count", "");

    #[test]
    fn names_are_checked_and_registration_is_idempotent() {
        assert!(is_valid_metric_name("euc.net.transport.srtt_us"));
        assert!(!is_valid_metric_name("euc.net"));
        assert!(!is_valid_metric_name("net.transport.x"));
        assert!(!is_valid_metric_name("euc.net.Player42"));
        assert!(!is_valid_metric_name("euc..x"));
        let registry = MetricRegistry::new();
        registry.register(SENT).unwrap();
        registry.register(SENT).unwrap();
        assert_eq!(registry.len(), 1);
        assert_eq!(
            registry.register(MetricDesc::gauge(SENT.name, "count", "")),
            Err(MetricError::Conflict(SENT.name))
        );
        assert_eq!(
            registry.register(MetricDesc::gauge("euc.Bad", "", "")),
            Err(MetricError::BadName("euc.Bad"))
        );
    }

    #[test]
    fn snapshots_read_values_by_prefix() {
        let registry = MetricRegistry::new();
        registry
            .register_all(&[
                SENT,
                MetricDesc::gauge("euc.net.transport.connections", "count", ""),
                MetricDesc::counter("euc.audio.voices", "count", ""),
            ])
            .unwrap();
        let metrics = Metrics::new();
        metrics.inc(SENT.name, 3);
        metrics.set_gauge("euc.net.transport.connections", 2);
        let rows = registry.snapshot(&metrics, "euc.net.");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "euc.net.transport.connections");
        assert_eq!(rows[0].value, 2.0);
        assert_eq!(rows[1].value, 3.0);

        registry
            .register(MetricDesc::histogram("euc.net.transport.rtt_us", "us", ""))
            .unwrap();
        let rtt = registry.key("euc.net.transport.rtt_us").unwrap();
        assert_eq!(registry.desc(rtt).unwrap().kind, MetricKind::Histogram);
        metrics.record(rtt, 3.0);
        metrics.record(rtt, 30.0);
        metrics.record(registry.key(SENT.name).unwrap(), 2.0);
        metrics.merge();
        let rows = registry.snapshot(&metrics, "euc.net.");
        let row = rows
            .iter()
            .find(|r| r.name == "euc.net.transport.rtt_us")
            .unwrap();
        assert_eq!(row.value, 2.0);
        assert_eq!(
            row.recorded.as_ref().unwrap().histogram.counts(),
            &[0, 1, 0, 1, 0]
        );
        let sent = rows.iter().find(|r| r.name == SENT.name).unwrap();
        assert_eq!(sent.value, 5.0, "named increments plus recorded samples");
    }

    #[test]
    fn the_registry_is_capped() {
        let registry = MetricRegistry::new();
        let names: Vec<&'static str> = (0..MAX_METRICS)
            .map(|i| &*Box::leak(format!("euc.test.m{i}").into_boxed_str()))
            .collect();
        for name in &names {
            registry
                .register(MetricDesc::counter(name, "", ""))
                .unwrap();
        }
        assert_eq!(
            registry.register(MetricDesc::counter("euc.test.over", "", "")),
            Err(MetricError::Full)
        );
    }
}
