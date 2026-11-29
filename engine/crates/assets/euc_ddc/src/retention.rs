//! Shared-cache retention (APIPE-42): which entries a prune removes, and the prune itself.
//!
//! A cache key is a hash over the processor, its version and every input, so an entry does not
//! say which version made it. It does not need to: after a version bump no cook asks for the
//! old keys again, so those entries stop being used and the age rule finds them.
//!
//! The policy is the local cache's (least recently used first, by file time; see
//! [`DerivedDataCache::trim`](crate::DerivedDataCache::trim)) with an age limit added, and it is
//! the same for every backend: [`plan`] is a pure function of a scan and a time the caller
//! passes in. Nothing in the engine calls [`prune`] on its own: a person or a farm job runs it
//! (`eucalyptus-cook ddc prune --shared`), and its default is a dry run.

use std::time::{Duration, SystemTime};

use crate::cache::DdcError;
use crate::key::CacheKey;

/// Nothing used this recently is removed, whatever the caps say, so the entries a running cook
/// has just written or read survive a prune that runs beside it. A constant: a safety bound,
/// not a deployment choice.
pub const PRUNE_GRACE: Duration = Duration::from_secs(60 * 60);

/// What a prune keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// An entry not used for this long goes (`ddc.shared_max_age_days`).
    pub max_age: Duration,
    /// Past this many bytes, the least recently used entries go (`ddc.shared_max_gb`; `None`
    /// for no size cap).
    pub max_bytes: Option<u64>,
}

impl RetentionPolicy {
    /// The policy from the two settings: days, and gigabytes with 0 for no cap.
    pub fn from_settings(max_age_days: u64, max_gb: u64) -> Self {
        Self {
            max_age: Duration::from_secs(max_age_days.max(1).saturating_mul(86_400)),
            max_bytes: (max_gb > 0).then(|| max_gb.saturating_mul(1 << 30)),
        }
    }
}

/// One entry a scan found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedEntry {
    pub key: CacheKey,
    pub bytes: u64,
    /// When it was last read or written, as well as the store can tell: a folder share's file
    /// times, an object store's write time.
    pub last_used: SystemTime,
}

/// What [`PrunableCache::remove`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    /// The entry is gone (or was already).
    Gone,
    /// The entry was used after the scan saw it, so it stays.
    Kept,
}

/// Why [`plan`] chose an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PruneReason {
    /// Not used for longer than the policy's age.
    Age,
    /// Among the least recently used while the cache was over its size cap.
    Size,
}

/// A shared cache a prune can list and remove from. Kept apart from
/// [`SharedCache`](crate::SharedCache), so the cache a cook holds has no way to delete.
pub trait PrunableCache {
    /// What to call this cache in reports: its address.
    fn describe(&self) -> String;
    /// Every entry in the cache, in any order. Anything that is not an entry (another tool's
    /// files, temporary files) is left out, and so is never removed.
    fn scan(&self) -> Result<Vec<SharedEntry>, DdcError>;
    /// Removes `entry`, unless the store can tell it was used after the scan saw it.
    fn remove(&self, entry: &SharedEntry) -> Result<Removed, DdcError>;
    /// Leftovers that are no entry: a folder share's trash and stale temporary files. Returns
    /// files and bytes, removed when `apply` is set and only counted otherwise.
    fn sweep(&self, _now: SystemTime, _apply: bool) -> Result<(u64, u64), DdcError> {
        Ok((0, 0))
    }
}

/// The entries `policy` removes from `entries` at `now`, as indexes into `entries`, least
/// recently used first. An entry is past the age, or among the least recently used while the
/// rest is over the size cap; nothing used within [`PRUNE_GRACE`] is chosen.
pub fn plan(
    entries: &[SharedEntry],
    policy: &RetentionPolicy,
    now: SystemTime,
) -> Vec<(usize, PruneReason)> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    // Oldest first; the key breaks ties so a plan is the same on every run.
    order.sort_by(|&a, &b| {
        (entries[a].last_used, entries[a].key).cmp(&(entries[b].last_used, entries[b].key))
    });
    let age_cut = now.checked_sub(policy.max_age);
    let grace_cut = now.checked_sub(PRUNE_GRACE);
    let mut left: u64 = entries.iter().map(|e| e.bytes).sum();
    let mut out = Vec::new();
    for index in order {
        let entry = &entries[index];
        if grace_cut.is_none_or(|cut| entry.last_used > cut) {
            // Everything after this is newer still.
            break;
        }
        let reason = if age_cut.is_some_and(|cut| entry.last_used < cut) {
            PruneReason::Age
        } else if policy.max_bytes.is_some_and(|cap| left > cap) {
            PruneReason::Size
        } else {
            break;
        };
        left -= entry.bytes;
        out.push((index, reason));
    }
    out
}

/// What a prune found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// The cache's address.
    pub cache: String,
    /// Whether it removed anything (false for a dry run).
    pub applied: bool,
    /// Entries and bytes the scan found.
    pub entries: u64,
    pub bytes: u64,
    /// The least and most recent last use among them.
    pub oldest: Option<SystemTime>,
    pub newest: Option<SystemTime>,
    /// Entries and bytes chosen because they were past the age.
    pub by_age: (u64, u64),
    /// Entries and bytes chosen to bring the cache under its size cap.
    pub by_size: (u64, u64),
    /// Entries and bytes removed (0 in a dry run).
    pub removed: (u64, u64),
    /// Chosen entries used after the scan, which stay.
    pub kept: u64,
    /// Chosen entries the store would not remove; the first error says why.
    pub failed: u64,
    pub first_error: Option<String>,
    /// Leftovers that were no entry (trash, stale temporary files): files and bytes.
    pub debris: (u64, u64),
    /// The time the prune measured ages from.
    pub now: Option<SystemTime>,
}

