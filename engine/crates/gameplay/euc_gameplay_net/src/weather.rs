//! The server's weather on every client (WTHR-06): the clock, the fronts, the overrides, each
//! region's weather and how wet the ground is.
//!
//! A region's weather is a chain that decides for itself what comes next, from the grid's seed
//! and what it was. So the server sends the chain, not what the sky looks like, and a client's
//! grid goes on as the server's does. Nothing about a region has to be sent until something other
//! than time changes it. The server sends every region again in turn all the same, a few at each
//! `env.snapshot_hz`: that carries the ground's wetness and mends whatever went wrong.
//!
//! Three components on entities of one global class ([`WEATHER_CLASS`]) carry it.
//! [`NetWeatherClock`] and [`NetWeatherAuthored`] share an entity, and each
//! [`NetWeatherRegions`] has its own with [`REGIONS_PER_ENTITY`] regions. Numbers that a chain
//! depends on travel as their raw bits.
//!
//! Both ends need the same grid: layout, seed, climate and calendar. A fingerprint of them
//! travels too, and a client whose grid differs follows the clock only ([`WeatherSync`]). It
//! never shows wrong weather as if it were right.
//!
//! Wind is not sent: it follows from the clock and the grid.

use euc_ecs::{Changed, Component, Entity, QueryState, Resource, SystemDesc, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_replication::{
    NetClass, NetClassDesc, NetReplicate, RegistryError, Replicated, ReplicationRegistry,
    ReplicationRegistryBuilder,
};
use euc_transport::{BitError, BitReader, BitWriter, NetCodec};
use euc_weather::{
    wetness_drivers, FrontId, FrontKind, FrontState, OverrideId, RegionChain, RegionId,
    SeasonCalendar, SurfaceSample, SurfaceWetness, WeatherFront, WeatherGrid, WeatherKind,
    WeatherLook, WeatherOverride, WeatherState, WorldClock, CATCH_UP_LIMIT_S, MAX_FRONTS,
    MAX_REGIONS, REWIND_TOLERANCE_S,
};

use crate::validation::tick_hz;
use crate::NetSide;

/// The replication class of the weather's entities: global, so everybody gets all of it.
pub const WEATHER_CLASS: &str = "weather";
/// [`WEATHER_CLASS`]'s base priority: above the default 1, so that a late joiner has the sky
/// early in a large join.
pub const WEATHER_PRIORITY: f32 = 4.0;
/// How many regions one entity carries.
pub const REGIONS_PER_ENTITY: usize = 8;
/// The most overrides that are sent. Of more, those of the lowest rank stay behind.
pub const MAX_NET_OVERRIDES: usize = 16;

/// The server's world system that writes the weather's components.
pub const PUBLISH_WEATHER: &str = "gameplay_net.publish_weather";
/// A client's world system that puts them into its own clock, grid and wetness.
pub const FOLLOW_WEATHER: &str = "gameplay_net.follow_weather";

/// Real seconds a client's clock may be off before it is brought in.
const CLOCK_SLACK_S: f64 = 0.25;
/// Real seconds off past which it is set instead.
const CLOCK_SET_S: f64 = 5.0;
/// Real seconds it takes to bring it in.
const CLOCK_EASE_S: f64 = 2.0;
/// The most entities a client takes in a tick: 1,024 regions. A late joiner's may each have days of
/// decisions to catch up on, so a bigger grid is taken over several ticks.
const TAKEN_PER_TICK: usize = 128;
/// How far a region's ground may be off before a client takes the server's again: a share, and
/// metres of snow.
const WETNESS_SLACK: f32 = 0.1;
const SNOW_SLACK_M: f32 = 0.05;
/// The largest number the wire takes, so that nothing worked out from it overflows.
const LARGEST: f64 = 1e15;
const LARGEST_F32: f32 = 1e9;

const KIND_BITS: u32 = 3;
const LOOK_BITS: u32 = KIND_BITS + 32 + 1 + 9 * 32;
const DECISIONS_BITS: u32 = 80;
const CHAIN_BITS: u32 = 1 + 2 * LOOK_BITS + 64 + 32 + 64 + DECISIONS_BITS;
const WETNESS_BITS: u32 = 4 * 8 + 16;
const STATE_BITS: u32 = KIND_BITS + 7 * 32;
const FRONT_BITS: u32 = 32 + KIND_BITS + 7 * 32 + 2 + STATE_BITS;
const OVERRIDE_BITS: u32 = 32 + 16 + 1 + 32 + STATE_BITS + 1;
const FIRST_BITS: u32 = 16;
const CHAIN_COUNT_BITS: u32 = 4;
const FRONT_COUNT_BITS: u32 = 6;
const OVERRIDE_COUNT_BITS: u32 = 5;

const _: () = assert!(MAX_REGIONS <= 1 << FIRST_BITS);
const _: () = assert!(MAX_FRONTS < 1 << FRONT_COUNT_BITS);

// ---------- The components ----------

/// The server's clock, `env.snapshot_hz` times a second and whenever it changed by hand.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetWeatherClock {
    pub state: ClockState,
}

impl Component for NetWeatherClock {}

/// What a [`NetWeatherClock`] holds.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq)]
pub struct ClockState {
    pub game_seconds: f64,
    pub time_scale: f64,
    pub paused: bool,
}

/// What somebody put into the weather: the fronts and the overrides, and which grid it all
/// belongs to. Written when one comes or goes.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct NetWeatherAuthored {
    pub state: AuthoredState,
}

impl Component for NetWeatherAuthored {}

/// What a [`NetWeatherAuthored`] holds.
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
pub struct AuthoredState {
    /// [`WeatherGrid::fingerprint`] as `i64` bits (reflection has no `u64`).
    pub fingerprint: i64,
    /// The low bits of [`WeatherGrid::authored_revision`].
    pub revision: u32,
    /// The game time at which the fronts were so.
    pub at_s: f64,
    pub front_count: u8,
    /// Entries past the count are the default, so equal lists compare equal.
    pub fronts: [NetFront; MAX_FRONTS],
    pub override_count: u8,
    pub overrides: [NetOverride; MAX_NET_OVERRIDES],
}

/// Up to [`REGIONS_PER_ENTITY`] regions: their chains, and their ground.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = event, condition = All)]
pub struct NetWeatherRegions {
    pub state: RegionsState,
}

