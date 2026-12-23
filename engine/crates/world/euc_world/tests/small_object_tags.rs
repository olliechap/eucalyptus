//! MEM-23: how far `EucAllocator`'s small-block tags drift from the truth under a streaming
//! workload. A block under `LARGE_ALLOCATION` has no header, and since MEM-24 its address gives its
//! tag (before, its free charged the freeing thread's); built with `--cfg euc_exact_tags`, `LARGE_ALLOCATION` is 1, the smallest size a
//! `GlobalAlloc` call can ask for, and every block carries its tag. The same workload runs in two processes, one of each build; each writes the
//! live bytes of every fixed tag at fixed frames, and the run that finds the other's file prints
//! the figure: the sum over tags of |normal − exact| ÷ the total live, at each fixed frame.
//!
//! The workload: a headless app (`AppMode::Headless`, two workers) streams a generated world
//! (32 × 32 leaf cells of reflected props, no game content) from a zstd package through
//! `euc_io`, whose decode stage runs on the app's job pool, for 2,000 ticks, while one
//! streaming source circles the world. Jobs run under their `JobDesc::tag` (KERN-37); the tick
//! runs under the tag named by `EUC_MEM23_TICK_TAG` (a fixed tag's name; default `World`, as
//! world partition's spec charges its work). No engine code sets a tag on the tick yet. IO's
//! decode jobs and IO threads charge `Streaming` (IO-38), so `EUC_MEM23_TICK_TAG=Streaming` is the
//! control: both sides of the handoff share one tag.
//!
//! The two runs are made comparable at tick boundaries: every read is waited for when it is
//! asked for, and handed to the streamer at its next poll, so which cells load and activate on
//! which tick does not depend on thread timing; before each sample, every worker flushes its
//! counters. The IO threads flush theirs only when they exit, after the last sample, so the
//! all-tag totals are compared within what those threads can hold back (see `LAG_BYTES`).
//!
//! Its own binary: the allocator is the process's. Run it both ways from `engine/`:
//!
//! ```text
//! cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
//! RUSTFLAGS="--cfg euc_exact_tags" cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
//! ```
//!
//! and the control, the same pair with the tick `Streaming`:
//!
//! ```text
//! EUC_MEM23_TICK_TAG=Streaming cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
//! EUC_MEM23_TICK_TAG=Streaming RUSTFLAGS="--cfg euc_exact_tags" cargo test -p euc_world --test small_object_tags -- --ignored --nocapture
//! ```
//!
//! The runs write `mem23-normal-<Tag>.txt` and `mem23-exact-<Tag>.txt` (`<Tag>` the tick's tag)
//! to `EUC_MEM23_DIR`, or to the target's test temporary directory; the second run of a pair
//! prints the figure.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_asset_db::AssetId;
use euc_ecs::{Component, World, WorldDesc};
use euc_io::{
    Io, IoConfig, PackageAsset, PackageMount, PackageReader, PackageWriter, ResidencyManager,
    VerifyMode, Vfs,
};
use euc_kernel::{App, AppDesc, AppMode, JobDesc, JobSystem, TaskPriority};
use euc_math::{DVec3, WorldPos};
use euc_memory::{
    flush_thread_counters, tag_stats, with_tag, EucAllocator, MemTag, LARGE_ALLOCATION,
};
use euc_reflect::Reflect;
use euc_world::{
    payload_kind_hash, CellId, CellIo, GridDesc, IoBridge, IoPoll, IoTicket, PartitionRole,
    PartitionSettings, PayloadRecord, PayloadRequest, SourcePriority, StreamingSource,
    WorldManifest, WorldPartition, WorldPartitionPlugin, ENTITIES_KIND,
};
use euc_world_cook::{EntityPayloadBuilder, ManifestBuilder};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

/// Ticks the session runs.
const TICKS: u32 = 2_000;
/// A sample is taken every this many ticks.
const SAMPLE_EVERY: u32 = 100;
/// Leaf cells on each side of the generated world.
const SIDE: u32 = 32;
/// Worker threads in the app's job pool.
const WORKERS: usize = 2;
/// IO threads.
const IO_THREADS: usize = 2;
/// What one thread that never flushes can hold back from the totals: under 64 KiB of moved
/// bytes per tag before it flushes, plus the one operation that crosses it, which is under
/// 64 KiB too (a larger block flushes at once). IO threads count only `Streaming` (IO-38).
const LAG_BYTES: i64 = IO_THREADS as i64 * 2 * 64 * 1024;

