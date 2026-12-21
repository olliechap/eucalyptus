//! WTHR-09: the shelter mask (`SHLT`), the `"shelter"` cell payload, and the exposure classes
//! that keep roofs dry.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_weather::{
    install_weather, tick_weather, ClimateProfile, EnvError, RegionId, SeasonTable, ShelterKind,
    ShelterMap, ShelterMask, SurfaceSample, SurfaceWetness, WeatherGrid, WeatherGridDesc,
    WeatherKind, WeatherOverride, WeatherState, WetnessClipmap, WetnessSettings, WorldClock,
    EXPOSURE_CLASSES, RANK_MISSION, SHELTER_KIND,
};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellPayloadKind, CellState, CellStreamer, DataLayerId,
    GridDesc, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const SHELTER: u64 = payload_kind_hash(SHELTER_KIND);

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn grid() -> GridDesc {
    GridDesc::default()
}

/// Leaf cells from the world origin: cell (0, 0) covers x and z in 0..128 m.
fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dz, 0).unwrap()
}

/// A 1 m mask of `c` with `texel(x, z)` giving `[exposure, capacity]`.
fn mask(c: CellId, texel: impl Fn(usize, usize) -> [u8; 2]) -> ShelterMask {
    let mut m = ShelterMask::open(c, 1.0, 128);
    for z in 0..128 {
        for x in 0..128 {
            let [e, p] = texel(x, z);
            m.exposure[z * 128 + x] = e;
            m.puddle_capacity[z * 128 + x] = p;
        }
    }
    m
}

/// Cell (0, 0) with a roof over x < 32, half shelter over 32..64 and open sky past it.
fn roofed() -> ShelterMask {
    mask(cell(0, 0), |x, _| match x {
        0..32 => [0, 255],
        32..64 => [128, 255],
        _ => [255, 255],
    })
}

fn storm() -> WeatherState {
    WeatherState {
        precip_mm_per_h: 5.0,
        temperature_c: 12.0,
        humidity: 0.95,
        cloud_cover: 1.0,
        ..WeatherState::of_kind(WeatherKind::Storm, 0.8, 12.0, 0.9)
    }
}

fn fair() -> WeatherState {
    WeatherState {
        temperature_c: 22.0,
        humidity: 0.4,
        ..WeatherState::of_kind(WeatherKind::Clear, 0.0, 22.0, 0.4)
    }
}

fn always_clear() -> ClimateProfile {
    let mut row = [0.0; 8];
    row[WeatherKind::Clear.index()] = 1.0;
    ClimateProfile {
        probabilities: SeasonTable::uniform(row),
        ..ClimateProfile::temperate()
    }
}

/// A world with a clock at `time_scale`, a 4 × 4 grid under `weather` everywhere, surface
/// wetness and the default settings, ticked once.
fn world(weather: WeatherState, time_scale: f64, hz: u32) -> World {
    let mut world = World::new(WorldDesc::default());
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(4, 4, 2048, 7), always_clear()).unwrap();
    grid.push_override(WeatherOverride::world(RANK_MISSION, weather));
    world.insert_resource(grid);
    world.insert_resource(SurfaceWetness::default());
    world.insert_resource(WetnessSettings {
        refresh_hz: hz,
        server_precise: false,
    });
    let mut clock = WorldClock::at(0, 150, 12.0);
    clock.time_scale = time_scale;
    install_weather(&mut world, clock);
    tick(&mut world, 1);
    world
}

fn tick(world: &mut World, ticks: u32) {
    for _ in 0..ticks {
        tick_weather(world, 1.0 / 60.0);
    }
}

fn wetness(world: &World) -> &SurfaceWetness {
    world.resource::<SurfaceWetness>().unwrap()
}

fn bits(s: SurfaceSample) -> [u32; 5] {
    [
        s.wetness.to_bits(),
        s.puddle.to_bits(),
        s.snow_m.to_bits(),
        s.mud.to_bits(),
        s.exposure.to_bits(),
    ]
}

fn map_with(masks: impl IntoIterator<Item = ShelterMask>) -> ShelterMap {
    let mut map = ShelterMap::new(grid());
    for m in masks {
        map.insert(m).unwrap();
    }
    map
}

// ---------- The blob ----------

