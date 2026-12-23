//! What a source that stands in an interior needs of the exterior (WPART-40).
//!
//! From inside, only what the ways out show of the exterior is in sight. The rest drops to its
//! HLOD proxies, by these rules:
//!
//! - Near a way out (its path no longer than the interior stream radius, or than the source could
//!   go within its look-ahead) the source needs what it would need outside: as an interior is
//!   read before the source is at its door, so is the exterior. Up to the keep margin past that,
//!   what is wanted stays and nothing more is asked for.
//! - Further in, a cell is needed when it is in sight through the portals, open or closed: a
//!   closed door may open at any time. Only a sealed one shows nothing.
//! - A cell goes only when a proxy that stands for it is resident and in range, and with everything else that
//!   proxy stands for: a proxy is drawn over its whole region, so nothing in it may be live and
//!   in sight. So nothing goes in a world without proxies, nor on a server, which has none.
//! - What the source stands on, and the hosts of the interiors around it, stay.
//!
//! What is asked for on the way out is needed when the source could be out, or could see it.

use euc_math::{DAabb, WorldPos};

use crate::view::SightVolume;
use crate::{CellId, GridDesc};

/// What an indoor source makes of the exterior cells round it, worked out once a tick.
#[derive(Clone, Debug)]
pub(crate) struct Indoors {
    pub(crate) reach: WayOut,
    /// Ticks until the source could be out of the nearest way out it can take, at its speed;
    /// none when there is none within the keep margin of what is near.
    pub(crate) out_in: Option<u32>,
    /// Ticks until what is only in the wider sight could be in plain sight.
    pub(crate) sight_in: u32,
    /// Through the portals from where the source is.
    pub(crate) plain: Vec<SightVolume>,
    /// From within the view margin of it: what is asked for.
    pub(crate) wide: Vec<SightVolume>,
    /// From within twice that: what is kept.
    pub(crate) keep: Vec<SightVolume>,
}

/// How far the nearest way out is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WayOut {
    /// Within the stream radius, or what the source could go within its look-ahead.
    Near,
    /// Past it, within the keep margin.
    Margin,
    /// Further, or nowhere.
    Far,
}

/// What an indoor source makes of one cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Need {
    /// It needs the cell, within this many ticks from now if the cell is in range.
    Load(u32),
    /// It does not, but what is wanted already stays.
    Keep,
    /// Its proxy will do.
    Proxy,
}

/// The exterior round an indoor source, as a plan sees it.
pub(crate) struct Outside<'a> {
    pub(crate) grid: &'a GridDesc,
    pub(crate) source: WorldPos,
    /// Hosts of the interiors that are wanted.
    pub(crate) hosts: &'a dyn Fn(DAabb) -> bool,
    /// Whether the proxy of a cell is resident and in range, so that it is shown in its place.
    pub(crate) resident: &'a dyn Fn(CellId) -> bool,
}

impl Indoors {
    /// What the source needs of `cell`.
    pub(crate) fn need(&self, cell: CellId, outside: &Outside<'_>) -> Need {
        let any =
            |volumes: &[SightVolume], bounds: DAabb| volumes.iter().any(|v| v.touches(bounds));
        let own = cell.loose_bounds(outside.grid);
        if holds(own, outside.source) || any(&self.plain, own) {
            return Need::Load(0);
        }
        let mut soon = self.out_in.unwrap_or(u32::MAX);
        if any(&self.wide, own) {
            soon = soon.min(self.sight_in);
        }
        if self.reach == WayOut::Near {
            return Need::Load(soon);
        }
        // What would be drawn in its place, and everything that goes with it.
        let mut at = cell.parent();
        while let Some(up) = at.filter(|up| !(outside.resident)(*up)) {
            at = up.parent();
        }
        let Some(proxy) = at else {
            return Need::Load(soon);
        };
        let bounds = proxy.bounds(outside.grid);
        if (outside.hosts)(bounds) {
            return Need::Load(soon);
        }
        // What is below a proxy reaches half of a cell of the level below it past its edge.
        let region = grown(bounds, outside.grid.cell_size_m(proxy.level()) * 0.25);
        if holds(region, outside.source) || any(&self.wide, region) {
            return Need::Load(soon);
        }
        if self.reach == WayOut::Margin || any(&self.keep, region) {
            return Need::Keep;
        }
        Need::Proxy
    }
}

/// Whether `pos` is in `bounds` on the ground plane.
fn holds(bounds: DAabb, pos: WorldPos) -> bool {
    (bounds.min.0.x..=bounds.max.0.x).contains(&pos.0.x)
        && (bounds.min.0.z..=bounds.max.0.z).contains(&pos.0.z)
}

/// `bounds` grown on the ground plane by `by_m`.
fn grown(mut bounds: DAabb, by_m: f64) -> DAabb {
    bounds.min.0.x -= by_m;
    bounds.min.0.z -= by_m;
    bounds.max.0.x += by_m;
    bounds.max.0.z += by_m;
    bounds
}