impl Component for NetWeatherRegions {}

/// What a [`NetWeatherRegions`] holds.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionsState {
    /// The authored part's revision when these were written. A chain can arrive before the end of
    /// a hold that it belongs after.
    pub revision: u32,
    pub first: u32,
    pub count: u8,
    pub chains: [NetChain; REGIONS_PER_ENTITY],
    /// Whether the server keeps the ground's wetness.
    pub has_wetness: bool,
    /// The game time at which the ground was so. A late joiner gets what was written at the
    /// region's last turn, and brings it to its own time.
    pub ground_at_s: f64,
    pub wetness: [NetWetness; REGIONS_PER_ENTITY],
}

/// A [`RegionChain`] on the wire. A chain whose ramp is over goes without it.
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
pub struct NetChain {
    pub from: NetLook,
    pub to: NetLook,
    pub ramp_start_s: f64,
    pub ramp_len_s: f32,
    pub next_decision_s: f64,
    /// As `i64` (reflection has no `u64`).
    pub decisions: i64,
}

/// A [`WeatherLook`] on the wire. One that is exactly [`WeatherLook::of_kind`] goes as its kind
/// and intensity.
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
pub struct NetLook {
    pub kind: WeatherKind,
    pub intensity: f32,
    pub cloud_cover: f32,
    pub precip_mm_per_h: f32,
    pub fog_density: f32,
    pub lightning_per_min: f32,
    pub temperature_offset_c: f32,
    pub humidity_offset: f32,
    pub snow: f32,
    pub wind_factor: f32,
    pub gust_factor: f32,
}

/// A region's [`SurfaceSample`] on the wire: shares in 255ths, snow in millimetres.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq)]
pub struct NetWetness {
    pub wetness: u8,
    pub puddle: u8,
    pub mud: u8,
    pub exposure: u8,
    pub snow_mm: u16,
}

/// A front on the wire. Its profile goes only when it is not its kind's own.
#[derive(Reflect, Clone, Copy, Debug, PartialEq)]
pub struct NetFront {
    pub id: u32,
    pub kind: FrontKind,
    pub centre_x: f32,
    pub centre_z: f32,
    pub velocity_x: f32,
    pub velocity_z: f32,
    pub radius_m: f32,
    pub age_s: f32,
    pub lifetime_s: f32,
    pub entered: bool,
    pub profile: WeatherState,
}

/// An override on the wire.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq)]
pub struct NetOverride {
    pub id: u32,
    pub rank: i16,
    /// Of the whole world without one.
    pub has_region: bool,
    pub region: u32,
    pub state: WeatherState,
    pub hold: bool,
}

euc_transport::no_entity_refs!(ClockState, AuthoredState, RegionsState);

impl Default for NetLook {
    fn default() -> Self {
        WeatherLook::of_kind(WeatherKind::Clear, 0.0).into()
    }
}

impl Default for NetChain {
    fn default() -> Self {
        Self {
            from: NetLook::default(),
            to: NetLook::default(),
            ramp_start_s: 0.0,
            ramp_len_s: 0.0,
            next_decision_s: 0.0,
            decisions: 0,
        }
    }
}

impl Default for NetFront {
    fn default() -> Self {
        Self {
            id: 0,
            kind: FrontKind::Warm,
            centre_x: 0.0,
            centre_z: 0.0,
            velocity_x: 0.0,
            velocity_z: 0.0,
            radius_m: 0.0,
            age_s: 0.0,
            lifetime_s: 0.0,
            entered: false,
            profile: FrontKind::Warm.profile(),
        }
    }
}

impl Default for AuthoredState {
    fn default() -> Self {
        Self {
            fingerprint: 0,
            revision: 0,
            at_s: 0.0,
            front_count: 0,
            fronts: [NetFront::default(); MAX_FRONTS],
            override_count: 0,
            overrides: [NetOverride::default(); MAX_NET_OVERRIDES],
        }
    }
}

impl From<WeatherLook> for NetLook {
    fn from(look: WeatherLook) -> Self {
        Self {
            kind: look.kind,
            intensity: look.intensity,
            cloud_cover: look.cloud_cover,
            precip_mm_per_h: look.precip_mm_per_h,
            fog_density: look.fog_density,
            lightning_per_min: look.lightning_per_min,
            temperature_offset_c: look.temperature_offset_c,
            humidity_offset: look.humidity_offset,
            snow: look.snow,
            wind_factor: look.wind_factor,
            gust_factor: look.gust_factor,
        }
    }
}

impl From<NetLook> for WeatherLook {
    fn from(look: NetLook) -> Self {
        Self {
            kind: look.kind,
            intensity: look.intensity,
            cloud_cover: look.cloud_cover,
            precip_mm_per_h: look.precip_mm_per_h,
            fog_density: look.fog_density,
            lightning_per_min: look.lightning_per_min,
            temperature_offset_c: look.temperature_offset_c,
            humidity_offset: look.humidity_offset,
            snow: look.snow,
            wind_factor: look.wind_factor,
            gust_factor: look.gust_factor,
        }
    }
}

impl From<RegionChain> for NetChain {
    fn from(chain: RegionChain) -> Self {
        Self {
            from: chain.from.into(),
            to: chain.to.into(),
            ramp_start_s: chain.ramp_start_s,
            ramp_len_s: chain.ramp_len_s,
            next_decision_s: chain.next_decision_s,
            decisions: chain.decisions as i64,
        }
    }
}

impl From<NetChain> for RegionChain {
    fn from(chain: NetChain) -> Self {
        Self {
            from: chain.from.into(),
            to: chain.to.into(),
            ramp_start_s: chain.ramp_start_s,
            ramp_len_s: chain.ramp_len_s,
            next_decision_s: chain.next_decision_s,
            decisions: chain.decisions as u64,
        }
    }
}

impl From<SurfaceSample> for NetWetness {
    fn from(s: SurfaceSample) -> Self {
        // A cast from a float holds to the type's range.
        let share = |v: f32| (v * 255.0).round() as u8;
        Self {
            wetness: share(s.wetness),
            puddle: share(s.puddle),
            mud: share(s.mud),
            exposure: share(s.exposure),
            snow_mm: (s.snow_m * 1000.0).round() as u16,
        }
    }
}

