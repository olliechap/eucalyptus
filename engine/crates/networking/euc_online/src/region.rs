//! Fleet regions (ONLN-15): the list the services are configured with and hand to clients
//! (`Regions.ListRegions`), the rule a session's region is checked by, and the client's pick
//! from its settings and a ping of each region's beacon.
//!
//! The fake and the real services share [`RegionTable`], so they answer alike.

use std::net::SocketAddr;

use crate::beacon::{PingVector, RegionPinger};
use crate::{wire, OnlineError, RegionId, StatusCode};

/// The longest region id, in bytes.
pub const REGION_ID_MAX: usize = 16;
/// Most regions one environment's fleet lists.
pub const MAX_REGIONS: usize = 64;
/// What `CreatePrivateSession` answers for a region the services do not list.
pub const UNKNOWN_REGION: &str = "unknown region";

/// A fleet region and its ping beacon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub id: RegionId,
    /// The beacon's UDP endpoint.
    pub beacon: SocketAddr,
}

/// Whether `id` can name a region: 1 to [`REGION_ID_MAX`] bytes of `a-z`, `0-9` and `-`,
/// starting with a letter or digit. No looser than telemetry's region rule, so a session in any
/// region can be reported in `online.session` (`euc_client` tests that the two agree). A cloud
/// zone with a longer name gets a short fleet id of its own.
pub fn valid_region_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=REGION_ID_MAX).contains(&b.len())
        && b[0] != b'-'
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

impl Region {
    /// Parses `<id>=<ip:port>`, the services' and the beacon tools' `--region` argument.
    pub fn parse(arg: &str) -> Result<Self, String> {
        let (id, beacon) = arg
            .split_once('=')
            .ok_or_else(|| format!("`{arg}`: expected <region id>=<beacon ip:port>"))?;
        if !valid_region_id(id) {
            return Err(format!(
                "`{id}`: a region id is 1 to {REGION_ID_MAX} characters of a-z, 0-9 and -"
            ));
        }
        let beacon = beacon
            .parse()
            .map_err(|_| format!("`{beacon}`: a beacon is an ip:port, never a host name"))?;
        Ok(Self {
            id: RegionId(id.to_string()),
            beacon,
        })
    }
}

impl From<&Region> for wire::Region {
    fn from(r: &Region) -> Self {
        Self {
            id: r.id.0.clone(),
            beacon: r.beacon.to_string(),
        }
    }
}

impl TryFrom<wire::Region> for Region {
    type Error = OnlineError;

    fn try_from(r: wire::Region) -> Result<Self, OnlineError> {
        if !valid_region_id(&r.id) {
            return Err(OnlineError::BadReply("bad region id".into()));
        }
        let beacon = r
            .beacon
            .parse()
            .map_err(|_| OnlineError::BadReply("bad beacon endpoint".into()))?;
        Ok(Self {
            id: RegionId(r.id),
            beacon,
        })
    }
}

/// Decodes a `ListRegionsResponse`: at most [`MAX_REGIONS`] regions, each valid.
pub(crate) fn regions_from_wire(
    reply: wire::ListRegionsResponse,
) -> Result<Vec<Region>, OnlineError> {
    if reply.regions.len() > MAX_REGIONS {
        return Err(OnlineError::BadReply("too many regions".into()));
    }
    reply.regions.into_iter().map(Region::try_from).collect()
}

/// The regions the services are configured with, in order. Never empty: the first is the
/// default a session gets when its maker names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionTable {
    regions: Vec<Region>,
}

impl RegionTable {
    /// Refuses an empty list, more than [`MAX_REGIONS`], an invalid id and a repeated id.
    pub fn new(regions: Vec<Region>) -> Result<Self, String> {
        if regions.is_empty() {
            return Err("no region is configured".into());
        }
        if regions.len() > MAX_REGIONS {
            return Err(format!("more than {MAX_REGIONS} regions"));
        }
        for (i, region) in regions.iter().enumerate() {
            if !valid_region_id(&region.id.0) {
                return Err(format!("`{}` is not a region id", region.id.0));
            }
            if regions[..i].iter().any(|r| r.id == region.id) {
                return Err(format!("region `{}` is listed twice", region.id.0));
            }
        }
        Ok(Self { regions })
    }

