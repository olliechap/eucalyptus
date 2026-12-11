//! The streaming page of the diagnostics overlay: data only, drawn by the client (DIAG-06).
//!
//! `io.overlay` turns the page on. It is a session setting, so a game reads it from the session
//! and builds the page with [`IoOverlay::from_io`] each time it draws.

use crate::{DeadlineMiss, Io, IoPriority, StreamCategory};

/// One category's row: budget, use and how full it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayCategory {
    pub category: StreamCategory,
    pub used: u64,
    pub budget: u64,
    pub items: usize,
    /// Use as a percentage of the budget; above 100 when over budget.
    pub fill_pct: u32,
    pub over_budget: bool,
}

/// What the streaming page shows: residency per category, the queue, coalescing, the prefetch
/// share and deadline misses by priority with the most recent ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IoOverlay {
    /// Every category in [`StreamCategory::ALL`] order.
    pub categories: Vec<OverlayCategory>,
    pub queued: usize,
    pub in_flight: usize,
    pub unclaimed_bytes: u64,
    pub bytes_read: u64,
    pub device_reads: u64,
    pub coalesced: u64,
    pub prefetch_share_pct: u32,
    /// Deadline misses by submitted priority, in [`IoPriority::ALL`] order.
    pub misses: [u64; 5],
    /// The newest misses, newest first.
    pub recent_misses: Vec<DeadlineMiss>,
    /// Bytes being fetched over HTTP, the bytes of the chunks held, and the reads waiting for
    /// fetched bytes (IO-17). All 0 where nothing is read over HTTP.
    pub fetch_bytes_in_flight: u64,
    pub fetched_bytes: u64,
    pub parked: usize,
    /// The budget for the fetched bytes (IO-21), 0 for none, and the chunks dropped to keep it.
    pub fetch_budget: u64,
    pub fetch_evictions: u64,
}

/// Misses the page lists.
const LISTED_MISSES: usize = 8;

impl IoOverlay {
    pub fn from_io(io: &Io) -> Self {
        let stats = io.stats();
        let categories = io
            .residency()
            .usage()
            .into_iter()
            .map(|usage| OverlayCategory {
                category: usage.category,
                used: usage.used,
                budget: usage.budget,
                items: usage.items,
                fill_pct: match usage.budget {
                    0 => 0,
                    budget => {
                        (usage.used.saturating_mul(100) / budget).min(u64::from(u32::MAX)) as u32
                    }
                },
                over_budget: usage.used > usage.budget,
            })
            .collect();
        let mut recent_misses = io.recent_misses();
        recent_misses.reverse();
        recent_misses.truncate(LISTED_MISSES);
        Self {
            categories,
            queued: stats.queued,
            in_flight: stats.in_flight,
            unclaimed_bytes: stats.unclaimed_bytes,
            bytes_read: stats.bytes_read,
            device_reads: stats.device_reads,
            coalesced: stats.coalesced,
            prefetch_share_pct: stats.prefetch_share_pct,
            misses: stats.deadline_misses,
            recent_misses,
            fetch_bytes_in_flight: stats.fetch_bytes_in_flight,
            fetched_bytes: stats.fetched_bytes,
            parked: stats.parked,
            fetch_budget: stats.fetch_budget,
            fetch_evictions: stats.fetch_evictions,
        }
    }