impl From<NetWetness> for SurfaceSample {
    fn from(n: NetWetness) -> Self {
        let share = |v: u8| f32::from(v) / 255.0;
        Self {
            wetness: share(n.wetness),
            puddle: share(n.puddle),
            snow_m: f32::from(n.snow_mm) / 1000.0,
            mud: share(n.mud),
            exposure: share(n.exposure),
        }
    }
}

impl From<FrontState> for NetFront {
    fn from(state: FrontState) -> Self {
        let front = state.front;
        Self {
            id: state.id.0,
            kind: front.kind,
            centre_x: front.centre.0.x as f32,
            centre_z: front.centre.0.z as f32,
            velocity_x: front.velocity_m_s.x,
            velocity_z: front.velocity_m_s.z,
            radius_m: front.radius_m,
            age_s: front.age_s,
            lifetime_s: front.lifetime_s,
            entered: state.entered,
            profile: front.profile.cleaned(),
        }
    }
}

impl From<NetFront> for FrontState {
    fn from(n: NetFront) -> Self {
        Self {
            id: FrontId(n.id),
            front: WeatherFront {
                kind: n.kind,
                centre: WorldPos(DVec3::new(n.centre_x.into(), 0.0, n.centre_z.into())),
                velocity_m_s: Vec3::new(n.velocity_x, 0.0, n.velocity_z),
                radius_m: n.radius_m,
                profile: n.profile,
                age_s: n.age_s,
                lifetime_s: n.lifetime_s,
            },
            entered: n.entered,
        }
    }
}

impl From<(OverrideId, WeatherOverride)> for NetOverride {
    fn from((id, over): (OverrideId, WeatherOverride)) -> Self {
        Self {
            id: id.0,
            rank: over.rank,
            has_region: over.region.is_some(),
            region: over.region.map_or(0, |region| region.0),
            state: over.state.cleaned(),
            hold: over.hold,
        }
    }
}

impl From<NetOverride> for (OverrideId, WeatherOverride) {
    fn from(n: NetOverride) -> Self {
        let over = WeatherOverride {
            rank: n.rank,
            region: n.has_region.then_some(RegionId(n.region)),
            state: n.state,
            hold: n.hold,
        };
        (OverrideId(n.id), over)
    }
}

impl ClockState {
    fn capture(clock: &WorldClock) -> Self {
        Self {
            game_seconds: clock.seconds(),
            time_scale: clock.effective_time_scale(),
            paused: clock.paused,
        }
    }
}

impl AuthoredState {
    /// The grid's fronts and overrides now.
    pub fn capture(grid: &WeatherGrid) -> Self {
        let mut net = Self {
            fingerprint: grid.fingerprint() as i64,
            revision: grid.authored_revision() as u32,
            at_s: grid.now_s(),
            ..Self::default()
        };
        for (slot, state) in net.fronts.iter_mut().zip(grid.front_states()) {
            *slot = state.into();
            net.front_count += 1;
        }
        for (at, (id, over)) in grid.overrides().enumerate() {
            // The ones that win stay: a higher rank, or the same and pushed later.
            let ahead = grid
                .overrides()
                .enumerate()
                .filter(|(other, (_, o))| (o.rank, *other) > (over.rank, at))
                .count();
            if ahead < MAX_NET_OVERRIDES {
                net.overrides[usize::from(net.override_count)] = (id, *over).into();
                net.override_count += 1;
            }
        }
        net
    }
}

impl RegionsState {
    /// The regions from `first` on, and their ground where the world keeps it.
    pub fn capture(grid: &WeatherGrid, wetness: Option<&SurfaceWetness>, first: u32) -> Self {
        let mut net = Self {
            revision: grid.authored_revision() as u32,
            first,
            has_wetness: wetness.is_some(),
            ground_at_s: wetness.map_or(0.0, SurfaceWetness::at_s),
            ..Self::default()
        };
        for at in 0..REGIONS_PER_ENTITY {
            let id = RegionId(first + at as u32);
            let Some(chain) = grid.region_chain(id) else {
                break;
            };
            net.chains[at] = chain.at_rest(grid.now_s()).into();
            // Before its first update a server's ground is dry.
            let ground = wetness.map(|w| w.region(id).unwrap_or_default());
            net.wetness[at] = ground.map_or_else(NetWetness::default, Into::into);
            net.count += 1;
        }
        net
    }
}

// ---------- The wire ----------

fn write_f64(w: &mut BitWriter<'_>, v: f64) -> Result<(), BitError> {
    w.write_bits(v.to_bits(), 64)
}

fn read_f64(r: &mut BitReader<'_>) -> Result<f64, BitError> {
    let v = f64::from_bits(r.read_bits(64)?);
    (v.abs() <= LARGEST)
        .then_some(v)
        .ok_or(BitError::OutOfRange)
}

/// A time or a scale: not below 0.
fn read_time(r: &mut BitReader<'_>) -> Result<f64, BitError> {
    let v = read_f64(r)?;
    (v >= 0.0).then_some(v).ok_or(BitError::OutOfRange)
}

fn write_f32s(w: &mut BitWriter<'_>, values: &[f32]) -> Result<(), BitError> {
    values
        .iter()
        .try_for_each(|v| w.write_bits(u64::from(v.to_bits()), 32))
}

fn read_f32s<const N: usize>(r: &mut BitReader<'_>) -> Result<[f32; N], BitError> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = f32::from_bits(r.read_bits(32)? as u32);
        if v.is_nan() || v.abs() > LARGEST_F32 {
            return Err(BitError::OutOfRange);
        }
    }
    Ok(out)
}

fn write_kind(w: &mut BitWriter<'_>, kind: WeatherKind) -> Result<(), BitError> {
    w.write_bits(kind.index() as u64, KIND_BITS)
}

fn read_kind(r: &mut BitReader<'_>) -> Result<WeatherKind, BitError> {
    let index = r.read_bits(KIND_BITS)? as usize;
    WeatherKind::ALL
        .get(index)
        .copied()
        .ok_or(BitError::OutOfRange)
}

/// A count of at most `max`.
fn read_count(r: &mut BitReader<'_>, bits: u32, max: usize) -> Result<u8, BitError> {
    let count = r.read_bits(bits)?;
    if count > max as u64 {
        return Err(BitError::OutOfRange);
    }
    Ok(count as u8)
}