    /// One region, for a dev run with a single server.
    pub fn single(id: RegionId, beacon: SocketAddr) -> Result<Self, String> {
        Self::new(vec![Region { id, beacon }])
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// The default region: the first configured.
    pub fn first(&self) -> &RegionId {
        &self.regions[0].id
    }

    /// The region a session is made in: `requested` when the table lists it, the first region
    /// when it is empty, and otherwise `InvalidArgument` with [`UNKNOWN_REGION`], whatever the
    /// unknown id was.
    pub fn pick(&self, requested: &str) -> Result<RegionId, (StatusCode, &'static str)> {
        if requested.is_empty() {
            return Ok(self.first().clone());
        }
        self.regions
            .iter()
            .find(|r| r.id.0 == requested)
            .map(|r| r.id.clone())
            .ok_or((StatusCode::InvalidArgument, UNKNOWN_REGION))
    }

    /// Checks the table against `online.fleet_regions` (ids separated by commas): when that
    /// setting is not empty, every configured region must be one it names.
    pub fn check_fleet_regions(&self, fleet_regions: &str) -> Result<(), String> {
        let named: Vec<&str> = fleet_regions
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if named.is_empty() {
            return Ok(());
        }
        match self
            .regions
            .iter()
            .find(|r| !named.contains(&r.id.0.as_str()))
        {
            Some(region) => Err(format!(
                "region `{}` is not in online.fleet_regions ({})",
                region.id.0,
                named.join(", ")
            )),
            None => Ok(()),
        }
    }

    pub fn to_wire(&self) -> wire::ListRegionsResponse {
        wire::ListRegionsResponse {
            regions: self.regions.iter().map(Into::into).collect(),
        }
    }
}

/// How a client picks its region: the player's `online.region` and the game's
/// `online.max_rtt_ms`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionChoice {
    /// `online.region`: the preferred region, or `None` for the lowest ping.
    pub preferred: Option<RegionId>,
    /// `online.max_rtt_ms`: a region over this round trip is never picked.
    pub max_rtt_ms: u64,
}

impl RegionChoice {
    /// `online.max_rtt_ms`'s default.
    pub const DEFAULT_MAX_RTT_MS: u64 = 150;

    /// From the game's resolved settings by key. A preferred region that is not a region id,
    /// and a ping limit outside 30 to 500, are as if unset.
    pub fn from_settings(
        text: impl Fn(&str) -> Option<String>,
        int: impl Fn(&str) -> Option<i64>,
    ) -> Self {
        Self {
            preferred: text("online.region")
                .map(|r| r.trim().to_string())
                .filter(|r| valid_region_id(r))
                .map(RegionId),
            max_rtt_ms: int("online.max_rtt_ms")
                .filter(|v| (30..=500).contains(v))
                .map_or(Self::DEFAULT_MAX_RTT_MS, |v| v as u64),
        }
    }

    /// A pinger over the beacons `ListRegions` returned.
    pub fn pinger(regions: &[Region], seed: u64) -> RegionPinger {
        RegionPinger::new(regions.iter().map(|r| (r.id.clone(), r.beacon)), seed)
    }

    /// The region to play in, from a finished ping ([`PingVector::pick`]): with a preferred
    /// region, that one when its beacon answered at or under the limit and otherwise none;
    /// with no preference, the lowest ping at or under the limit.
    pub fn pick(&self, pings: &PingVector) -> Option<RegionId> {
        let preferred: Vec<RegionId> = self.preferred.iter().cloned().collect();
        pings.pick(self.max_rtt_ms, &preferred)
    }
}
