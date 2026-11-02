//! Region policies (TELE-10): what ingest keeps in each residency region and for how long, and
//! whether crash reports may be kept there without the player's crash consent.
//!
//! The engine ships the format and its checks, not a policy. Each game's document is written and
//! signed off by a person; an ingest will not serve a region the document does not name, and
//! keeping crashes without consent needs a named approver.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::TelemetryError;

/// The longest region id.
pub const MAX_REGION_LEN: usize = 16;

/// Whether `region` is a region id: 1 to [`MAX_REGION_LEN`] characters of `[a-z0-9-]`. Region ids
/// travel in a request header and in spool file names, so nothing else is accepted.
pub fn valid_region(region: &str) -> bool {
    (1..=MAX_REGION_LEN).contains(&region.len())
        && region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// One region's entry in the policy document.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionPolicy {
    pub region: String,
    /// Crash reports are kept here even when the player has not consented to crash reports
    /// (legitimate interest). Off unless a person has signed it off in `approved_by`.
    #[serde(default)]
    pub crashes_without_consent: bool,
    /// Days a crash report is kept.
    pub crash_retention_days: u32,
    /// Days every other event is kept.
    pub event_retention_days: u32,
    /// The person who signed this entry off.
    #[serde(default)]
    pub approved_by: String,
    /// When they did, `YYYY-MM-DD`.
    #[serde(default)]
    pub approved_on: String,
}

impl RegionPolicy {
    /// Seconds a crash report is kept.
    pub fn crash_retention_s(&self) -> u64 {
        u64::from(self.crash_retention_days) * 86_400
    }

    /// Seconds an event is kept.
    pub fn event_retention_s(&self) -> u64 {
        u64::from(self.event_retention_days) * 86_400
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    regions: Vec<RegionPolicy>,
}

/// The policy document: one entry per region an ingest may serve.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionPolicies {
    by_region: BTreeMap<String, RegionPolicy>,
}

impl RegionPolicies {
    /// Reads the RON document `(regions: [ ... ])`. Refuses an invalid or repeated region id,
    /// a retention of zero days, and keeping crashes without consent with no approver.
    pub fn from_ron(text: &str) -> Result<Self, TelemetryError> {
        let doc: Document =
            ron::from_str(text).map_err(|e| TelemetryError::Policy(e.to_string()))?;
        Self::new(doc.regions)
    }

    /// The same checks as [`RegionPolicies::from_ron`], on entries built in code.
    pub fn new(entries: Vec<RegionPolicy>) -> Result<Self, TelemetryError> {
        let mut by_region = BTreeMap::new();
        for p in entries {
            let refuse = |m: &str| Err(TelemetryError::Policy(format!("{}: {m}", p.region)));
            if !valid_region(&p.region) {
                return refuse("not a region id (1 to 16 of a-z, 0-9 and -)");
            }
            if p.crash_retention_days == 0 || p.event_retention_days == 0 {
                return refuse("retention must be at least one day");
            }
            if p.crashes_without_consent && p.approved_by.trim().is_empty() {
                return refuse("keeping crashes without consent needs approved_by");
            }
            if by_region.contains_key(&p.region) {
                return refuse("listed twice");
            }
            by_region.insert(p.region.clone(), p);
        }
        Ok(Self { by_region })
    }

    /// The entry for `region`.
    pub fn get(&self, region: &str) -> Option<&RegionPolicy> {
        self.by_region.get(region)
    }

    /// Every region the document names, in order.
    pub fn regions(&self) -> impl Iterator<Item = &str> {
        self.by_region.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_ids_are_short_lowercase_tokens() {
        for ok in ["eu", "us-east-1", "a", "0123456789abcdef"] {
            assert!(valid_region(ok), "{ok}");
        }
        for bad in ["", "EU", "eu west", "eu/../x", "0123456789abcdefg", "é"] {
            assert!(!valid_region(bad), "{bad}");
        }
    }

    #[test]
    fn the_document_reads_and_defaults_to_no_crashes_without_consent() {
        let p = RegionPolicies::from_ron(
            r#"(regions: [(region: "test-a", crash_retention_days: 2, event_retention_days: 1)])"#,
        )
        .unwrap();
        let a = p.get("test-a").unwrap();
        assert!(!a.crashes_without_consent);
        assert_eq!(a.crash_retention_s(), 2 * 86_400);
        assert_eq!(p.regions().collect::<Vec<_>>(), ["test-a"]);
    }
}