fn write_state(w: &mut BitWriter<'_>, s: &WeatherState) -> Result<(), BitError> {
    write_kind(w, s.kind)?;
    write_f32s(
        w,
        &[
            s.intensity,
            s.cloud_cover,
            s.precip_mm_per_h,
            s.fog_density,
            s.temperature_c,
            s.humidity,
            s.lightning_per_min,
        ],
    )
}

fn read_state(r: &mut BitReader<'_>) -> Result<WeatherState, BitError> {
    let kind = read_kind(r)?;
    let [intensity, cloud_cover, precip_mm_per_h, fog_density, temperature_c, humidity, lightning_per_min] =
        read_f32s(r)?;
    Ok(WeatherState {
        kind,
        intensity,
        cloud_cover,
        precip_mm_per_h,
        fog_density,
        temperature_c,
        humidity,
        lightning_per_min,
    })
}

impl NetLook {
    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        write_kind(w, self.kind)?;
        write_f32s(w, &[self.intensity])?;
        let plain = *self == WeatherLook::of_kind(self.kind, self.intensity).into();
        w.write_bool(plain)?;
        if plain {
            return Ok(());
        }
        write_f32s(
            w,
            &[
                self.cloud_cover,
                self.precip_mm_per_h,
                self.fog_density,
                self.lightning_per_min,
                self.temperature_offset_c,
                self.humidity_offset,
                self.snow,
                self.wind_factor,
                self.gust_factor,
            ],
        )
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let kind = read_kind(r)?;
        let [intensity] = read_f32s(r)?;
        if r.read_bool()? {
            return Ok(WeatherLook::of_kind(kind, intensity).into());
        }
        let [cloud_cover, precip_mm_per_h, fog_density, lightning_per_min, temperature_offset_c, humidity_offset, snow, wind_factor, gust_factor] =
            read_f32s(r)?;
        Ok(Self {
            kind,
            intensity,
            cloud_cover,
            precip_mm_per_h,
            fog_density,
            lightning_per_min,
            temperature_offset_c,
            humidity_offset,
            snow,
            wind_factor,
            gust_factor,
        })
    }
}

impl NetChain {
    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        let at_rest = self.from == self.to && self.ramp_start_s == 0.0 && self.ramp_len_s == 0.0;
        w.write_bool(at_rest)?;
        self.to.write(w)?;
        if !at_rest {
            self.from.write(w)?;
            write_f64(w, self.ramp_start_s)?;
            write_f32s(w, &[self.ramp_len_s])?;
        }
        write_f64(w, self.next_decision_s)?;
        w.write_varint(self.decisions)
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let at_rest = r.read_bool()?;
        let to = NetLook::read(r)?;
        let mut chain = Self {
            from: to,
            to,
            ..Self::default()
        };
        if !at_rest {
            chain.from = NetLook::read(r)?;
            chain.ramp_start_s = read_f64(r)?;
            [chain.ramp_len_s] = read_f32s(r)?;
        }
        chain.next_decision_s = read_time(r)?;
        chain.decisions = r.read_varint()?;
        if chain.decisions < 0 {
            return Err(BitError::OutOfRange);
        }
        Ok(chain)
    }
}

impl NetFront {
    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(self.id.into(), 32)?;
        w.write_bits(self.kind as u64, KIND_BITS)?;
        write_f32s(
            w,
            &[
                self.centre_x,
                self.centre_z,
                self.velocity_x,
                self.velocity_z,
                self.radius_m,
                self.age_s,
                self.lifetime_s,
            ],
        )?;
        w.write_bool(self.entered)?;
        let own = self.profile != self.kind.profile();
        w.write_bool(own)?;
        if own {
            write_state(w, &self.profile)?;
        }
        Ok(())
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let id = r.read_bits(32)? as u32;
        let kind = r.read_bits(KIND_BITS)? as usize;
        let kind = *FrontKind::ALL.get(kind).ok_or(BitError::OutOfRange)?;
        let [centre_x, centre_z, velocity_x, velocity_z, radius_m, age_s, lifetime_s] =
            read_f32s(r)?;
        let entered = r.read_bool()?;
        let profile = if r.read_bool()? {
            read_state(r)?
        } else {
            kind.profile()
        };
        Ok(Self {
            id,
            kind,
            centre_x,
            centre_z,
            velocity_x,
            velocity_z,
            radius_m,
            age_s,
            lifetime_s,
            entered,
            profile,
        })
    }
}

impl NetOverride {
    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(self.id.into(), 32)?;
        self.rank.encode(w)?;
        w.write_bool(self.has_region)?;
        if self.has_region {
            w.write_bits(self.region.into(), 32)?;
        }
        write_state(w, &self.state)?;
        w.write_bool(self.hold)
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let id = r.read_bits(32)? as u32;
        let rank = i16::decode(r)?;
        let has_region = r.read_bool()?;
        let region = if has_region {
            r.read_bits(32)? as u32
        } else {
            0
        };
        Ok(Self {
            id,
            rank,
            has_region,
            region,
            state: read_state(r)?,
            hold: r.read_bool()?,
        })
    }
}

impl NetWetness {
    fn write(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        for share in [self.wetness, self.puddle, self.mud, self.exposure] {
            w.write_bits(share.into(), 8)?;
        }
        w.write_bits(self.snow_mm.into(), 16)
    }

    fn read(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let mut share = || r.read_bits(8).map(|v| v as u8);
        let (wetness, puddle, mud, exposure) = (share()?, share()?, share()?, share()?);
        Ok(Self {
            wetness,
            puddle,
            mud,
            exposure,
            snow_mm: r.read_bits(16)? as u16,
        })
    }
}

impl NetCodec for ClockState {
    const MAX_BITS: u32 = 64 + 64 + 1;

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        write_f64(w, self.game_seconds)?;
        write_f64(w, self.time_scale)?;
        w.write_bool(self.paused)
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Ok(Self {
            game_seconds: read_time(r)?,
            time_scale: read_time(r)?,
            paused: r.read_bool()?,
        })
    }
}