/// The fixed tags, by name: no test here registers a dynamic one.
const TAGS: [&str; 25] = [
    "Untagged",
    "Kernel",
    "Ecs",
    "Reflect",
    "Platform",
    "Diagnostics",
    "Editor",
    "Tools",
    "World",
    "Streaming",
    "Assets",
    "Renderer",
    "Renderer.Textures",
    "Renderer.Geometry",
    "GpuStaging",
    "Physics",
    "Animation",
    "Audio",
    "Ai",
    "Network",
    "Gameplay",
    "Script",
    "Ui",
    "World.Terrain",
    "World.Nav",
];

#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
struct Prop {
    serial: i32,
    height: f32,
}

impl Component for Prop {}

fn asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 1) | 1)
}

/// A fixed hash of a cell's coordinates, for its prop count.
fn mix(x: u32, y: u32) -> u64 {
    let mut h = (u64::from(x) << 32 | u64::from(y)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    h.wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 32
}

/// The generated world: a manifest and a zstd package of its cells' entity payloads. A cell
/// holds 32 to 2,079 props, so its payload runs from about a kilobyte to past 64 KiB.
fn generated_world() -> (WorldManifest, Vec<u8>) {
    let grid = GridDesc::default();
    let mut manifest = ManifestBuilder::new(grid);
    let mut package = PackageWriter::new(23, 0);
    package.set_zstd_level(3).unwrap();
    let first = grid.cells_per_side(0) / 2 - SIDE / 2;
    for y in first..first + SIDE {
        for x in first..first + SIDE {
            let cell = CellId::new(0, x, y, 0).unwrap();
            let count = 32 + mix(x, y) % 2_048;
            let mut payload = EntityPayloadBuilder::new();
            for i in 0..count {
                let guid = (u64::from(y) << 40) | (u64::from(x) << 20) | (i + 1);
                payload.add_value(
                    guid,
                    Prop::type_info().path,
                    &Prop {
                        serial: i as i32,
                        height: (i % 7) as f32,
                    }
                    .to_value(),
                );
            }
            let bytes = payload.finish().unwrap();
            manifest.add_payload(
                cell,
                PayloadRecord {
                    kind: payload_kind_hash(ENTITIES_KIND),
                    layer: None,
                    asset: asset(cell),
                    level: 0,
                    stored_bytes: bytes.len() as u32,
                    raw_bytes: bytes.len() as u32,
                },
            );
            manifest.include_height(cell, 0.0, 8.0);
            package
                .add(PackageAsset {
                    id: asset(cell),
                    type_name: "euc.world.entities".into(),
                    path: None,
                    locality: cell.to_bits(),
                    levels: vec![bytes],
                })
                .unwrap();
        }
    }
    let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    (manifest, package.finish().unwrap())
}

/// The IO bridge, with each read waited for when it is asked for and handed over at the
/// streamer's next poll, so the cells' timeline is the same in every run.
struct SettledIo {
    bridge: IoBridge,
    ready: Vec<(IoTicket, IoPoll)>,
}

impl CellIo for SettledIo {
    fn request(&mut self, request: &PayloadRequest) -> IoTicket {
        let ticket = self.bridge.request(request);
        loop {
            match self.bridge.poll(ticket) {
                IoPoll::Pending => std::thread::yield_now(),
                done => {
                    self.ready.push((ticket, done));
                    return ticket;
                }
            }
        }
    }

    fn poll(&mut self, ticket: IoTicket) -> IoPoll {
        match self.ready.iter().position(|(t, _)| *t == ticket) {
            Some(at) => self.ready.swap_remove(at).1,
            None => IoPoll::Failed(format!("ticket {} is not outstanding", ticket.0)),
        }
    }

    fn cancel(&mut self, ticket: IoTicket) {
        self.ready.retain(|(t, _)| *t != ticket);
    }
}

/// Has every worker add its counters to the totals: one job per worker, each held until all
/// have started, so no worker runs two of them and every job it ran before has finished.
fn flush_workers(jobs: &JobSystem) {
    let workers = jobs.worker_count();
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    for _ in 0..workers {
        let (started, finished) = (Arc::clone(&started), Arc::clone(&finished));
        jobs.spawn(
            JobDesc {
                name: "mem23.flush",
                priority: TaskPriority::Critical,
                tag: MemTag::Untagged,
            },
            move || {
                started.fetch_add(1, Ordering::AcqRel);
                while started.load(Ordering::Acquire) < workers {
                    std::thread::yield_now();
                }
                flush_thread_counters();
                finished.fetch_add(1, Ordering::AcqRel);
            },
        );
    }
    while finished.load(Ordering::Acquire) < workers {
        std::thread::yield_now();
    }
}

/// Where the source is on `tick`: once round a circle of 1,200 m about the origin, so it
/// crosses about 60 cells and leaves each behind.
fn source_at(tick: u32) -> WorldPos {
    let angle = std::f64::consts::TAU * f64::from(tick) / f64::from(TICKS);
    WorldPos(DVec3::new(
        1_200.0 * angle.cos(),
        0.0,
        1_200.0 * angle.sin(),
    ))
}

/// The tag the tick runs under: `EUC_MEM23_TICK_TAG`, a fixed tag's name, or `World`.
fn tick_tag() -> (String, MemTag) {
    let name = std::env::var("EUC_MEM23_TICK_TAG").unwrap_or_else(|_| "World".to_owned());
    let tag = MemTag::by_name(&name)
        .unwrap_or_else(|| panic!("EUC_MEM23_TICK_TAG: {name:?} is not a tag's name"));
    (name, tag)
}

fn samples_dir() -> std::path::PathBuf {
    std::env::var_os("EUC_MEM23_DIR")
        .map(Into::into)
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into())
}