#[test]
fn a_shelter_mask_round_trips_and_its_layout_is_locked() {
    let c = CellId::new(0, 3, 5, 0).unwrap();
    let small = ShelterMask {
        cell: c,
        resolution_m: 0.5,
        side: 2,
        exposure: vec![0, 64, 128, 255],
        puddle_capacity: vec![255, 1, 2, 3],
    };
    let bytes = small.encode();
    let bits = c.to_bits().to_le_bytes();
    let mut expected = vec![b'S', b'H', b'L', b'T', 1, 0, 0x00, 0x00, 0x00, 0x3f];
    expected.extend_from_slice(&bits);
    expected.extend_from_slice(&[2, 0, 0, 64, 128, 255, 255, 1, 2, 3]);
    assert_eq!(bytes, expected);
    // The cell's bits: level 0, slab 0, y 5, x 3.
    assert_eq!(c.to_bits(), (5u64 << 27) | 3);
    assert_eq!(ShelterMask::decode(&bytes).unwrap(), small);
    let full = roofed();
    let encoded = full.encode();
    assert_eq!(encoded.len(), 20 + 2 * 128 * 128);
    assert_eq!(ShelterMask::decode(&encoded).unwrap(), full);
    // An open mask is all sky and full capacity.
    let open = ShelterMask::open(c, 1.0, 128);
    assert!(open
        .exposure
        .iter()
        .chain(&open.puddle_capacity)
        .all(|b| *b == 255));
}

#[test]
fn a_bad_shelter_blob_is_an_error_not_a_panic() {
    let good = ShelterMask::open(cell(0, 0), 32.0, 4).encode();
    let mut cases: Vec<(Vec<u8>, &str)> = vec![
        (Vec::new(), "empty"),
        (good[..19].to_vec(), "short header"),
        (good[..good.len() - 1].to_vec(), "short planes"),
        ([good.as_slice(), &[0]].concat(), "long"),
    ];
    let mut patch = |at: usize, with: &[u8], why: &'static str| {
        let mut bytes = good.clone();
        bytes[at..at + with.len()].copy_from_slice(with);
        cases.push((bytes, why));
    };
    patch(0, b"SHLX", "magic");
    patch(6, &f32::NAN.to_le_bytes(), "NaN resolution");
    patch(6, &(-1.0f32).to_le_bytes(), "negative resolution");
    patch(6, &0.0f32.to_le_bytes(), "zero resolution");
    patch(
        10,
        &CellId::new(1, 0, 0, 0).unwrap().to_bits().to_le_bytes(),
        "level 1",
    );
    patch(
        10,
        &CellId::new(0, 0, 0, 33).unwrap().to_bits().to_le_bytes(),
        "slab",
    );
    patch(18, &0u16.to_le_bytes(), "side 0");
    patch(18, &1025u16.to_le_bytes(), "side 1025");
    for (bytes, why) in &cases {
        match ShelterMask::decode(bytes) {
            Err(EnvError::BadShelter(_)) => {}
            other => panic!("{why}: {other:?}"),
        }
    }
    let mut newer = good.clone();
    newer[4] = 2;
    assert_eq!(ShelterMask::decode(&newer), Err(EnvError::BadVersion(2)));
    // A mask that decodes but does not fit the grid is refused at insert.
    let mut map = ShelterMap::new(grid());
    let wrong_size = ShelterMask::open(cell(0, 0), 1.0, 64);
    assert!(matches!(
        map.insert(wrong_size),
        Err(EnvError::BadShelter(_))
    ));
    let outside = ShelterMask::open(CellId::new(0, 5000, 0, 0).unwrap(), 1.0, 128);
    assert!(matches!(map.insert(outside), Err(EnvError::BadShelter(_))));
    let mut short = ShelterMask::open(cell(0, 0), 1.0, 128);
    short.exposure.pop();
    assert!(matches!(map.insert(short), Err(EnvError::BadShelter(_))));
    assert!(map.is_empty());
    assert_eq!(map.revision(), 0);
    // 10,000 seeded blobs: truncated, flipped and random, never a panic, and a blob that
    // decodes encodes back to itself.
    let mut rng = Rng::stream(9, StreamId::from_name("euc_weather.tests.shelter_blobs"));
    for _ in 0..10_000 {
        let mut bytes = good.clone();
        match rng.next_u32() % 4 {
            0 => bytes.truncate(rng.next_u32() as usize % (good.len() + 1)),
            1 => {
                for _ in 0..1 + rng.next_u32() % 4 {
                    let at = rng.next_u32() as usize % bytes.len();
                    bytes[at] ^= 1 << (rng.next_u32() % 8);
                }
            }
            2 => {
                let len = rng.next_u32() as usize % 64;
                bytes = (0..len).map(|_| rng.next_u32() as u8).collect();
            }
            _ => {
                let at = 4 + rng.next_u32() as usize % 16;
                bytes[at] = rng.next_u32() as u8;
            }
        }
        if let Ok(mask) = ShelterMask::decode(&bytes) {
            assert_eq!(mask.encode(), bytes);
            let _ = ShelterMap::new(grid()).insert(mask);
        }
    }
}