impl NetCodec for AuthoredState {
    const MAX_BITS: u32 = 64
        + 32
        + 64
        + FRONT_COUNT_BITS
        + MAX_FRONTS as u32 * FRONT_BITS
        + OVERRIDE_COUNT_BITS
        + MAX_NET_OVERRIDES as u32 * OVERRIDE_BITS;

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        let fronts = self.fronts.get(..usize::from(self.front_count));
        let overrides = self.overrides.get(..usize::from(self.override_count));
        let (Some(fronts), Some(overrides)) = (fronts, overrides) else {
            return Err(BitError::OutOfRange);
        };
        w.write_bits(self.fingerprint as u64, 64)?;
        w.write_bits(self.revision.into(), 32)?;
        write_f64(w, self.at_s)?;
        w.write_bits(self.front_count.into(), FRONT_COUNT_BITS)?;
        fronts.iter().try_for_each(|front| front.write(w))?;
        w.write_bits(self.override_count.into(), OVERRIDE_COUNT_BITS)?;
        overrides.iter().try_for_each(|over| over.write(w))
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let mut net = Self {
            fingerprint: r.read_bits(64)? as i64,
            revision: r.read_bits(32)? as u32,
            at_s: read_time(r)?,
            front_count: read_count(r, FRONT_COUNT_BITS, MAX_FRONTS)?,
            ..Self::default()
        };
        for front in net.fronts.iter_mut().take(net.front_count.into()) {
            *front = NetFront::read(r)?;
        }
        net.override_count = read_count(r, OVERRIDE_COUNT_BITS, MAX_NET_OVERRIDES)?;
        for over in net.overrides.iter_mut().take(net.override_count.into()) {
            *over = NetOverride::read(r)?;
        }
        Ok(net)
    }
}

impl NetCodec for RegionsState {
    const MAX_BITS: u32 = 32
        + FIRST_BITS
        + CHAIN_COUNT_BITS
        + 64
        + 1
        + REGIONS_PER_ENTITY as u32 * (CHAIN_BITS + WETNESS_BITS);

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        let count = usize::from(self.count);
        let Some(chains) = self.chains.get(..count) else {
            return Err(BitError::OutOfRange);
        };
        if self.first >= MAX_REGIONS {
            return Err(BitError::OutOfRange);
        }
        w.write_bits(self.revision.into(), 32)?;
        w.write_bits(self.first.into(), FIRST_BITS)?;
        w.write_bits(self.count.into(), CHAIN_COUNT_BITS)?;
        w.write_bool(self.has_wetness)?;
        if self.has_wetness {
            write_f64(w, self.ground_at_s)?;
        }
        for (chain, ground) in chains.iter().zip(&self.wetness) {
            chain.write(w)?;
            if self.has_wetness {
                ground.write(w)?;
            }
        }
        Ok(())
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let mut net = Self {
            revision: r.read_bits(32)? as u32,
            first: r.read_bits(FIRST_BITS)? as u32,
            count: read_count(r, CHAIN_COUNT_BITS, REGIONS_PER_ENTITY)?,
            has_wetness: r.read_bool()?,
            ..Self::default()
        };
        if net.first >= MAX_REGIONS {
            return Err(BitError::OutOfRange);
        }
        if net.has_wetness {
            net.ground_at_s = read_time(r)?;
        }
        for at in 0..usize::from(net.count) {
            net.chains[at] = NetChain::read(r)?;
            if net.has_wetness {
                net.wetness[at] = NetWetness::read(r)?;
            }
        }
        Ok(net)
    }
}

// ---------- The plugin ----------

/// How a client stands to the server's weather. A resource of a client's world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeatherSync {
    /// Something of it has not arrived yet, or not been taken in.
    #[default]
    Waiting,
    /// The client's sky is the server's.
    Following,
    /// The server or the client has no [`WeatherGrid`]: the time of day is the server's, and
    /// there is no weather to follow.
    ClockOnly,
    /// The client's grid is not the server's (its layout, seed, climate or calendar). The time
    /// of day is the server's, and the weather stays clear.
    OtherGrid,
}

impl Resource for WeatherSync {}

/// Puts the server's time and weather on every client (WTHR-06). Both sides also need
/// `euc_weather`'s `WeatherPlugin` (or `tick_weather` each tick) and, for weather, a
/// [`WeatherGrid`] made from the same description and climate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetWeatherPlugin {
    pub side: NetSide,
}

impl NetWeatherPlugin {
    /// Registers the components and [`WEATHER_CLASS`]. The game's shared setup calls it on both
    /// ends.
    pub fn register_replication(
        builder: &mut ReplicationRegistryBuilder,
    ) -> Result<(), RegistryError> {
        builder.register::<NetWeatherClock>()?;
        builder.register::<NetWeatherAuthored>()?;
        builder.register::<NetWeatherRegions>()?;
        // A global class is relevant everywhere; its radius is unused but must be above 0.
        builder.register_class(
            NetClassDesc::new(WEATHER_CLASS, 1.0)
                .with_global(true)
                .with_base_priority(WEATHER_PRIORITY),
        )?;
        Ok(())
    }

    /// Adds this side's system to `world`. `snapshot_hz` is the game's `env.snapshot_hz`
    /// ([`euc_weather::snapshot_hz`]), which only the server uses. A registry without
    /// [`WEATHER_CLASS`] sends nothing, with a warning.
    pub fn install(&self, world: &mut World, registry: &ReplicationRegistry, snapshot_hz: u32) {
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: &[],
        };
        match self.side {
            NetSide::Server => {
                let Some(class) = registry.class(WEATHER_CLASS) else {
                    tracing::warn!("the weather is not sent: its class is not registered");
                    return;
                };
                let mut publish = Publish::new(class, snapshot_hz);
                world.add_system_with(desc(PUBLISH_WEATHER), move |world: &mut World| {
                    publish.run(world);
                });
            }
            NetSide::Client => {
                world.insert_resource(WeatherSync::Waiting);
                let mut follow = Follow::new(world);
                world.add_system_with(desc(FOLLOW_WEATHER), move |world: &mut World| {
                    follow.run(world);
                });
            }
        }
    }
}

// ---------- The server ----------

struct Publish {
    class: NetClass,
    snapshot_hz: u32,
    /// Ticks since the last turn, times `snapshot_hz`.
    since_turn: u32,
    /// The clock at the last run.
    clock: Option<WorldClock>,
    /// Holds the clock and the authored part.
    source: Option<Entity>,
    /// One for each [`REGIONS_PER_ENTITY`] regions.
    regions: Vec<Entity>,
    /// The entity whose turn is next.
    cursor: usize,
    revision: u64,
    fingerprint: u64,
    touched: Vec<RegionId>,
    warned: bool,
}