/// Reads a run's samples: one line a sample, the tick and then each tag's live bytes.
fn read_samples(text: &str) -> Vec<(u32, Vec<i64>)> {
    text.lines()
        .map(|line| {
            let mut fields = line.split_whitespace();
            let tick = fields.next().unwrap().parse().unwrap();
            (tick, fields.map(|f| f.parse().unwrap()).collect())
        })
        .collect()
}

#[test]
#[ignore = "MEM-23's measurement: run once normal and once with --cfg euc_exact_tags"]
fn small_object_tag_error_under_a_streaming_workload() {
    let exact = LARGE_ALLOCATION == 1;
    let (tick_name, tick_tag) = tick_tag();
    let (manifest, package) = generated_world();
    let vfs = Arc::new(Vfs::new());
    let reader = PackageReader::from_bytes("mem23.mpak", package, VerifyMode::Always).unwrap();
    vfs.mount(Box::new(PackageMount::new(reader)), 0);

    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(WORKERS),
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let io = Arc::new(
        Io::new(
            vfs,
            Arc::new(ResidencyManager::new([1 << 40; 7])),
            IoConfig {
                threads: IO_THREADS,
                // No read is ever promoted or overdue on the wall clock.
                promote: Duration::from_secs(3_600),
                max_wait: Duration::from_secs(3_600),
                ..IoConfig::default()
            },
        )
        .with_jobs(Arc::clone(app.shared_jobs())),
    );
    let mut settings = PartitionSettings::defaults(PartitionRole::Client);
    settings.planner.load_radius_m = [-1.0; 16];
    settings.planner.load_radius_m[0] = 400.0;
    settings.planner.lookahead_s = 0.0;
    let partition = Arc::new(Mutex::new(
        WorldPartition::with_settings(manifest, &settings).unwrap(),
    ));
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Prop>();
    let source = world.spawn();
    world
        .insert(
            source,
            StreamingSource::new(source_at(0), SourcePriority::Player),
        )
        .unwrap();
    let world = Arc::new(Mutex::new(world));
    let cell_io: Arc<Mutex<dyn CellIo + Send>> = Arc::new(Mutex::new(SettledIo {
        bridge: IoBridge::new(Arc::clone(&io)),
        ready: Vec::new(),
    }));
    app.add_plugin(&WorldPartitionPlugin::new(
        Arc::clone(&world),
        Arc::clone(&partition),
        cell_io,
    ))
    .unwrap();

    let mut lines = String::with_capacity(64 * 1024);
    let mut live = [0i64; TAGS.len()];
    let tags: Vec<MemTag> = TAGS.iter().map(|n| MemTag::by_name(n).unwrap()).collect();
    let (mut most_active, mut most_resident, mut changes) = (0, 0, 0u32);
    let mut last_live = 0;
    for tick in 1..=TICKS {
        with_tag(tick_tag, || {
            world
                .lock()
                .unwrap()
                .get_mut::<StreamingSource>(source)
                .unwrap()
                .position = source_at(tick);
            app.step_ticks(1);
        });
        let stats = partition.lock().unwrap().stats();
        most_active = most_active.max(stats.live_entities);
        most_resident = most_resident.max(stats.resident);
        changes += u32::from(stats.live_entities != last_live);
        last_live = stats.live_entities;
        if tick % SAMPLE_EVERY == 0 {
            flush_workers(app.jobs());
            flush_thread_counters();
            // Nothing allocates between the flush and the reads.
            for (slot, tag) in live.iter_mut().zip(&tags) {
                *slot = tag_stats(*tag).live_bytes;
            }
            lines.push_str(&tick.to_string());
            for bytes in live {
                lines.push(' ');
                lines.push_str(&bytes.to_string());
            }
            lines.push('\n');
        }
    }
    let stats = partition.lock().unwrap().stats();
    println!(
        "mem23 {} (tick under {tick_name}): {TICKS} ticks, {most_resident} cells resident at most, {most_active} live props at most, \
         {} now, the live count changed on {changes} ticks",
        if exact { "exact" } else { "normal" },
        stats.live_entities,
    );
    assert!(most_active > 0, "the world streamed nothing");

    let dir = samples_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let (normal_file, exact_file) = (
        format!("mem23-normal-{tick_name}.txt"),
        format!("mem23-exact-{tick_name}.txt"),
    );
    let (mine, other) = if exact {
        (exact_file, normal_file)
    } else {
        (normal_file, exact_file)
    };
    std::fs::write(dir.join(&mine), &lines).unwrap();
    println!("mem23: wrote {}", dir.join(&mine).display());
    let Ok(other) = std::fs::read_to_string(dir.join(&other)) else {
        println!("mem23: run the other build too for the figure");
        return;
    };
    let (normal, exact_samples) = if exact {
        (read_samples(&other), read_samples(&lines))
    } else {
        (read_samples(&lines), read_samples(&other))
    };
    assert_eq!(normal.len(), exact_samples.len(), "the runs sampled alike");
    let mut worst = 0.0f64;
    let mut sum = 0.0f64;
    for ((tick, n), (tick_e, e)) in normal.iter().zip(&exact_samples) {
        assert_eq!(tick, tick_e);
        let (total_n, total_e) = (n.iter().sum::<i64>(), e.iter().sum::<i64>());
        // The only assertion: both runs hold the same bytes, within what the IO threads'
        // unflushed counters can hold back.
        assert!(
            (total_n - total_e).abs() <= LAG_BYTES,
            "tick {tick}: the all-tag totals differ, normal {total_n} and exact {total_e}"
        );
        let error: i64 = n.iter().zip(e).map(|(a, b)| (a - b).abs()).sum();
        let share = error as f64 / total_e as f64;
        worst = worst.max(share);
        sum += share;
        let moved: Vec<String> = TAGS
            .iter()
            .zip(n.iter().zip(e))
            .filter(|(_, (a, b))| a != b)
            .map(|(name, (a, b))| format!("{name} {:+}", a - b))
            .collect();
        println!(
            "mem23 tick {tick}: live {total_e} B exact, {total_n} B normal; error {error} B = {:.2}% [{}]",
            share * 100.0,
            moved.join(", ")
        );
    }
    println!(
        "mem23 figure (tick under {tick_name}): sum over tags of |normal - exact| / total live: \
         {:.2}% at worst ({:.2}% of live bytes on the wrong tag), {:.2}% mean (of a growing series), over {} samples",
        worst * 100.0,
        worst * 50.0,
        sum * 100.0 / normal.len() as f64,
        normal.len()
    );
}