    /// The page as text lines, for a text overlay and for logs.
    pub fn lines(&self) -> Vec<String> {
        let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        let mut lines: Vec<String> = self
            .categories
            .iter()
            .map(|row| {
                let over = if row.over_budget { " OVER" } else { "" };
                format!(
                    "{:<10} {:>8.1} / {:.1} MB {:>3}% ({} assets){over}",
                    row.category.name(),
                    mb(row.used),
                    mb(row.budget),
                    row.fill_pct,
                    row.items
                )
            })
            .collect();
        lines.push(format!(
            "queue {} in flight {} unclaimed {:.1} MB",
            self.queued,
            self.in_flight,
            mb(self.unclaimed_bytes)
        ));
        lines.push(format!(
            "read {:.1} MB in {} device reads ({} coalesced), prefetch {}%",
            mb(self.bytes_read),
            self.device_reads,
            self.coalesced,
            self.prefetch_share_pct
        ));
        if self.fetch_bytes_in_flight > 0 || self.fetched_bytes > 0 || self.parked > 0 {
            let held = match self.fetch_budget {
                0 => format!("{:.1} MB in", mb(self.fetched_bytes)),
                budget => format!(
                    "{:.1} / {:.1} MB held{}, {} dropped",
                    mb(self.fetched_bytes),
                    mb(budget),
                    if self.fetched_bytes > budget {
                        " OVER"
                    } else {
                        ""
                    },
                    self.fetch_evictions
                ),
            };
            lines.push(format!(
                "fetching {:.2} MB over HTTP, {held}, {} reads waiting",
                mb(self.fetch_bytes_in_flight),
                self.parked
            ));
        }
        let misses: Vec<String> = IoPriority::ALL
            .iter()
            .zip(self.misses)
            .map(|(priority, count)| format!("{} {count}", priority.name()))
            .collect();
        lines.push(format!("misses: {}", misses.join(", ")));
        for miss in &self.recent_misses {
            lines.push(format!(
                "  late {:.1} ms {} {} {}",
                miss.late.as_secs_f64() * 1000.0,
                miss.priority.name(),
                miss.category.name(),
                miss.tag
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Deadline, IoConfig, IoRequest, LoadingScope, MemoryMount, ResidencyManager, Vfs};
    use euc_asset_db::AssetId;
    use std::sync::Arc;
    // The crate's clock, which a browser build also has (`Deadline` takes it).
    use web_time::Instant;

    #[test]
    fn overlay_model_lists_categories() {
        let vfs = Arc::new(Vfs::new());
        let mount = MemoryMount::new("mem");
        mount.insert_asset(AssetId(1), 0, vec![0u8; 3000]);
        mount.insert_asset(AssetId(2), 0, vec![0u8; 500]);
        vfs.mount(Box::new(mount), 0);
        let mut budgets = [1 << 20; 7];
        budgets[StreamCategory::Textures as usize] = 2000;
        let io = Io::new(
            vfs,
            Arc::new(ResidencyManager::new(budgets)),
            IoConfig::default(),
        );
        let scope = LoadingScope::begin("test");
        let texture = io.request(
            IoRequest::asset(AssetId(1), 0, IoPriority::Visible)
                .with_category(StreamCategory::Textures)
                .with_deadline(Deadline::By(Instant::now()))
                .with_tag("hero albedo"),
        );
        texture.wait(&scope).unwrap();
        let mesh = io.request(
            IoRequest::asset(AssetId(2), 0, IoPriority::Near)
                .with_category(StreamCategory::Geometry),
        );
        mesh.wait(&scope).unwrap();

        let page = IoOverlay::from_io(&io);
        let names: Vec<&str> = page.categories.iter().map(|c| c.category.name()).collect();
        let all: Vec<&str> = StreamCategory::ALL.iter().map(|c| c.name()).collect();
        assert_eq!(names, all, "every category, in order");
        let textures = &page.categories[StreamCategory::Textures as usize];
        assert_eq!((textures.used, textures.items), (3000, 1));
        assert!(
            textures.over_budget && textures.fill_pct == 150,
            "{textures:?}"
        );
        let geometry = &page.categories[StreamCategory::Geometry as usize];
        assert_eq!((geometry.used, geometry.over_budget), (500, false));
        assert_eq!(page.misses[IoPriority::Visible as usize], 1);
        assert_eq!(page.recent_misses.len(), 1);
        assert_eq!(page.recent_misses[0].tag, "hero albedo");
        assert_eq!((page.bytes_read, page.device_reads), (3500, 2));
        let lines = page.lines();
        assert!(
            lines[0].starts_with("textures") && lines[0].ends_with("OVER"),
            "{lines:?}"
        );
        assert!(lines
            .iter()
            .any(|l| l.starts_with("misses: background 0, prefetch 0, near 0, visible 1")));
        assert!(lines.iter().any(|l| l.contains("hero albedo")));
    }
}