impl Publish {
    fn new(class: NetClass, snapshot_hz: u32) -> Self {
        Self {
            class,
            snapshot_hz: snapshot_hz.max(1),
            since_turn: 0,
            clock: None,
            source: None,
            regions: Vec::new(),
            cursor: 0,
            revision: 0,
            fingerprint: 0,
            touched: Vec::new(),
            warned: false,
        }
    }

    fn spawn(&self, world: &mut World) -> Entity {
        let entity = world.spawn();
        let replicate = NetReplicate {
            class: self.class,
            template: None,
        };
        let _ = world.insert(entity, replicate);
        entity
    }

    fn run(&mut self, world: &mut World) {
        let Some(clock) = world.resource::<WorldClock>().copied() else {
            return;
        };
        self.since_turn += self.snapshot_hz;
        let turn = self.clock.is_none() || self.since_turn >= tick_hz(world);
        if turn {
            self.since_turn = 0;
        }
        let jumped = self.clock.is_none_or(|last| jumped(&last, &clock));
        let changed = self.clock.is_none_or(|last| {
            last.effective_time_scale() != clock.effective_time_scale()
                || last.paused != clock.paused
        });
        self.clock = Some(clock);
        let source = match self.source.filter(|e| world.is_alive(*e)) {
            Some(source) => source,
            None => self.spawn(world),
        };
        self.source = Some(source);
        if turn || jumped || changed {
            let state = ClockState::capture(&clock);
            write(world, source, NetWeatherClock { state });
        }
        self.run_grid(world, source, &clock, turn, jumped);
    }

    fn run_grid(
        &mut self,
        world: &mut World,
        source: Entity,
        clock: &WorldClock,
        turn: bool,
        jumped: bool,
    ) {
        let Some(grid) = world.resource_mut::<WeatherGrid>() else {
            if !self.regions.is_empty() {
                self.despawn_regions(world);
                let _ = world.remove::<NetWeatherAuthored>(source);
            }
            return;
        };
        if !grid.is_started() {
            // Put in this tick: it has no weather and no calendar before its first update.
            return;
        }
        grid.take_touched(&mut self.touched);
        let regions = grid.region_count() as usize;
        let entities = regions.div_ceil(REGIONS_PER_ENTITY);
        let revision = grid.authored_revision();
        let fresh = self.regions.len() != entities;
        // A grid that starts touches all it has, so this finds every new one, also one made as
        // the last was and changed as often.
        let whole = self.touched.len() == regions;
        // The calendar can change under the same grid.
        let fingerprint = if turn || fresh || whole {
            grid.fingerprint()
        } else {
            self.fingerprint
        };
        let other = fresh || whole || fingerprint != self.fingerprint;
        let overrides = grid.overrides().count();
        let many = overrides > MAX_NET_OVERRIDES;
        if many && !self.warned {
            tracing::warn!(
                overrides,
                max = MAX_NET_OVERRIDES,
                "more weather overrides than are sent: the lowest ranks stay behind"
            );
        }
        self.warned = many;
        if fresh {
            self.despawn_regions(world);
            for _ in 0..entities {
                let entity = self.spawn(world);
                self.regions.push(entity);
            }
        }
        if other || jumped || revision != self.revision {
            (self.revision, self.fingerprint) = (revision, fingerprint);
            if let Some(state) = world.resource::<WeatherGrid>().map(AuthoredState::capture) {
                write(world, source, NetWeatherAuthored { state });
            }
        }
        if other || jumped {
            for index in 0..entities {
                self.write_regions(world, index);
            }
            return;
        }
        let mut last = None;
        for at in 0..self.touched.len() {
            // Ascending, so an entity's regions come together.
            let index = self.touched[at].0 as usize / REGIONS_PER_ENTITY;
            if last != Some(index) {
                self.write_regions(world, index);
                last = Some(index);
            }
        }
        if turn {
            for _ in 0..per_turn(entities, clock.effective_time_scale(), self.snapshot_hz) {
                self.write_regions(world, self.cursor % entities);
                self.cursor = (self.cursor + 1) % entities;
            }
        }
    }

    fn despawn_regions(&mut self, world: &mut World) {
        for entity in self.regions.drain(..) {
            let _ = world.despawn(entity);
        }
    }

    fn write_regions(&self, world: &mut World, index: usize) {
        let Some(grid) = world.resource::<WeatherGrid>() else {
            return;
        };
        let first = (index * REGIONS_PER_ENTITY) as u32;
        let state = RegionsState::capture(grid, world.resource::<SurfaceWetness>(), first);
        write(world, self.regions[index], NetWeatherRegions { state });
    }
}

/// Gives `entity` the component, unless it has the very same.
fn write<T: Component + PartialEq>(world: &mut World, entity: Entity, net: T) {
    if world.get::<T>(entity) != Some(&net) {
        let _ = world.insert(entity, net);
    }
}

/// Whether the clock was set between two ticks: it went back, or on by more than a tick can be.
fn jumped(last: &WorldClock, now: &WorldClock) -> bool {
    let moved = now.seconds() - last.seconds();
    let scale = if last.paused && now.paused {
        0.0
    } else {
        last.effective_time_scale().max(now.effective_time_scale())
    };
    moved < 0.0 || moved > CLOCK_SLACK_S * scale
}

/// How many entities a turn takes: one, or as many as it needs for every region to have had its
/// turn within half the time that a grid catches up on.
fn per_turn(entities: usize, time_scale: f64, snapshot_hz: u32) -> usize {
    let turns = CATCH_UP_LIMIT_S / 2.0 * f64::from(snapshot_hz) / time_scale.max(1.0);
    ((entities as f64 / turns).ceil() as usize).clamp(1, entities)
}

// ---------- A client ----------

