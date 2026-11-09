//! Bandwidth outliers (REPL-11): a component or class whose bytes grew past a baseline by more
//! than a threshold, named, so a per-component bandwidth golden can say which component to look
//! at. The spec's golden row blocks a merge on a rise of more than 10% ([`GOLDEN_RISE`]).

use crate::ByteCount;

/// The rise over a golden's baseline that flags an outlier: 10%.
pub const GOLDEN_RISE: f64 = 0.10;

/// A component or class whose bytes rose past its baseline by more than the threshold, or
/// that the baseline does not have.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BandwidthOutlier {
    /// The component's or class's name.
    pub name: String,
    /// Its bytes in the baseline; `None` when the baseline does not list it.
    pub baseline: Option<u32>,
    pub current: u32,
}

impl std::fmt::Display for BandwidthOutlier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.baseline {
            Some(0) | None => write!(f, "{}: {} bytes, new", self.name, self.current),
            Some(b) => write!(
                f,
                "{}: {} bytes, up {:.1}% from {}",
                self.name,
                self.current,
                (f64::from(self.current) / f64::from(b) - 1.0) * 100.0,
                b
            ),
        }
    }
}

/// Every entry of `current` over its `baseline` entry by more than `rise` (0.10 is 10%), or with
/// bytes and no baseline entry, in `current`'s order. A fall is never an outlier.
pub fn bandwidth_outliers(
    baseline: &[ByteCount],
    current: &[ByteCount],
    rise: f64,
) -> Vec<BandwidthOutlier> {
    current
        .iter()
        .filter_map(|c| {
            let base = baseline.iter().find(|b| b.name == c.name).map(|b| b.bytes);
            let over = match base {
                Some(b) => f64::from(c.bytes) > f64::from(b) * (1.0 + rise),
                None => c.bytes > 0,
            };
            over.then(|| BandwidthOutlier {
                name: c.name.clone(),
                baseline: base,
                current: c.bytes,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(name: &str, bytes: u32) -> ByteCount {
        ByteCount {
            name: name.into(),
            bytes,
        }
    }

    #[test]
    fn an_outlier_names_its_component() {
        let base = [count("game::Position", 1_000), count("game::Pose", 200)];
        let now = [
            count("game::Position", 1_100),
            count("game::Pose", 221),
            count("game::Health", 8),
        ];
        let out = bandwidth_outliers(&base, &now, GOLDEN_RISE);
        let names: Vec<&str> = out.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["game::Pose", "game::Health"]);
        assert_eq!(
            out[0].to_string(),
            "game::Pose: 221 bytes, up 10.5% from 200"
        );
        assert_eq!(out[1].to_string(), "game::Health: 8 bytes, new");
        // A fall, and a rise of exactly the threshold, are not outliers.
        assert!(bandwidth_outliers(&now, &base, GOLDEN_RISE).is_empty());
    }
}
