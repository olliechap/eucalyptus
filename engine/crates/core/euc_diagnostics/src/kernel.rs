//! The kernel's side of diagnostics: its latency markers as metrics.

use euc_kernel::{LatencyMarkers, LATENCY_SPANS};

use crate::{MetricDesc, Metrics};

/// The `euc.kernel.latency.*` gauges, one per [`LATENCY_SPANS`] entry, in microseconds.
pub const LATENCY_METRICS: [MetricDesc; 5] = [
    MetricDesc::gauge(
        LATENCY_SPANS[0].0,
        "us",
        "Input sample to sim start, last frame",
    ),
    MetricDesc::gauge(LATENCY_SPANS[1].0, "us", "Sim start to sim end, last frame"),
    MetricDesc::gauge(
        LATENCY_SPANS[2].0,
        "us",
        "Sim end to render submit, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[3].0,
        "us",
        "Render submit to present, last frame",
    ),
    MetricDesc::gauge(
        LATENCY_SPANS[4].0,
        "us",
        "Input sample to present, last frame",
    ),
];

/// Sets each latency gauge from `markers`. A span the frame missed keeps its last value.
pub fn publish_latency(metrics: &Metrics, markers: &LatencyMarkers) {
    for (name, us) in markers.metrics() {
        if let Some(us) = us {
            metrics.set_gauge(name, i64::try_from(us).unwrap_or(i64::MAX));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MetricRegistry;
    use euc_kernel::{LatencyLog, LatencyPoint};

    #[test]
    fn latency_markers_publish_as_registered_gauges() {
        let registry = MetricRegistry::new();
        registry.register_all(&LATENCY_METRICS).unwrap();
        let mut log = LatencyLog::new();
        for (i, point) in LatencyPoint::ALL.into_iter().enumerate() {
            log.mark(point, 1_000_000 * i as u64);
        }
        let metrics = Metrics::new();
        publish_latency(&metrics, log.last());
        let rows = registry.snapshot(&metrics, "euc.kernel.latency.");
        let value = |name: &str| rows.iter().find(|row| row.name == name).unwrap().value;
        assert_eq!(rows.len(), 5);
        assert_eq!(value("euc.kernel.latency.sim_us"), 1_000.0);
        assert_eq!(value("euc.kernel.latency.input_to_present_us"), 4_000.0);
    }
}