struct Follow {
    clocks: QueryState<(Entity, &'static NetWeatherClock)>,
    authored: QueryState<Entity, Changed<NetWeatherAuthored>>,
    changed: QueryState<Entity, Changed<NetWeatherRegions>>,
    every: QueryState<Entity, euc_ecs::With<NetWeatherRegions>>,
    /// The entity the clock comes from. A new one is a new server, or a replay that was wound.
    source: Option<Entity>,
    heard: ClockState,
    /// Game seconds still to bring the clock in by, and the ticks left to do it in.
    ease: Option<(f64, u32)>,
    /// The client's clock at the end of the last run.
    clock_s: f64,
    /// The fingerprint of the server's grid, once it is known.
    server_grid: Option<i64>,
    same_grid: bool,
    /// For each regions entity's worth of regions, the entity whose ground was taken.
    ground: Vec<Option<Entity>>,
    /// Regions entities with news that is still to be taken.
    pending: Vec<Entity>,
    /// Scratch.
    entities: Vec<Entity>,
}

impl Follow {
    fn new(world: &mut World) -> Self {
        Self {
            clocks: world.query(),
            authored: world.query_filtered(),
            changed: world.query_filtered(),
            every: world.query_filtered(),
            source: None,
            heard: ClockState::default(),
            ease: None,
            clock_s: 0.0,
            server_grid: None,
            same_grid: false,
            ground: Vec::new(),
            pending: Vec::new(),
            entities: Vec::new(),
        }
    }

    fn run(&mut self, world: &mut World) {
        let sync = self.step(world);
        if world.resource::<WeatherSync>() != Some(&sync) {
            world.insert_resource(sync);
        }
    }

    fn step(&mut self, world: &mut World) -> WeatherSync {
        // From the first tick on, or from when the game puts it in: a grid that waits is clear and
        // draws nothing of its own.
        if world
            .resource()
            .is_some_and(|grid: &WeatherGrid| !grid.is_led())
        {
            self.empty_grid(world);
        }
        // Both are asked every tick, so that neither holds an old change back.
        let authored_changed = self.authored.iter(world).count() > 0;
        self.entities.clear();
        self.entities.extend(self.changed.iter(world));

        // The newest, where a replay's old one is not gone yet.
        let clocks = self.clocks.iter(world).map(|(e, net)| (e, net.state));
        let Some((source, net)) = clocks.max_by_key(|(e, _)| e.to_bits()) else {
            self.source = None;
            return WeatherSync::Waiting;
        };
        let new = self.source != Some(source);
        self.source = Some(source);
        let set = self.follow_clock(world, &net, new);

        let Some(authored) = world.get::<NetWeatherAuthored>(source).map(|net| net.state) else {
            if self.server_grid.is_some() {
                // The server's weather went with its grid.
                self.empty_grid(world);
            }
            return WeatherSync::ClockOnly;
        };
        if world.resource::<WeatherGrid>().is_none() {
            self.server_grid = None;
            return WeatherSync::ClockOnly;
        }
        let regions = !self.entities.is_empty() || !self.pending.is_empty();
        let news = new || set.is_some() || authored_changed || regions;
        if !news && self.server_grid == Some(authored.fingerprint) {
            return self.stands();
        }
        // Taken out for the pass, so that the rest of the world can be read beside it.
        let Some(mut grid) = world.remove_resource::<WeatherGrid>() else {
            return WeatherSync::ClockOnly;
        };
        let sync = self.follow_grid(world, &mut grid, &authored, authored_changed, new, set);
        world.insert_resource(grid);
        sync
    }

    /// Leads the grid, if there is one, from clear weather on. The server's is still to come.
    fn empty_grid(&mut self, world: &mut World) {
        self.server_grid = None;
        self.pending.clear();
        if let Some(grid) = world.resource_mut::<WeatherGrid>() {
            grid.set_led(true);
        }
    }

    /// Takes scale and pause at once, and brings the time in. How many game seconds the time was
    /// set by, if it was.
    ///
    /// The clock may step back a little when the server's time slows: what was a moment at the old
    /// scale can be half a minute at the new one, and waiting for it would take that long.
    fn follow_clock(&mut self, world: &mut World, net: &ClockState, new: bool) -> Option<f64> {
        let hz = tick_hz(world);
        let clock = world.resource_mut::<WorldClock>()?;
        let mut set = None;
        if new || self.heard != *net {
            let scale = clock.effective_time_scale().max(net.time_scale).max(1.0);
            self.heard = *net;
            clock.set_time_scale(net.time_scale);
            clock.paused = net.paused;
            let off = net.game_seconds - clock.seconds();
            if new || off.abs() > CLOCK_SET_S * scale {
                clock.set_seconds(net.game_seconds);
                self.clock_s = clock.seconds();
                self.ease = None;
                set = Some(off);
            } else if let Some((left, _)) = &mut self.ease {
                *left = off;
            } else if off.abs() > CLOCK_SLACK_S * scale {
                self.ease = Some((off, (CLOCK_EASE_S * f64::from(hz)) as u32));
            }
        }
        if let Some((left, ticks)) = self.ease {
            // At most what this tick moved it on: it stands, and never runs backwards.
            let moved = (clock.seconds() - self.clock_s).max(0.0);
            let step = (left / f64::from(ticks.max(1))).max(-moved);
            clock.set_seconds(clock.seconds() + step);
            let left = left - step;
            self.ease = (ticks > 1 || left.abs() > 1e-3).then_some((left, ticks.max(2) - 1));
        }
        self.clock_s = clock.seconds();
        set
    }

