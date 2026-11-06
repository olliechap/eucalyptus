//! Region policies (TELE-10): what ingest keeps in each residency region and for how long.
//!
//! The engine ships the format and its checks, not a policy. Each game's document is written and
//! signed off by a person. Every entry names who approved it, when, and where the signed policy it
//! implements is kept; an ingest will not serve a region the document does not name.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::TelemetryError;

/// The longest region id.
pub const MAX_REGION_LEN: usize = 16;

/// Whether `region` is a residency region id: 1 to [`MAX_REGION_LEN`] characters of `[a-z0-9-]`,
/// starting with a letter or digit. Region ids travel in a request header and in spool file
/// names, so nothing else is accepted. Telemetry's own format: it is not a fleet region.
pub fn valid_region(region: &str) -> bool {
    let b = region.as_bytes();
    (1..=MAX_REGION_LEN).contains(&b.len())
        && b[0] != b'-'
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Whether `date` is a real calendar date written `YYYY-MM-DD`.
fn valid_date(date: &str) -> bool {
    let b = date.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |s: &str| -> Option<u32> {
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())
            .flatten()
    };
    let (Some(y), Some(m), Some(d)) = (num(&date[..4]), num(&date[5..7]), num(&date[8..])) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    y >= 1 && (1..=days).contains(&d)
}

/// One region's entry in the policy document. Every field is required except
/// `crashes_without_consent`, which is off when missing.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionPolicy {
    /// The residency region ([`valid_region`]).
    pub region: String,
    /// Days a crash report is kept, at least 1.
    pub crash_retention_days: u32,
    /// Days every other event is kept, at least 1.
    pub event_retention_days: u32,
    /// Who signed this entry off.
    pub approved_by: String,
    /// When, as `YYYY-MM-DD`.
    pub approved_on: String,
    /// Where the signed policy this entry implements is kept.
    pub document: String,
    /// Whether ingest stores a minimal crash report from a player who has not chosen yet
    /// (declared `unasked`) in this region (TELE-14). The switch is off unless the entry, signed
    /// like every entry, turns it on; the engine never turns it on.
    #[serde(default)]
    pub crashes_without_consent: bool,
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
    game: String,
    regions: Vec<RegionPolicy>,
}

/// One game's policy document: an entry per residency region any of its ingests may serve.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionPolicies {
    game: String,
    by_region: BTreeMap<String, RegionPolicy>,
}

impl RegionPolicies {
    /// Reads the RON document `(game: "...", regions: [ ... ])`. See [`RegionPolicies::new`] for
    /// what it refuses; an unknown field is refused too.
    pub fn from_ron(text: &str) -> Result<Self, TelemetryError> {
        let doc: Document =
            ron::from_str(text).map_err(|e| TelemetryError::Policy(e.to_string()))?;
        Self::new(&doc.game, doc.regions)
    }

    /// The document for `game`. Refuses an empty game; an invalid or repeated region; a retention
    /// of zero days; and, for every entry, an empty `approved_by` or `document` or an
    /// `approved_on` that is not a real `YYYY-MM-DD` date.
    pub fn new(game: &str, entries: Vec<RegionPolicy>) -> Result<Self, TelemetryError> {
        if game.trim().is_empty() {
            return Err(TelemetryError::Policy("the document names no game".into()));
        }
        let mut by_region = BTreeMap::new();
        for p in entries {
            let refuse = |m: &str| Err(TelemetryError::Policy(format!("{:?}: {m}", p.region)));
            if !valid_region(&p.region) {
                return refuse("not a region id (1 to 16 of a-z, 0-9 and -, not starting with -)");
            }
            if p.crash_retention_days == 0 || p.event_retention_days == 0 {
                return refuse("retention must be at least one day");
            }
            if p.approved_by.trim().is_empty() {
                return refuse("approved_by is empty");
            }
            if !valid_date(&p.approved_on) {
                return refuse("approved_on is not a YYYY-MM-DD date");
            }
            if p.document.trim().is_empty() {
                return refuse("document is empty");
            }
            if by_region.contains_key(&p.region) {
                return refuse("listed twice");
            }
            by_region.insert(p.region.clone(), p);
        }
        Ok(Self {
            game: game.to_string(),
            by_region,
        })
    }

    /// The policy the loopback ingest ([`crate::IngestServer::start`]) runs under: game `local`,
    /// region `local`, a day's retention for both.
    ///
    /// For the loopback ingest and tests only. Its values are not a recommendation, and no
    /// shipped ingest uses it.
    pub fn loopback_test() -> Self {
        let local = RegionPolicy {
            region: "local".into(),
            crash_retention_days: 1,
            event_retention_days: 1,
            approved_by: "engine loopback test policy".into(),
            approved_on: "2026-11-02".into(),
            document: "engine loopback test policy".into(),
            crashes_without_consent: false,
        };
        Self {
            game: "local".into(),
            by_region: BTreeMap::from([(local.region.clone(), local)]),
        }
    }

    /// The game the document is for.
    pub fn game(&self) -> &str {
        &self.game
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
        for ok in ["eu", "us-east-1", "a", "0123456789abcdef", "a-"] {
            assert!(valid_region(ok), "{ok}");
        }
        for bad in [
            "",
            "-eu",
            "EU",
            "eu west",
            "eu/../x",
            "0123456789abcdefg",
            "é",
        ] {
            assert!(!valid_region(bad), "{bad}");
        }
    }

    #[test]
    fn dates_are_real_calendar_dates() {
        for ok in ["2026-11-02", "2024-02-29", "2000-02-29", "1999-12-31"] {
            assert!(valid_date(ok), "{ok}");
        }
        for bad in [
            "",
            "2026-11-2",
            "2026/11/02",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2023-02-29",
            "1900-02-29",
            "2026-11-0x",
            "0000-01-01",
            "+026-11-02",
        ] {
            assert!(!valid_date(bad), "{bad}");
        }
    }

    #[test]
    fn the_document_reads() {
        let p = RegionPolicies::from_ron(
            r#"(game: "test-game", regions: [(region: "test-a", crash_retention_days: 2,
                event_retention_days: 1, approved_by: "test fixture", approved_on: "2026-11-02",
                document: "test fixture")])"#,
        )
        .unwrap();
        assert_eq!(p.game(), "test-game");
        assert_eq!(p.get("test-a").unwrap().crash_retention_s(), 2 * 86_400);
        assert_eq!(p.regions().collect::<Vec<_>>(), ["test-a"]);
        let loopback = RegionPolicies::loopback_test();
        assert_eq!(
            RegionPolicies::new("local", vec![loopback.get("local").unwrap().clone()]).unwrap(),
            loopback,
            "the loopback policy passes its own checks"
        );
    }
}