impl PruneReport {
    /// Entries and bytes chosen, by either rule.
    pub fn chosen(&self) -> (u64, u64) {
        (
            self.by_age.0 + self.by_size.0,
            self.by_age.1 + self.by_size.1,
        )
    }

    /// The report as lines for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let age = |t: Option<SystemTime>| match (t, self.now) {
            (Some(t), Some(now)) => {
                let days = now.duration_since(t).unwrap_or_default().as_secs() / 86_400;
                format!("{days} days ago")
            }
            _ => "none".into(),
        };
        let (chosen, chosen_bytes) = self.chosen();
        let mut lines = vec![
            format!(
                "{}: {} entries, {} bytes; oldest used {}, newest used {}",
                self.cache,
                self.entries,
                self.bytes,
                age(self.oldest),
                age(self.newest)
            ),
            format!(
                "{} {chosen} entries, {chosen_bytes} bytes: {} past the age ({} bytes), {} over \
                 the size cap ({} bytes)",
                if self.applied {
                    "chose"
                } else {
                    "would remove"
                },
                self.by_age.0,
                self.by_age.1,
                self.by_size.0,
                self.by_size.1
            ),
        ];
        if self.applied {
            lines.push(format!(
                "removed {} entries, {} bytes; {} kept (used since the scan), {} failed",
                self.removed.0, self.removed.1, self.kept, self.failed
            ));
        }
        if let Some(e) = &self.first_error {
            lines.push(format!("first failure: {e}"));
        }
        if self.debris.0 > 0 {
            lines.push(format!(
                "{} {} leftover files, {} bytes (trash and stale temporary files)",
                if self.applied {
                    "removed"
                } else {
                    "would remove"
                },
                self.debris.0,
                self.debris.1
            ));
        }
        if !self.applied {
            lines.push("dry run: nothing was removed (pass --apply to remove)".into());
        }
        lines
    }
}

/// Scans `cache`, chooses what `policy` removes at `now` and, with `apply`, removes it. A dry
/// run (`apply` false) changes nothing. An entry that will not go is counted and the prune goes
/// on; only a failed scan fails it.
pub fn prune(
    cache: &dyn PrunableCache,
    policy: &RetentionPolicy,
    now: SystemTime,
    apply: bool,
) -> Result<PruneReport, DdcError> {
    let entries = cache.scan()?;
    let mut report = PruneReport {
        cache: cache.describe(),
        applied: apply,
        entries: entries.len() as u64,
        bytes: entries.iter().map(|e| e.bytes).sum(),
        oldest: entries.iter().map(|e| e.last_used).min(),
        newest: entries.iter().map(|e| e.last_used).max(),
        now: Some(now),
        ..PruneReport::default()
    };
    for (index, reason) in plan(&entries, policy, now) {
        let entry = &entries[index];
        let tally = match reason {
            PruneReason::Age => &mut report.by_age,
            PruneReason::Size => &mut report.by_size,
        };
        tally.0 += 1;
        tally.1 += entry.bytes;
        if !apply {
            continue;
        }
        match cache.remove(entry) {
            Ok(Removed::Gone) => {
                report.removed.0 += 1;
                report.removed.1 += entry.bytes;
            }
            Ok(Removed::Kept) => report.kept += 1,
            Err(e) => {
                report.failed += 1;
                report.first_error.get_or_insert_with(|| e.to_string());
            }
        }
    }
    report.debris = cache.sweep(now, apply)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn entry(n: u8, bytes: u64, last_used: u64) -> SharedEntry {
        SharedEntry {
            key: CacheKey([n; 32]),
            bytes,
            last_used: at(last_used),
        }
    }

    #[test]
    fn plan_by_age_then_size_and_never_inside_the_grace() {
        let now = 100 * DAY;
        let entries = vec![
            entry(1, 10, now - 40 * DAY),
            entry(2, 10, now - 5 * DAY),
            entry(3, 10, now - 31 * DAY),
            entry(4, 10, now - 2 * DAY),
            entry(5, 10, now - 60), // a minute ago
        ];
        let age_only = RetentionPolicy::from_settings(30, 0);
        assert_eq!(
            plan(&entries, &age_only, at(now)),
            [(0, PruneReason::Age), (2, PruneReason::Age)]
        );
        // A 20-byte cap after the age rule: the next least recently used go.
        let capped = RetentionPolicy {
            max_bytes: Some(20),
            ..age_only
        };
        assert_eq!(
            plan(&entries, &capped, at(now)),
            [
                (0, PruneReason::Age),
                (2, PruneReason::Age),
                (1, PruneReason::Size)
            ]
        );
        // A cap of nothing still keeps what was used within the grace period.
        let nothing = RetentionPolicy {
            max_bytes: Some(0),
            ..age_only
        };
        let chosen: Vec<usize> = plan(&entries, &nothing, at(now))
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(chosen, [0, 2, 1, 3]);
        // A clock before the epoch's age cut chooses nothing by age.
        assert!(plan(&entries, &age_only, at(DAY)).is_empty());
        assert!(plan(&[], &nothing, at(now)).is_empty());
    }

    #[test]
    fn settings_map_to_a_policy() {
        let p = RetentionPolicy::from_settings(30, 0);
        assert_eq!(p.max_age, Duration::from_secs(30 * DAY));
        assert_eq!(p.max_bytes, None);
        assert_eq!(
            RetentionPolicy::from_settings(0, 2).max_bytes,
            Some(2 << 30)
        );
        assert_eq!(
            RetentionPolicy::from_settings(0, 2).max_age,
            Duration::from_secs(DAY)
        );
    }
}