// ---------- The map ----------

#[test]
fn the_map_reads_exposure_and_capacity_where_a_mask_is_resident() {
    let mut map = map_with([roofed()]);
    assert_eq!(map.len(), 1);
    assert!(map.heap_bytes() >= 2 * 128 * 128);
    assert_eq!(map.revision(), 1);
    assert_eq!(map.exposure_at(at(10.0, 10.0)), Some(0.0));
    assert_eq!(map.exposure_at(at(40.5, 127.9)), Some(128.0 / 255.0));
    assert_eq!(map.exposure_at(at(100.0, 0.0)), Some(1.0));
    assert_eq!(map.capacity_at(at(100.0, 0.0)), Some(1.0));
    assert_eq!(map.exposure_at(at(-1.0, 10.0)), None);
    assert_eq!(map.exposure_at(at(130.0, 10.0)), None);
    assert_eq!(map.exposure_at(at(f64::NAN, 10.0)), None);
    assert_eq!(map.exposure_at(at(1.0e9, 10.0)), None);
    map.remove(cell(0, 0));
    map.remove(cell(0, 0));
    assert_eq!(map.revision(), 2);
    assert_eq!(map.exposure_at(at(10.0, 10.0)), None);
}

// ---------- The payload kind ----------

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activation: Activation,
    world: World,
    tick: u64,
}