    fn follow_grid(
        &mut self,
        world: &mut World,
        grid: &mut WeatherGrid,
        authored: &AuthoredState,
        authored_changed: bool,
        new: bool,
        set: Option<f64>,
    ) -> WeatherSync {
        // Another server, a grid the game has just put in, or another grid on the server.
        let begin = new || self.server_grid != Some(authored.fingerprint);
        if begin {
            grid.set_led(true);
            // The fingerprint has the calendar, which comes with an update.
            move_grid(world, grid);
            self.server_grid = Some(authored.fingerprint);
            self.same_grid = grid.fingerprint() as i64 == authored.fingerprint;
            self.ground.clear();
            let entities = (grid.region_count() as usize).div_ceil(REGIONS_PER_ENTITY);
            self.ground.resize(entities, None);
            if !self.same_grid {
                tracing::warn!(
                    "the server's weather grid is not this client's (layout, seed, climate or \
                     calendar): only its clock is followed"
                );
            }
        }
        if !self.same_grid {
            self.pending.clear();
            return self.stands();
        }
        let all = begin || set.is_some_and(|by| by.abs() > REWIND_TOLERANCE_S);
        if set.is_some() {
            // The fronts are placed at the grid's time.
            move_grid(world, grid);
        }
        if all {
            // Everything that has arrived is taken again: a grid lets go of its chains when the
            // time is set far, and an older chain is as good as a newer one.
            self.pending.clear();
            self.pending.extend(self.every.iter(world));
            self.ground.fill(None);
            if let Some(wetness) = world.resource_mut::<SurfaceWetness>() {
                wetness.skip_to(grid);
            }
        }
        if all || set.is_some() || authored_changed {
            apply_authored(grid, authored);
        }
        if !all {
            self.pending.append(&mut self.entities);
        }
        if authored_changed && !all {
            // A chain that arrived before the end of its hold waits under the hold that is now
            // gone. One from before the end is not asked: its decision may be long overdue.
            let since = authored.revision;
            let every = self.every.iter(world);
            self.pending
                .extend(every.filter(|entity| !is_older(world, *entity, since)));
            self.pending.sort_unstable_by_key(|entity| entity.to_bits());
            self.pending.dedup();
        }
        let count = self.pending.len().min(TAKEN_PER_TICK);
        self.entities.clear();
        self.entities.extend(self.pending.drain(..count));
        for &entity in &self.entities {
            apply_chains(world, grid, entity);
        }
        // What has come due since they were written is decided now.
        move_grid(world, grid);
        self.take_ground(world, grid);
        self.stands()
    }

    fn stands(&self) -> WeatherSync {
        if !self.same_grid {
            WeatherSync::OtherGrid
        } else if self.ground.iter().all(Option::is_some) {
            WeatherSync::Following
        } else {
            WeatherSync::Waiting
        }
    }

    /// The ground of the regions in `entities`, brought to this client's time.
    fn take_ground(&mut self, world: &mut World, grid: &WeatherGrid) {
        let clock = world.resource::<WorldClock>().copied();
        let drivers = clock.map_or_else(Default::default, |clock| wetness_drivers(world, &clock));
        // Taken out for the pass, so that the components can be read beside it.
        let mut wetness = world.remove_resource::<SurfaceWetness>();
        for &entity in &self.entities {
            let Some(NetWeatherRegions { state: net }) = world.get::<NetWeatherRegions>(entity)
            else {
                continue;
            };
            let Some(taken) = self.ground.get_mut(net.first as usize / REGIONS_PER_ENTITY) else {
                continue;
            };
            let first = taken.replace(entity) != Some(entity);
            let Some(wetness) = wetness.as_mut().filter(|_| net.has_wetness) else {
                continue;
            };
            for (at, ground) in net.wetness.iter().take(net.count.into()).enumerate() {
                let id = RegionId(net.first + at as u32);
                let theirs = SurfaceSample::from(*ground);
                // Setting a region starts its ground under roofs again, so not for a little.
                if first || wetness.region(id).is_none_or(|ours| is_off(&ours, &theirs)) {
                    wetness.set_region_from(id, theirs, net.ground_at_s, grid, drivers);
                }
            }
        }
        if let Some(wetness) = wetness {
            world.insert_resource(wetness);
        }
    }
}

/// Whether the regions of `entity` were written before the authored part's revision `since`.
fn is_older(world: &World, entity: Entity, since: u32) -> bool {
    // The count goes round.
    let net = world.get::<NetWeatherRegions>(entity);
    net.is_none_or(|net| net.state.revision.wrapping_sub(since) > u32::MAX / 2)
}

fn apply_chains(world: &World, grid: &mut WeatherGrid, entity: Entity) {
    let Some(NetWeatherRegions { state: net }) = world.get::<NetWeatherRegions>(entity) else {
        return;
    };
    for (at, chain) in net.chains.iter().take(net.count.into()).enumerate() {
        grid.set_region_chain(RegionId(net.first + at as u32), (*chain).into());
    }
}

/// Whether a client's ground is so far from the server's that somebody would see it.
fn is_off(ours: &SurfaceSample, theirs: &SurfaceSample) -> bool {
    let share = |a: f32, b: f32| (a - b).abs() > WETNESS_SLACK;
    share(ours.wetness, theirs.wetness)
        || share(ours.puddle, theirs.puddle)
        || share(ours.mud, theirs.mud)
        || share(ours.exposure, theirs.exposure)
        || (ours.snow_m - theirs.snow_m).abs() > SNOW_SLACK_M
}

fn move_grid(world: &World, grid: &mut WeatherGrid) {
    let calendar = world.resource::<SeasonCalendar>().copied();
    if let Some(clock) = world.resource::<WorldClock>() {
        grid.update(clock, &calendar.unwrap_or_default());
    }
}

fn apply_authored(grid: &mut WeatherGrid, net: &AuthoredState) {
    let mut fronts = [FrontState::from(NetFront::default()); MAX_FRONTS];
    for (state, front) in fronts.iter_mut().zip(net.fronts) {
        *state = front.into();
    }
    let count = usize::from(net.front_count).min(MAX_FRONTS);
    grid.set_fronts(net.at_s, &fronts[..count]);
    let mut overrides = [NetOverride::default().into(); MAX_NET_OVERRIDES];
    for (slot, over) in overrides.iter_mut().zip(net.overrides) {
        *slot = over.into();
    }
    let count = usize::from(net.override_count).min(MAX_NET_OVERRIDES);
    grid.set_overrides(&overrides[..count]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_region_has_its_turn_within_half_the_catch_up() {
        for entities in [1, 2, 32, 100, 1_280] {
            for scale in [0.0, 1.0, 120.0, 600.0, 1_440.0] {
                for hz in [1, 4, 10] {
                    let turn = per_turn(entities, scale, hz);
                    assert!((1..=entities).contains(&turn));
                    // Game seconds until the last of them has had its turn.
                    let round = entities.div_ceil(turn) as f64 * scale / f64::from(hz);
                    assert!(
                        round <= CATCH_UP_LIMIT_S / 2.0,
                        "{entities} entities, {turn} a turn at {scale} and {hz} Hz: {round} s"
                    );
                }
            }
        }
        assert_eq!(per_turn(32, 120.0, 1), 1);
        assert_eq!(per_turn(1_280, 1_440.0, 1), 7);
    }
}