impl Rig {
    fn new(payloads: &[(CellId, Vec<u8>)], role: PartitionRole, server_relevant: bool) -> Rig {
        let mut builder = ManifestBuilder::new(grid());
        let mut io = ScriptedIo::new(3);
        for (c, bytes) in payloads {
            let id = AssetId((u128::from(SHELTER) << 65) | (u128::from(c.to_bits()) << 1) | 1);
            builder.add_payload(
                *c,
                PayloadRecord {
                    kind: SHELTER,
                    layer: None,
                    asset: id,
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            io.insert(id, 0, bytes.clone());
        }
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(role);
        activation
            .register_payload_kind(Box::new(ShelterKind::new(grid(), server_relevant)))
            .unwrap();
        Rig {
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            io,
            activation,
            world: World::new(WorldDesc::default()),
            tick: 0,
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            let mut activator = self.activation.with_world(&mut self.world);
            self.streamer
                .update(self.tick, &mut self.io, &mut activator);
        }
    }

    fn map(&self) -> Option<&ShelterMap> {
        self.world.resource::<ShelterMap>()
    }
}

#[test]
fn the_shelter_kind_follows_cells_in_and_out() {
    let (a, b) = (cell(0, 0), cell(1, 0));
    let other = mask(b, |_, _| [200, 100]);
    let mut wrong_cell = roofed().encode();
    // A mask whose header names another cell fails the cell it was cooked into.
    let c = cell(2, 0);
    wrong_cell[10..18].copy_from_slice(&cell(3, 0).to_bits().to_le_bytes());
    let mut rig = Rig::new(
        &[(a, roofed().encode()), (b, other.encode()), (c, wrong_cell)],
        PartitionRole::Client,
        false,
    );
    rig.streamer.set_wanted(a, true, None);
    rig.streamer.set_wanted(c, true, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Active);
    assert_eq!(rig.streamer.state(c), CellState::Unloaded);
    assert!(rig
        .streamer
        .failure(c)
        .unwrap_or_default()
        .contains("another cell"));
    assert_eq!(rig.map().unwrap().len(), 1);
    assert_eq!(rig.map().unwrap().exposure_at(at(10.0, 10.0)), Some(0.0));
    assert_eq!(rig.map().unwrap().exposure_at(at(150.0, 10.0)), None);
    // The neighbour comes, the first cell goes and takes its mask.
    rig.streamer.set_wanted(b, true, None);
    rig.streamer.set_wanted(a, false, None);
    rig.run(12);
    assert_eq!(rig.streamer.state(a), CellState::Unloaded);
    assert_eq!(rig.streamer.state(b), CellState::Active);
    let map = rig.map().unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(map.exposure_at(at(10.0, 10.0)), None);
    assert_eq!(map.exposure_at(at(150.0, 10.0)), Some(200.0 / 255.0));
    assert_eq!(map.capacity_at(at(150.0, 10.0)), Some(100.0 / 255.0));
    assert_eq!(rig.activation.counters().unknown_kind_payloads, 0);
}

#[test]
fn a_layer_shelter_payload_is_counted_not_applied() {
    let mut kind = ShelterKind::new(grid(), true);
    let mut world = World::new(WorldDesc::default());
    let c = cell(0, 0);
    kind.on_loaded(
        c,
        None,
        &ShelterMask::open(c, 1.0, 128).encode(),
        &mut world,
    )
    .unwrap();
    kind.on_activate(c, &mut world);
    let layer = DataLayerId(4);
    // A destruction state's roofless mask: counted and left out, not even decoded.
    kind.on_loaded(c, Some(layer), &roofed().encode(), &mut world)
        .unwrap();
    kind.on_loaded(c, Some(layer), b"not a mask", &mut world)
        .unwrap();
    kind.on_layer_activate(c, layer, &mut world);
    assert_eq!(kind.ignored_layer_payloads(), 2);
    assert_eq!(kind.staged(), 0);
    let map = world.resource::<ShelterMap>().unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(map.exposure_at(at(10.0, 10.0)), Some(1.0));
    assert_eq!(map.revision(), 1);
    kind.on_layer_deactivate(c, layer, &mut world);
    kind.on_layer_unloaded(c, layer, &mut world);
    assert_eq!(world.resource::<ShelterMap>().unwrap().len(), 1);
    kind.on_deactivate(c, &mut world);
    kind.on_unloaded(c, &mut world);
    assert!(world.resource::<ShelterMap>().unwrap().is_empty());
}

#[test]
fn servers_load_shelter_only_with_precise_wetness() {
    use euc_reflect::settings::SettingValue::Bool;
    let off = WetnessSettings::from_settings(&resolved(&[])).unwrap();
    let on =
        WetnessSettings::from_settings(&resolved(&[("env.server_precise_wetness", Bool(true))]))
            .unwrap();
    assert!(!off.server_precise && on.server_precise);
    let a = cell(0, 0);
    for (role, settings, loads) in [
        (PartitionRole::Server, off, false),
        (PartitionRole::Server, on, true),
        (PartitionRole::Client, off, true),
    ] {
        let mut rig = Rig::new(&[(a, roofed().encode())], role, settings.server_precise);
        rig.streamer.set_wanted(a, true, None);
        rig.run(12);
        assert_eq!(rig.streamer.state(a), CellState::Active);
        assert_eq!(
            rig.map().map_or(0, ShelterMap::len),
            usize::from(loads),
            "{role:?}"
        );
        let skipped = rig.activation.counters().client_only_payloads;
        assert_eq!(skipped, u64::from(!loads), "{role:?}");
    }
}

/// Resolved settings from the module's own settings file, with `saved` on top.
fn resolved(
    saved: &[(&str, euc_reflect::settings::SettingValue)],
) -> euc_reflect::settings::Resolved {
    use euc_reflect::settings::{Catalogue, ModuleSettings, Values};
    let text =
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron");
    let module = ModuleSettings::from_ron(text).unwrap();
    let mut values = Values::new();
    for (key, value) in saved {
        values.set(*key, value.clone());
    }
    Catalogue::new(vec![module]).resolve(&values, None)
}

// ---------- Wetness under shelter ----------

/// The gate: two game hours of storm leave the ground under a roof without water or snow,
/// open ground soaked, and half shelter in between.
#[test]
fn roofs_stay_dry_in_the_rain() {
    let mut world = world(storm(), 60.0, 2);
    world.insert_resource(map_with([roofed()]));
    // Two game hours at 60x: 7,200 ticks.
    tick(&mut world, 7_200);
    let map = world.resource::<ShelterMap>().unwrap();
    let w = wetness(&world);
    let roof = w.sample_sheltered(at(10.0, 10.0), map);
    let half = w.sample_sheltered(at(40.0, 10.0), map);
    let open = w.sample_sheltered(at(100.0, 10.0), map);
    assert_eq!((roof.wetness, roof.puddle, roof.snow_m), (0.0, 0.0, 0.0));
    assert_eq!(roof.exposure, 0.0);
    assert_eq!(open.wetness, 1.0);
    assert!(open.puddle > 0.5, "{open:?}");
    assert_eq!(bits(open), bits(w.sample_coarse(at(100.0, 10.0))));
    assert!(half.wetness > 0.0 && half.puddle < open.puddle, "{half:?}");
    assert!(half.puddle > 0.0, "{half:?}");
    assert!((half.exposure - 0.5).abs() < 0.01);
    // Every region's roof class is dry, and its classes are ordered by exposure.
    for id in 0..16 {
        let classes = w.region_classes(RegionId(id)).unwrap();
        assert_eq!(classes[0].wetness, 0.0);
        assert_eq!(classes.map(|c| c.exposure), EXPOSURE_CLASSES);
        for pair in classes.windows(2) {
            assert!(pair[0].wetness + pair[0].puddle <= pair[1].wetness + pair[1].puddle);
        }
    }
    // Cold rain: snow lies in the open and not under the roof.
    let mut cold = world_with_mask(
        WeatherState {
            temperature_c: -4.0,
            ..storm()
        },
        roofed(),
    );
    tick(&mut cold, 3_600);
    let map = cold.resource::<ShelterMap>().unwrap();
    let w = wetness(&cold);
    assert_eq!(w.sample_sheltered(at(10.0, 10.0), map).snow_m, 0.0);
    assert!(w.sample_sheltered(at(100.0, 10.0), map).snow_m > 0.03);
}

fn world_with_mask(weather: WeatherState, mask: ShelterMask) -> World {
    let mut world = world(weather, 60.0, 2);
    world.insert_resource(map_with([mask]));
    world
}

#[test]
fn sheltered_ground_dries_in_the_shade() {
    let mut world = world_with_mask(fair(), roofed());
    let soaked = SurfaceSample {
        wetness: 1.0,
        puddle: 0.0,
        mud: 0.5,
        ..SurfaceSample::default()
    };
    {
        let w = world.resource_mut::<SurfaceWetness>().unwrap();
        for id in 0..16 {
            w.set_region(RegionId(id), soaked);
            // The region's classes are reset with it.
            let classes = w.region_classes(RegionId(id)).unwrap();
            assert!(classes.iter().all(|c| c.wetness == 1.0 && c.mud == 0.5));
        }
    }
    // Two game hours of sun.
    tick(&mut world, 7_200);
    let map = world.resource::<ShelterMap>().unwrap();
    let w = wetness(&world);
    let roof = w.sample_sheltered(at(10.0, 10.0), map);
    let open = w.sample_sheltered(at(100.0, 10.0), map);
    assert!(roof.wetness < 1.0, "{roof:?}");
    assert!(roof.wetness > open.wetness, "{roof:?} {open:?}");
}

#[test]
fn open_sky_with_a_mask_equals_the_coarse_value() {
    let mut world = world(storm(), 60.0, 2);
    tick(&mut world, 1_800);
    let w = wetness(&world);
    let masks = (0..4).map(|i| ShelterMask::open(cell(i % 2, i / 2), 1.0, 128));
    let map = map_with(masks);
    for (x, z) in [(0.0, 0.0), (10.5, 3.25), (127.9, 255.9), (200.0, 17.0)] {
        let p = at(x, z);
        assert!(map.exposure_at(p).is_some());
        assert_eq!(bits(w.sample_sheltered(p, &map)), bits(w.sample_coarse(p)));
    }
}

#[test]
fn without_a_mask_the_sample_is_the_coarse_one() {
    let mut world = world(storm(), 60.0, 2);
    tick(&mut world, 1_800);
    let w = wetness(&world);
    let empty = ShelterMap::new(grid());
    let elsewhere = map_with([roofed()]);
    for (x, z) in [(-10.0, 0.0), (500.0, -300.0), (1.0e9, 0.0), (f64::NAN, 1.0)] {
        let p = at(x, z);
        assert_eq!(
            bits(w.sample_sheltered(p, &empty)),
            bits(w.sample_coarse(p))
        );
        assert_eq!(
            bits(w.sample_sheltered(p, &elsewhere)),
            bits(w.sample_coarse(p))
        );
        assert_eq!(bits(w.sample(p)), bits(w.sample_coarse(p)));
    }
}

#[test]
fn puddles_follow_the_capacity_plane() {
    let mut world = world_with_mask(
        storm(),
        mask(cell(0, 0), |x, _| match x {
            0..32 => [255, 0],
            32..64 => [255, 51],
            _ => [255, 255],
        }),
    );
    tick(&mut world, 7_200);
    let map = world.resource::<ShelterMap>().unwrap();
    let w = wetness(&world);
    let coarse = w.sample_coarse(at(40.0, 10.0));
    assert!(coarse.puddle > 0.5);
    let sheds = w.sample_sheltered(at(10.0, 10.0), map);
    assert_eq!((sheds.wetness, sheds.puddle), (1.0, 0.0));
    let fifth = w.sample_sheltered(at(40.0, 10.0), map);
    assert!((fifth.puddle - coarse.puddle * 0.2).abs() < 1e-6);
    assert_eq!(fifth.wetness, coarse.wetness);
    let full = w.sample_sheltered(at(100.0, 10.0), map);
    assert_eq!(bits(full), bits(w.sample_coarse(at(100.0, 10.0))));
}

#[test]
fn class_tables_agree_whatever_the_slice_rate() {
    let light = WeatherState {
        precip_mm_per_h: 1.0,
        ..storm()
    };
    let run = |hz: u32| {
        let mut world = world(light, 60.0, hz);
        tick(&mut world, 1_800);
        // Stop the clock and let every region's classes catch up with it.
        world.resource_mut::<WorldClock>().unwrap().paused = true;
        tick(&mut world, 120);
        (0..16)
            .map(|id| wetness(&world).region_classes(RegionId(id)).unwrap())
            .collect::<Vec<_>>()
    };
    let (slow, fast) = (run(1), run(10));
    assert!(
        slow[5][3].wetness > 0.1 && slow[5][3].wetness < 1.0,
        "{:?}",
        slow[5]
    );
    for (a, b) in slow.iter().flatten().zip(fast.iter().flatten()) {
        for (x, y) in [
            (a.wetness, b.wetness),
            (a.puddle, b.puddle),
            (a.snow_m, b.snow_m),
            (a.mud, b.mud),
        ] {
            assert!((x - y).abs() < 1e-3, "{a:?} {b:?}");
        }
    }
    // The same rate twice is the same to the bit.
    let again = run(10);
    let flat =
        |v: &Vec<[SurfaceSample; 4]>| v.iter().flatten().map(|s| bits(*s)).collect::<Vec<_>>();
    assert_eq!(flat(&again), flat(&fast));
}

#[test]
fn the_sheltered_sample_does_not_depend_on_the_camera() {
    let run = |camera: bool| {
        let mut world = world_with_mask(storm(), roofed());
        if camera {
            world.insert_resource(WetnessClipmap::new());
        }
        for step in 0..60 {
            if let Some(clipmap) = world.resource_mut::<WetnessClipmap>() {
                clipmap.set_centre(at(f64::from(step) * 300.0, -f64::from(step) * 70.0));
            }
            tick(&mut world, 30);
        }
        let map = world.resource::<ShelterMap>().unwrap();
        let w = wetness(&world);
        let samples: Vec<[u32; 5]> = [(10.0, 10.0), (40.0, 10.0), (100.0, 10.0), (-900.0, 50.0)]
            .into_iter()
            .map(|(x, z)| bits(w.sample_sheltered(at(x, z), map)))
            .collect();
        let classes: Vec<[u32; 5]> = (0..16)
            .flat_map(|id| w.region_classes(RegionId(id)).unwrap())
            .map(bits)
            .collect();
        (samples, classes)
    };
    assert_eq!(run(true), run(false));
}
