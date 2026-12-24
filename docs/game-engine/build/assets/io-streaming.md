# IO and streaming build spec (`euc_io`)

| | |
|---|---|
| Module spec | [assets/io-streaming.md](../../modules/assets/io-streaming.md) |
| Crates | `euc_io` (L1) |
| Level now | v1 |
| Next level | v1 complete (M1), distance streaming and native backends (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `lib.rs` (728 lines), `package.rs` (1,083), `residency.rs`, `sched.rs`, `settings.rs`; 21 tests.
  `signing.rs`: `sign_package`, `PackageSigner`, `VerifyingKey` and `Vfs::mount_package_verified`
  (IO-03, done).
- `Io`: worker-thread reads, five priorities, deadlines, aging, critical reserve, cancellation.
  `.mpak` v2 with xxh3 block hashes and a blake3 Merkle root over the stored blocks. `Vfs` mount stack. `ResidencyManager`
  with per-category budgets and pressure.
- IO-05 (done): `.mpak` v2 compresses blocks with zstd through the new L0 crate `euc_compress`
  (libzstd 1.5.7, BSD-3-Clause), with a raw fallback, per-type dictionaries and decoding on kernel
  jobs when a job system is supplied (`read_level_on`, `PackageMount::with_jobs`); v1 still
  mounts. The cook writes at `io.zstd_level` (default 9).
- IO-12 (done): IO threads only read and check hashes. A compressed package read hands its
  stored blocks (`StoredRead::Blocks`) to a decode stage on kernel jobs at the spec's priorities
  (`Io::with_jobs`, `Content::open_with_jobs`, the client's `kernel.workers` pool), and
  `io.max_in_flight_mb` admits a read only when its stored and decoded sizes from the TOC fit.
- IO-07 (done): package files are read through `euc_platform::ReadQueue`, on io_uring on
  Linux or positional reads elsewhere, chosen by `io.backend` (`auto` falls back with a log line
  where io_uring is refused); an IO thread submits all of a read's blocks at once.
- **Missing:** dictionary training, LZ4, GPU decompression and DirectStorage (licence open),
  the IOCP backend (IO-18), patch and DLC packages, drawing the overlay, mesh LODs cooked into
  levels (IO-26) and the client streaming textures by distance (IO-27).
  Settings: 26 keys, 22 live (`io.gpu_decompress`, `io.residency_tick_ms`, `io.simulate_device`
  and `io.overlay` are unread).
- IO-06 (done): `streaming.rs` has `LevelStreamer`, which streams the finer levels of
  multi-level assets in and out by distance, screen size, lookahead and the renderer's level
  reports within each category's budget; residency scores by distance and keeps a floor. The
  cook splits textures with mips above `cook.stream_tail_px` into a mip-tail level and one level
  a larger mip (`MTXL`), and `Content::streamed_texture` reads only the tail.
- IO-02 (done): adjacent byte ranges within `io.coalesce_gap_kb` share one device read, and
  prefetch reads are held to `io.prefetch_bandwidth_pct` beside more urgent reads.
- IO-04 (done): read-only `io_stats`, `io_residency`, `io_misses`, `io_mounts` and `io_overlay`
  tools in `euc_io` behind `tools`, registered by `euc_engine_mcp`, and `IoOverlay`, the overlay's streaming page as data. `io.overlay` is
  session scope, so like `io.simulate_device` it cannot be live.
- IO-01 (done): `sim.rs` has the `ReadBackend` seam (`Io::with_backend`), `SimulatedDevice` with
  the five `io.simulate_device` presets and `SimulatedBackend` on a logical `SimClock`.
  `io.simulate_device` is session scope, which the settings check never lets be live, so it stays
  without `live: true` though presets are read by value.

## Work packages

### IO-01 Device simulator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** A simulated device with latency, throughput and queue depth makes scheduler and streaming
tests deterministic without real disks.

**API.** `pub struct SimulatedDevice { pub latency_us: u32, pub mb_per_s: u32, pub queue_depth: u32 }`
and `Io::with_backend(Box<dyn ReadBackend>)`, where `ReadBackend` is the existing internal seam made
public (or new if there is none).

**Tests.** `simulated_device_throughput_matches_model` (logical clock, not wall time).

**Settings.** `io.simulate_device` live.

**Done when.** `cargo test -p euc_io`; `cargo run -p xtask -- ci`.

**Review.** Simulator runs on a logical clock; tests never sleep.

**Done.** Marked done on Ollie's instruction of 2026-10-30 ("If io-12 need io-05, do it."), in the
order IO-01, IO-02, IO-05, IO-12, after the done-readiness audit (`reviews/io-chain-done-audit.md`
on the project mount) and the review of the PR that marked them
(`reviews/io-chain-pr262-review.md`). This accepts the disclosed deviation that `io.simulate_device`
stays without `live: true`, since the settings check never lets a session setting be live.

### IO-02 Read coalescing and prefetch bandwidth limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | IO-01 | done |

**Goal.** Adjacent reads within `io.coalesce_gap_kb` merge into one device read, and prefetch reads
never take more than `io.prefetch_bandwidth_pct` of measured throughput.

**Tests.** `adjacent_reads_coalesce`, `gap_over_limit_does_not_coalesce`,
`prefetch_capped_under_contention` (on IO-01's simulator); the existing scheduler property tests pass.

**Settings.** Both keys live.

**Done when.** `cargo test -p euc_io`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Coalescing never delays a `Critical` read past its deadline.

**Test fix (2026-10-30).** `prefetch_capped_under_contention` used to sleep 2 ms per read in a test
backend and check a share that depended on thread timing, which broke rule 11. It now runs on
`Gated`, a test backend that holds each visible read in flight until the test releases it, and
waits only on reads starting, with aging off (`max_wait` of a day, so no prefetch read is
promoted past the cap). With 64 KiB reads and a 25% cap, it checks that exactly
`done / 3 + 1` prefetch reads have started beside the stream after `done` visible reads, and none
more until the next one finishes. It is not IO-01's simulator: `SimulatedBackend` charges a
logical clock but returns each read at once, so the scheduler never sees it hold a read.

**Done.** Marked done on Ollie's instruction of 2026-10-30 ("If io-12 need io-05, do it."), in the
order IO-01, IO-02, IO-05, IO-12, after the done-readiness audit (`reviews/io-chain-done-audit.md`
on the project mount) and the review of the PR that marked them
(`reviews/io-chain-pr262-review.md`).

### IO-03 Package signing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A `.mpak`'s Merkle root is signed with ed25519 at cook time and checked at mount, so a
tampered package refuses to mount.

**Read first.** `package.rs` header and root; `euc_package`'s manifest signing (reuse its key
handling, do not duplicate it).

**API.** `pub fn sign_package(path: &Path, key: &SigningKeyRef) -> Result<(), IoError>` and
`Vfs::mount_package_verified(path, &VerifyingKey)`.

**Tests.** `signed_package_mounts`, `tampered_block_refuses_mount`, `wrong_key_refuses_mount`. Test
keys are generated in the test, never committed.

**Done when.** `cargo test -p euc_io -p euc_package`; `cargo run -p xtask -- ci`.

**Review.** No secret material in the repository.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B7; record `reviews/done-sweep/IO-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### IO-04 IO agent surface and overlay data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | IO-02 | done |

**Goal.** Agents read queue state, residency by category and recent misses (`io.*` tools), and
diagnostics' overlay (DIAG-06) has an IO page model.

**Tests.** Contract tests per tool; `overlay_model_lists_categories`.

**Settings.** `io.overlay` live.

**Done when.** `cargo test -p euc_io -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Read-only tools only.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch16-ruling-a.md` A4, with one deviation accepted: `io.overlay` is a session setting, which the settings check never lets be live (as for IO-01); IO-13 filed; record `reviews/done-sweep/IO-04.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the code was read at cd2c9ecc, and none of its files changed by 459fcad3). Every dependency is `done`.

### IO-05 Block compression

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | IO-02 | done |

**Goal.** `.mpak` blocks compress with zstd (format v2), decoding in parallel on kernel jobs.

**Steps.** Licence decided (BSD-3-Clause, `euc_compress`; decision record
`reviews/io05-zstd-decision.md`). Add `euc_compress`, then add the format version, compress per
block, keep v1 readable.

**Tests.** `v1_and_v2_both_mount`, `compressed_round_trip`, decode throughput budget row.

**Done when.** `cargo test -p euc_io -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Hostile compressed blocks are bounded (decompressed size in the TOC is checked first).

**Done.** Marked done on Ollie's instruction of 2026-10-30 ("If io-12 need io-05, do it."), in the
order IO-01, IO-02, IO-05, IO-12, after the done-readiness audit (`reviews/io-chain-done-audit.md`
on the project mount) and the review of the PR that marked them
(`reviews/io-chain-pr262-review.md`).

### IO-06 Mip and LOD streaming by distance

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | IO-02, APIPE-01, REND-04 | done |

**Goal.** Assets stored in several package levels stream their finer levels in and out by
distance, screen size and the renderer's feedback, and the cook stores large textures that way.
Level 0 (a texture's mip tail, a mesh's coarsest LOD) stays resident while the asset is held;
each larger mip or finer LOD comes in when the asset needs it and goes when it no longer does
or a nearer asset needs the room. `Content` stops reading whole assets for streamed textures:
it reads the mip tail and hands the rest to the streamer. Expanded from the outline against
`main` at `abbbbfe`.

**Read first.** Module spec: Residency (the score formula), What to build items 12 and 13,
Task slicing steps 8 and 11, Evolution path v2, the Known trap on partial levels. `euc_io`:
`residency.rs`, `sched.rs` (`finish` admits a level to residency), `lib.rs` (`MountSource`,
`Vfs`), `package.rs` (levels, coarse first, already in the format). `euc_asset_format`:
`texture.rs` (`MTEX`). `euc_asset_pipeline`: `cook.rs` (`write_release` writes every artifact as
one level), `content.rs` (`fetch_asset` reads level 0). `euc_geometry::select_lod` for the LOD
pick by projected error.

**Change.**
- `euc_asset_format`: `texture_stream.rs`. A texture with mips above the tail splits into
  package levels: level 0 is the mip tail, an ordinary `MTEX` record of every mip whose larger
  side is at most the tail size; each finer level is an `MTXL` record (`TextureMipLevel`: mip
  index, size, bytes) of one larger mip, next coarser first. `split_texture_levels`,
  `CookedTexture::from_stream_levels` (any run of levels from 0 assembles into a texture whose
  top mip is the finest level given, with every size and the chain checked),
  `stream_level_sides`. A texture inside the tail stays one level of its own `MTEX` bytes.
- `euc_asset_pipeline`: `cook.stream_tail_px` (default 128, 0 turns splitting off) in
  `PipelineSettings`; `write_release` splits texture artifacts, and hashes the tail into the
  build id only when something split, so packages without large textures keep their bytes and
  ids. `Content::cooked_texture` and `Content::texture` read every level of a split texture at
  once and assemble it; `Content::streamed_texture` reads level 0 only and returns a
  `StreamedTexture` (id, tail, each level's size) whose `asset` is a streamer's input.
- `euc_io`: `MountSource::asset_levels` and `Vfs::asset_levels` (each level's decoded size,
  from the package's tables or a memory mount), `PackageReader::levels`. `streaming.rs`:
  `LevelStreamer` with `StreamedAsset`, `StreamSource`, `StreamView`, `LevelEvent`,
  `StreamSettings` and `texel_sizes`. `ResidencyManager` gets the spec's distance term
  (`set_distance`, `distance_need`), a per-asset floor (`set_floor`), `remove_level` and
  `take_evictions_of`.
- Settings: `io.stream_detail_pct`, `io.stream_hysteresis_pct`, `io.stream_lookahead_ms`,
  `io.stream_feedback_frames`, `io.stream_max_requests` (live, read into
  `IoSettings::stream`); `cook.stream_tail_px` (live).
- No new crate, dependency or layer edge; the `.mpak` format is unchanged (it already stores
  levels).

**API.**

```rust
// euc_io::streaming
pub struct StreamedAsset { pub id: AssetId, pub category: StreamCategory, pub center: [f64; 3],
                           pub radius: f32, pub detail_m: Vec<f32> }   // one per level, coarse first
pub struct StreamSource { pub position: [f64; 3], pub velocity: [f32; 3] }
pub struct StreamView { pub height_px: f32, pub proj_y: f32 }   // proj_y = 1 / tan(fov_y / 2)
pub enum LevelEvent { Ready { id, level, bytes }, Dropped { id, level }, Failed { id, level, error } }
impl LevelStreamer {
    pub fn new(settings: StreamSettings) -> Self;
    pub fn add(&mut self, io: &Io, asset: StreamedAsset) -> Result<(), IoError>;
    pub fn remove(&mut self, io: &Io, id: AssetId) -> bool;
    pub fn set_sources(&mut self, sources: &[StreamSource]);
    pub fn set_view(&mut self, view: StreamView);
    pub fn move_asset(&mut self, id: AssetId, center: [f64; 3]);
    pub fn report_feedback(&mut self, id: AssetId, level: u8);
    pub fn tick(&mut self, io: &Io) -> usize;
    pub fn drain_events(&mut self) -> Vec<LevelEvent>;
    pub fn level_state(&self, id: AssetId) -> Option<LevelState>;
    pub fn stats(&self) -> StreamerStats;
}
pub fn levels_for(detail_m: &[f32], pixels_per_metre: f32, threshold_px: f32) -> u8;
// euc_asset_format
pub fn split_texture_levels(texture: &CookedTexture, tail_px: u32) -> Vec<Vec<u8>>;
impl CookedTexture { pub fn from_stream_levels<B: AsRef<[u8]>>(levels: &[B]) -> Result<Self, FormatError>; }
// euc_asset_pipeline
impl Content { pub fn streamed_texture(&self, path: &str) -> Result<StreamedTexture, AssetError>; }
```

**Decisions made here** (the calls were delegated to the implementer, 2026-12-11).
- **Level detail is one number a level.** A level's detail is the world size of one unit of it
  in metres: a texel's width for a texture, the geometric error for a mesh LOD. An asset needs
  the coarsest level whose detail covers at most `io.stream_detail_pct` of a pixel at its
  distance, the same rule as `euc_geometry::select_lod`, so textures and meshes share one
  streamer.
- **Feedback is a level, not coverage.** The renderer reports the finest level a draw wanted
  (`report_feedback`); it holds for `io.stream_feedback_frames` ticks and loads at `Visible`.
  Distance alone loads at `Near`, lookahead alone at `Prefetch`.
- **Levels hand over in order.** A consumer always holds levels `0..n`; a level read before its
  coarser neighbour waits. A failed level stops the asset there until it is added again.
- **Budget room before eviction.** The streamer asks for a level only when its category has
  room (budget minus use minus reads in flight); otherwise the farthest asset in the category
  that is farther than the asker gives up its finest level, and failing that the level waits.
  Level 0 always loads; the residency floor keeps it through budget enforcement and memory
  pressure.
- **Mip tail 128 px.** Mips with larger side at most 128 stay together in level 0 (a 128 x 128
  BC7 tail is under 22 KiB), so a far texture costs one small read and a near one at most one
  read a level.
- **Mesh LOD levels are split out (IO-26).** No cooked mesh has LODs today: the cook writes
  one mesh a sub-asset and nothing generates LODs. The streamer takes any multi-level asset, and
  IO-26 cooks mesh LODs into levels. Wiring the streamer into the client and renderer (texture
  uploads from assembled levels, feedback from a draw) is IO-27.

**Tests.** `euc_io/tests/streaming.rs`: `levels_follow_screen_size`,
`levels_stream_in_coarse_first_and_out_by_distance`, `hysteresis_keeps_a_level_at_its_edge`,
`renderer_feedback_holds_levels_for_its_frames`, `lookahead_prefetches_where_the_source_is_heading`,
`a_full_budget_takes_the_farthest_assets_finest_levels`, `memory_pressure_keeps_every_tail`,
`farther_assets_score_lower_in_residency`, `a_failed_level_stops_its_asset_there`,
`an_asset_must_match_its_stored_levels`, `reads_in_flight_are_capped_most_urgent_first`;
`residency::tests::floors_distance_and_levels_steer_eviction`; the settings test; in
`euc_asset_format`, `a_split_texture_assembles_at_every_level`,
`a_texture_inside_the_tail_is_one_level_of_its_own_bytes`, `broken_level_runs_are_refused`; in
the cook, `large_textures_cook_into_mip_levels_that_stream` (cook, read whole, read the tail,
stream the full mip in and out through `Content`'s IO service, and tail 0).

**Done when.** `cargo test -p euc_io -p euc_asset_format -p euc_asset_pipeline`;
`cargo run -p xtask -- ci`.

**Review.** The residency invariant (use never passes a budget by more than one in-flight level)
holds for the streamer's own reads; a floor never lets a category be emptied of level 0s by a
hostile budget; `from_stream_levels` refuses every malformed run before it allocates past the
cook's pixel limit.

**Built.** As above. The streamer runs on one owner's thread, takes `&Io` each tick and
never blocks: reads that finish at once (an inline service, a memory mount) hand over the same
tick. Every ordering in it is by `BTreeMap` key, priority, distance bits and id, so a tick is
the same on any run. A tick re-scores residency (`set_distance`) for every streamed asset, which
is linear in assets; the spec's `bench_residency_1m` row is not measured here.

Still open:
- Carried to IO-26: mesh LODs cooked into package levels.
- Carried to IO-27: the client and renderer use the streamer (upload a texture from its
  assembled levels, report the level a draw sampled, remove assets with their cells).
- Not built: screen coverage in the residency score (the spec's `w_s` term) beyond the
  renderer's level reports; streamer rows in `io_residency`, the overlay and an `io.stream`
  tool; the spec's 300 km/h soak, which needs IO-27 and a world.

**Spec.** Task slicing steps 8 and 11; [Evolution path](../../modules/assets/io-streaming.md#evolution-path) v2.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 13: MARK; its module-spec paragraph, lost in #1020's merge, restored; built in #997 (`1cb98a878`), reviewed in this ruling (no PR review file), its three review points met (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### IO-07 Native backends

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | IO-01 | done |

**Goal.** Package reads go through a platform read queue with batched submission and
completion polling, on io_uring on Linux and on positional reads (`pread`) everywhere else, with
a parity test that the two give the same bytes, the same completions and the same errors. A
game chooses the backend with `io.backend` (`auto`, `portable`, `native`); `auto` uses io_uring
when the kernel allows it and falls back to the portable path with one log line when a seccomp
filter, `kernel.io_uring_disabled` or an old kernel refuses it. IOCP is split out to IO-18: it
type-checks here but cannot run, and a completion port needs a design of its own (below).

**Read first.** Module spec: What to build item 1 (backend adapters), "Threading", the API
sketch's `ReadBackend`, Testing (the backend parity row), Task slicing step 9 and the Known
traps. Platform module spec: "File system primitives", the `PlatformFs` sketch (`submit_reads`,
`poll_completions`, `ReadOp`, `Completion`), the IO row of Testing and the `bench_io_submit` and
`bench_io_poll` budget rows. `euc_io`: `package.rs` (`Source::File`, `bytes_at`, `stored_read`),
`sim.rs` (`ReadBackend`), `settings.rs`; `euc_asset_pipeline/src/content.rs` (`Content::open_with`).
`euc_platform`: `storage.rs`, `crash.rs` (`guard_current_thread`, PLAT-20). AGENTS.md on
async runtimes and DirectStorage (IO-08's).

**Change.**
- `euc_platform`: new `src/reads.rs` (the queue, its portable backend, the choice) and
  `src/reads_uring.rs` (Linux x86_64 and aarch64: io_uring over raw `libc` syscalls); a
  `tests/read_queue.rs` parity test. No new dependency: `libc` is already the crate's Unix
  dependency.
- `euc_io`: new `src/file_reads.rs` (`FileReads`, a pool of read queues, one checked out per
  reading thread); `PackageReader`'s file source reads through it, and a read of several stored
  blocks submits them as one batch; `PackageReader::open_with` and `PackageMount::open_with`
  take the pool; `IoSettings::backend` and `IoSettings::file_reads`. `tests/native_reads.rs`
  (the package parity test and the bench).
- `euc_asset_pipeline/src/content.rs`: `Content::open_with` mounts a package file with the
  settings' pool.
- `io-streaming.settings.ron`: `io.backend`, live.
- No new crate, no new layer edge (`euc_io` already depends on `euc_platform`).

**API.**

```rust
// euc_platform::reads
pub enum ReadBackendChoice { Auto, Portable, Native }      // parse("auto" | "portable" | "native")
pub enum ReadBackendKind { Portable, IoUring }
pub struct ReadOp { pub file: Arc<std::fs::File>, pub offset: u64, pub len: u32, pub buf: Vec<u8>, pub user: u64 }
pub struct ReadCompletion { pub user: u64, pub buf: Vec<u8>, pub result: Result<u32, ReadError> }
pub enum ReadError { Cancelled, Os(i32), Other(std::io::ErrorKind) }
pub struct ReadQueue { .. }                                 // Send, not Sync: one owner
impl ReadQueue {
    pub fn new(choice: ReadBackendChoice, depth: u32) -> Result<Self, PlatformError>;
    pub fn native_available() -> Result<(), String>;        // why not, for the log line
    pub fn kind(&self) -> ReadBackendKind;
    pub fn submit_reads(&mut self, ops: impl IntoIterator<Item = ReadOp>);
    pub fn poll_completions(&mut self, out: &mut Vec<ReadCompletion>) -> usize;
    pub fn wait_completions(&mut self, out: &mut Vec<ReadCompletion>, min: usize) -> usize;
    pub fn cancel(&mut self, user: u64) -> bool;            // only reads not yet on the device
    pub fn pending(&self) -> usize;
}

// euc_io
pub struct FileReads { .. }
impl FileReads {
    pub fn shared(choice: ReadBackendChoice) -> Result<Arc<FileReads>, IoError>;
    pub fn kind(&self) -> ReadBackendKind;
    pub fn read_ranges(&self, file: &Arc<File>, ranges: &[(u64, u64)]) -> std::io::Result<Vec<Vec<u8>>>;
}
impl PackageReader { pub fn open_with(path: &Path, verify: VerifyMode, reads: Arc<FileReads>) -> Result<Self, IoError>; }
impl PackageMount  { pub fn open_with(path: &Path, verify: VerifyMode, reads: Arc<FileReads>) -> Result<Self, IoError>; }
impl IoSettings    { pub backend: ReadBackendChoice; pub fn file_reads(&self) -> Result<Arc<FileReads>, IoError>; }
```

**Steps.**
1. The queue's contract, the same on every backend: a read fills `buf` (resized to `len`, then
   cut to what was read) from `offset`; a short read on the device is continued until `len`
   bytes or end of file, so `Ok(n)` with `n < len` means the file ended. Errors are the OS
   error number (`Os`), so `EISDIR` on a directory and `EBADF` on a file opened for writing are
   the same from `pread` and from io_uring. At most `depth` reads are on the device; the rest
   wait in submission order. `cancel` completes a waiting read with `Cancelled`; a read on the
   device finishes. Dropping the queue waits for the reads on the device, so the kernel never
   writes into a freed buffer.
2. Portable: positional reads (`FileExt::read_at` on Unix, `seek_read` on Windows) run in
   `poll_completions` and `wait_completions` on the caller's thread, in submission order. No
   thread is started.
3. io_uring: `io_uring_setup` with `depth` entries, the three rings mapped, `IORING_OP_READV`
   (every io_uring kernel has it, unlike `IORING_OP_READ`), one iovec per slot, `user_data` the
   slot. `new` submits a `NOP` and waits for it, so a filter that allows setup but not enter is
   found at start-up. No `SQPOLL`, so no kernel thread polls and none of ours is started.
4. `Auto`: io_uring if `native_available`, else portable, with one `eprintln!` line naming the
   reason (the crate has no logger; the line is printed once per process by `euc_io`).
   `Native` where io_uring is refused (or on Windows and macOS until IO-18 and later) is an
   error, so a test or a benchmark that asks for it never measures the fallback by mistake.
5. `euc_io`: `FileReads` keeps idle queues; a reading thread takes one, submits all its
   ranges, waits for them, and puts it back, so the IO threads never share a ring and need no
   lock while reading. A short read of a package range is `UnexpectedEof`, as `read_exact` was.
   `PackageReader`'s file source drops its `Mutex<File>`: reads no longer serialise on the
   file's seek position, and `stored_read` submits every block of a read at once.
   `PackageReader::open` keeps the portable path (tools, signing and package checks);
   `Content` uses `io.backend`.

**Tests.**
- `euc_platform/tests/read_queue.rs`: `portable_reads_match_the_file` (whole, middle, a read
  past the end that is short, one that starts past the end and is empty, zero length);
  `io_uring_matches_portable` (the same batches through both, more reads than the depth, mixed
  files, `EISDIR` and `EBADF`: identical completions by `user`, bytes and results);
  `cancel_completes_waiting_reads_on_every_backend`; `dropping_a_queue_with_reads_on_the_device_is_safe`;
  `native_is_an_error_where_it_is_refused` (Windows and macOS; on Linux when io_uring is
  refused). Where io_uring is refused, the io_uring tests print `skipped: io_uring is not
  available here (<reason>)` and pass; the portable half always runs.
- `euc_io/tests/native_reads.rs`: `every_backend_reads_a_package_the_same` (a raw and a
  compressed package, every level and a spread of ranges, through `Content`-like mounts on
  `portable` and `native`, byte-identical; the native half skipped as above);
  `io_backend_setting_is_read`; `a_truncated_package_file_errors_on_every_backend`;
  `bench_package_reads` (takes `euc_verify_harness::bench::exclusive()`, prints MiB/s for each
  backend on a streaming-like workload: 4 threads reading random 256 KiB ranges of a 64 MiB raw
  package from the page cache; no threshold).

**Settings.** `io.backend` (Enum `auto`, `portable`, `native`; default `auto`; scope Game;
live).

**Done when.** `cargo test -p euc_platform -p euc_io -p euc_asset_pipeline`;
`cargo check -p euc_platform --target x86_64-pc-windows-gnu --no-default-features`;
`cargo run -p xtask -- ci`.

**Review.** Every `unsafe` block has a `// SAFETY:` comment; the kernel never holds a pointer
into a buffer the queue has given back or dropped (drop waits); the ring's head and tail use
acquire and release as the io_uring ABI says. No async runtime, no new dependency, no thread
started by the queue. The request model and `ReadBackend` are unchanged; consumers never see
which backend ran.

**Built (review).** As above. Provisional on: nothing (IO-01 is done).
Choices made here:
- **The OS calls live in platform, the pool in `euc_io`.** The module specs put io_uring and
  IOCP in `euc_platform` (PLAT-D8) and the adapter in `euc_io`; platform had no `submit_reads`,
  so this WP built the read queue there (`ReadQueue`) rather than an io-streaming-private ring.
- **Raw `libc` syscalls, not the `io-uring` crate.** `libc` is already the crate's Unix
  dependency, the backend uses one opcode, and the ring protocol is about 300 lines with every
  `unsafe` block commented; a new crate would add a dependency to every game for that.
  `IORING_OP_READV` rather than `READ`, so kernels from 5.1 work; no `SQPOLL`, so no thread
  polls and none is started (nothing here needs `guard_current_thread`).
- **Owned `Vec` buffers, not pinned page-aligned ones.** The queue owns each buffer until its
  read completes and drop waits for the device, which keeps the API safe. Direct (unbuffered)
  IO and registered buffers, which need aligned pools, are left for when a cold-read bench on
  reference hardware asks for them.
- **One queue per reading thread, from a pool**, instead of one ring shared by all IO threads:
  no completion routing and no lock while the device works.
- **Cancellation covers reads not yet on the device.** `IORING_OP_ASYNC_CANCEL` of a buffered
  file read rarely wins the race, and the portable backend cannot cancel a `pread` in progress,
  so the contract both keep is: waiting reads complete `Cancelled`, reads on the device finish.
  `euc_io` cancels whole requests above this layer, as before.
- **`native` is strict.** Where io_uring is refused it is an error, so a test or bench that asks
  for it never measures the fallback by mistake; `auto` (the default) falls back with one
  stderr line naming the reason. `PackageReader::open` (tools, signing, package checks) stays
  portable; `Content` follows the setting.
- **IOCP is IO-18.** It would type-check here (`x86_64-pc-windows-gnu`) but cannot run, and a
  file handle binds to one completion port only, which needs a design of its own. On Windows
  and macOS `auto` is portable (positional reads), which already drops the shared file lock.

Checks: in this container (kernel 6.18) io_uring ran, so both halves of every parity test ran;
`cargo check -p euc_platform --target x86_64-pc-windows-gnu --no-default-features` and the
wasm32 check of `euc_io` pass. Miri did not run on this code: io_uring syscalls and file reads
cannot run under it, and the tests that use them are `cfg(not(miri))`. Bench
(`bench_package_reads`, 4 cores, page cache warm, 1,024 reads of 256 KiB from a 64 MiB raw
package, best of three): before this WP (`Mutex<File>` and seek) 1,136 MiB/s on 1 IO thread and
1,160 MiB/s on 4; after, on 1 thread portable 1,181 to 1,220 and io_uring 1,044 to 1,204; on 4
threads portable 1,237 to 2,057 and io_uring 1,494 to 2,072 over four runs. The gain at 4
threads is the lock that is gone; from the page cache io_uring completes reads inline and is not
clearly faster on this machine.

Still open:
- Person check (delegated, Decision Maker, 2026-12-02): Carried to VER-20 (reviews/done-sweep/batch34-ruling.md P2). The parity test and `bench_package_reads` on reference hardware with a cold
  cache (the spec's gate "throughput bench on reference hardware"), to confirm `auto` should
  prefer io_uring; if it does not win there, `auto` may better default to portable.
- Person check (delegated, Decision Maker, 2026-12-02): the `unsafe` in `reads_uring.rs`: approved, reviews/done-sweep/retro-b34-prs.md §5. The `unsafe` in `reads_uring.rs` (module spec "Human review required": all
  `unsafe` and backend changes).
- Direct IO with aligned buffer pools and registered buffers; loose `DirMount` reads still use
  `std::fs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 6, with `reviews/done-sweep/retro-b34-prs.md` §5; the `unsafe` approved (Q4); the Windows `cargo check` passes (`extra-b34.log` L402); carry: the reference-hardware parity and bench to VER-20 (P2); filing: IO-19 (F2); record `reviews/done-sweep/IO-07.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### IO-08 GPU decompression and DirectStorage

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | IO-05, IO-07 | blocked: decision (DirectStorage SDK licence) |

**Scope.** GPU decompression with an RHI upload sink; DirectStorage as an optional Windows backend,
portable path the default (AGENTS.md "Licences").

**Spec.** Task slicing step 10.

### IO-09 Patch and DLC packages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | IO-03 | todo |

**Scope.** Overlay mounts for patches and DLC, delta packages, entitlements check at mount.

**Spec.** [Evolution path](../../modules/assets/io-streaming.md#evolution-path).

### IO-10 v3 trace-driven prefetch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | IO-06 | todo |

**Scope.** Prefetch tables built offline from recorded traces, read-only mod mounts, per-title layout
optimisation in the cook.

**Spec.** [Evolution path](../../modules/assets/io-streaming.md#evolution-path) v3.

### IO-11 Move the `io_*` agent surface into `euc_io`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `io_*` tools live in `euc_engine_mcp/src/io.rs` today. Move them into `euc_io`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_io --features tools`; `cargo test -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-a.md` A9, with the Done when line added; record `reviews/done-sweep/IO-11.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### IO-12 Decode stage for game reads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | L | IO-05 | done |

**Goal.** IO threads only read and check hashes. A compressed package read through `Io` hands its
stored blocks to a decode stage on kernel jobs, at the priority the module spec maps from the
request's, and `io.max_in_flight_mb` counts each stage's bytes and admits a read only when its
sizes from the TOC fit. Today `Content` builds `Io` with no job system, so every game read decodes
on the IO thread that read it, and `PackageMount::with_jobs` runs `read_level_on`, whose jobs read
the file as well as decode while the IO thread waits in `JobSystem::scope`.

**Read first.** Module spec: Implementation status (the IO-05 paragraph), What to build items 2,
5 and 6, Request lifecycle steps 2 to 4, Threading (the priority mapping), the
`io.max_in_flight_mb` row, Module rules. Runtime-kernel spec items 4 and 16 (`TaskPriority`,
`JobMode`). `reviews/io05-pr182-review.md` (item 3, ruling 2, the early-stop note). `src/lib.rs`
(`MountSource`, `PackageMount`, `Vfs`); `src/package.rs` (`read_level`, `read_level_on`,
`read_range`, `stored_block`, `read_block_into`, `SubEntry`, `BlockEntry`); `src/sched.rs` (`Io`,
`io_thread`, `finish`, `merged_source`, `IoStats`, `IoConfig`); `src/sim.rs` (`ReadBackend`,
`VfsBackend`, `SimulatedBackend`); `tests/compression.rs` (`bench_zstd_parallel`); `euc_kernel`
`JobSystem` (`spawn`, `scope`, `worker_count`, `mode`, `ProfilerHooks`);
`euc_asset_pipeline/src/content.rs`; `euc_client/src/client.rs` (where `Content` opens).

**Change.**
- `src/lib.rs`: `StoredRead`, `StoredBlocks`; `MountSource::read_stored` and `stored_sizes` with
  defaults; `PackageMount` implements both and holds its reader in an `Arc`;
  `Vfs::read_stored`, `Vfs::stored_sizes`.
- `src/package.rs`: reading a level's or range's stored blocks with their hash checks and no
  decode; decoding a `StoredBlocks` into one buffer inline or with `scope`, stopping the other
  blocks after a failure (`AtomicBool`); `read_level_on` reuses it.
- `src/sim.rs`: `ReadBackend::read_stored` with a default; `VfsBackend` and `SimulatedBackend`
  pass it through.
- `src/sched.rs`: `Io::with_jobs`; the decode stage; admission and both counters; cancel and
  shutdown in the stage; the new `IoStats` fields. The `io_stats` tool output gains them
  (additive).
- `euc_asset_pipeline/src/content.rs`: `Content::open_with_jobs`. `euc_client/src/client.rs`: one
  `Arc<JobSystem>`, passed to `Content::open_with_jobs` and kept as `Client::jobs`.
- `euc_kernel`: `JobSystem::drop` run on one of its own workers joins none of them (recheck S3). (Added by
  `reviews/io12-pr241-review.md`, recheck R2.)
- `tests/compression.rs`: `bench_zstd_parallel` through `Io`; the tests below.

**API.**

```rust
// euc_io
/// A mount's answer before decoding.
pub enum StoredRead {
    /// Final bytes: a loose file, a memory mount, or package blocks that are all raw.
    Ready(Vec<u8>),
    /// Package blocks, hash-checked and not yet decoded.
    Blocks(StoredBlocks),
}

/// Stored blocks and what decoding them needs, with the part of the decoded bytes the request
/// asked for. Owned and `'static`, so a job can take it. For a package held in memory the blocks
/// are borrowed from it through the reader's `Arc`, not copied.
pub struct StoredBlocks { /* private */ }

impl StoredBlocks {
    pub fn block_count(&self) -> u32;
    pub fn stored_len(&self) -> u64;
    /// The request's bytes after decoding and cutting.
    pub fn decoded_len(&self) -> u64;
    /// Decodes on the calling thread.
    pub fn decode(self) -> Result<Vec<u8>, IoError>;
}

pub trait MountSource: Send + Sync {
    // … existing methods unchanged …
    /// `source` before decoding. The default calls the matching read and returns `Ready`.
    fn read_stored(&self, source: &IoSource) -> Option<Result<StoredRead, IoError>>;
    /// The stored and decoded bytes `source` takes, from the mount's checked tables, when known.
    fn stored_sizes(&self, _source: &IoSource) -> Option<(u64, u64)> {
        None
    }
}

impl Vfs {
    pub fn read_stored(&self, source: &IoSource) -> Result<StoredRead, IoError>;
    pub fn stored_sizes(&self, source: &IoSource) -> Option<(u64, u64)>;
}

pub trait ReadBackend: Send + Sync {
    fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError>;
    /// The default calls `read` and returns `Ready`.
    fn read_stored(&self, vfs: &Vfs, source: &IoSource) -> Result<StoredRead, IoError>;
}

impl Io {
    /// Decodes package blocks on `jobs` instead of on the IO threads.
    pub fn with_jobs(self, jobs: Arc<euc_kernel::JobSystem>) -> Self;
}

pub struct IoStats {
    // … existing fields; `unclaimed_bytes` keeps its meaning (ready or decoded, not claimed) …
    /// Stored bytes admitted and not yet decoded.
    pub stored_bytes: u64,
    pub decodes: u64,
    /// Decodes that ran on an IO thread: no job system, or one that cannot take them.
    pub io_thread_decodes: u64,
    /// Wall time spent decoding, summed over threads.
    pub decode_ns: u64,
}

// euc_asset_pipeline
impl Content {
    pub fn open_with_jobs(
        source: ContentSource,
        settings: &IoSettings,
        jobs: Arc<euc_kernel::JobSystem>,
    ) -> Result<Self, AssetError>;
}

// euc_client
impl Client {
    /// The client's job pool, from `kernel.workers`.
    pub fn jobs(&self) -> &Arc<euc_kernel::JobSystem>;
}
```

`Content::open`, `Content::open_with`, `Io::new`, `PackageMount::with_jobs`, `RequestHandle` and
`IoRequest` keep their signatures and behaviour.

**Steps.**
1. Two stages. The IO thread calls `backend.read_stored`. `Ready` completes as today; `Blocks`
   goes to the decode stage and the IO thread goes back to reading. `PackageMount` returns
   `Blocks` for asset reads, path reads (level 0) and ranges (the blocks covering the range, with
   the cut), and `Ready` when every block involved is raw (assembling raw blocks is copying, not
   decoding). A coalesced group whose read is `Blocks` decodes the union once and cuts each
   request's part afterwards.
2. The decode stage. With a job system whose `worker_count() > 0` and whose `mode()` is
   `JobMode::Normal` (a shuffle pool runs a job only when something waits on it, and nothing
   waits on these; a deterministic pool runs a job spawned inside a job on the spot, so each
   successor would nest inside its parent, and it runs one job at a time anyway: recheck S2),
   the IO thread puts the read in the stage's own queue (by the request's
   priority, then admission order) and spawns a job with `JobSystem::spawn` (never `scope` on an
   IO thread) only while its class has fewer than `worker_count()` decode jobs outstanding; each
   job decodes the next read of its class from the queue, then, while more are queued, spawns a
   successor at the same priority that takes its place, and otherwise gives its place back. An
   outer job can then nest only the other outstanding decode jobs, each for one read, so the
   depth stays below 2 × workers whatever the backlog, and `High` work queued meanwhile is
   picked up first. (Recheck R1: a job that looped through its queue held a `Visible` read
   behind the `Background` backlog.) Jobs are named as `DECODE_JOB`, at the module spec's
   mapping: `Critical` and `Visible` → `TaskPriority::High`; `Near`, `Prefetch` and `Background`
   → `TaskPriority::Background`. (Amended by `reviews/io12-pr241-review.md`, blocker 1: one job
   per request nested without limit on one worker's stack.) A one-block request decodes in that
   job; a multi-block request
   decodes with `JobSystem::scope`, one job per block into disjoint slices of one output buffer,
   so blocks are never copied together and the waiting worker helps. Otherwise (tools,
   `Content::empty`, zero workers, a shuffle or deterministic pool) the IO thread decodes and `io_thread_decodes`
   counts it.
3. Errors. A failed block sets an `AtomicBool` that the other blocks check before they start; the
   request fails with the lowest-numbered failing block's error (`IoError::Corrupt` naming it), as
   `read_level_on` does. Other requests are unaffected.
4. Memory (IO-05 ruling 2). `Io::request` looks up `vfs.stored_sizes(&source)` once and keeps it
   with the request. A non-`Critical` read is admitted when `stored_bytes + unclaimed_bytes +
   stored + decoded ≤ max_in_flight_bytes`, or when both counters are 0, so one request larger
   than the limit still runs, alone. Admission charges `stored` to `stored_bytes` and `decoded`
   to `unclaimed_bytes`; the stored charge is released when the decode ends (success, failure or
   cancel), the decoded charge when the requester claims or cancels, as today. A source with no
   sizes (loose files, memory mounts) is admitted as today and charged its bytes when read.
   `Critical` reads keep their thread reserve and are admitted past both counters (rule 2).
5. Cancel and shutdown. A request cancelled during decode stops before its next block, drops its
   buffer and releases both charges. `Io::drop` marks the requests in the stage `Cancelled` and
   finishes the ones no job has taken; it does not wait. A job that holds the last reference to
   the pool drops it safely (`JobSystem::drop` never joins its own thread). (Amended by
   `reviews/io12-pr241-review.md`, recheck R2, replacing blocker 2's "waits for the stage's
   jobs", which could deadlock.)
6. Deadline misses and `residency.admit` are recorded when the decode completes, since that is
   when the request finishes. `decode_ns` uses the wall clock on the decoding thread (IO owns
   real time).
7. Who passes the job system: `Io::with_jobs` and `Content::open_with_jobs`. The client builds
   one `Arc<JobSystem>` (`JobMode::Normal`, `kernel.workers` workers, 0 meaning the core count
   minus 2, as `AppDesc::from_settings` reads it), opens its content with it and keeps it as
   `Client::jobs` (one pool per process is KERN-15). The stage bounds its jobs as in Step 2.
   Under `Io` the stage decides; a
   `PackageMount` built `with_jobs` uses its own pool only for direct `read_asset` calls.
8. `bench_zstd_parallel` reads the 64 MiB level through `Io` with a 4-worker pool (the streaming
   path) and also records the IO-thread decode, as `bench_zstd_io_thread`, for comparison.
9. Docs.

**Tests.**
- `io_threads_never_decode` (euc_io): multi-block zstd levels, one-block zstd levels, a raw
  level, a range and a coalesced pair of ranges of one package, through `Io` with a 4-worker
  pool. Bytes equal `PackageReader::read_level` and `read_range`; `decodes` counts the compressed
  reads; `io_thread_decodes` is 0. The same reads with no job system, with a 0-worker pool and
  with a `JobMode::Shuffle` pool give the same bytes, with every decode on an IO thread and none
  hanging.
- `decode_priority_follows_the_request`: a `ProfilerHooks` on the pool records each decode job's
  priority: `Critical` and `Visible` reads decode at `High`, `Near`, `Prefetch` and `Background`
  reads at `Background`.
- `admission_counts_decoded_size`: `max_in_flight_bytes` 1 MiB; 600 KiB of decoded bytes
  unclaimed; a request of 200 KiB stored and 2 MiB decoded stays queued; once the 600 KiB is
  claimed it runs alone and completes; `stored_bytes` returns to 0 after its decode and
  `unclaimed_bytes` to 0 after its claim.
- `critical_reads_pass_a_full_decode_stage`: the pool's workers held by a gate job, both counters
  at the limit. A `Critical` compressed read is admitted (its stored bytes charged past the
  limit) while a `Visible` read submitted with it stays queued; when the gate opens the
  `Critical` read returns first.
- `decode_error_fails_one_request`: a multi-block level with blocks 2 and 5 corrupt fails with
  `IoError::Corrupt` naming block 2; the next request succeeds; both counters return to 0.
- `cancel_during_decode_releases_its_bytes`: the gate held, a request cancelled while in the
  stage, the gate opened: its status is `Cancelled` and both counters are 0.
- `decode_backlog_is_bounded`: a 1-worker pool held by a gate; 5,000 multi-block requests in the
  stage; then the gate opens. Every request completes with the right bytes (no overflow), and the
  first request submitted is among the first two to complete. With 4 workers it finishes in
  the first half of the backlog, since the OS schedules the workers (a looping job finished it
  3,998th). On both, a `ProfilerHooks` count of `euc.io.decode` job starts is at least the
  reads that went through the stage (`IoStats::device_reads`; coalescing makes these fewer than
  the requests), which does not depend on timing: each job takes at most one read. (Added by
  `reviews/io12-pr241-review.md`, blocker 1, recheck R1 and recheck T1.)
- `visible_decode_is_not_held_behind_a_background_backlog`: both workers of a 2-worker pool held
  by gates, 2,000 `Background` reads staged, then a 7-block `Visible` read; once the gates open
  the `Visible` read finishes within the first 1,000 (the regression put it near 2,000; on a
  busy machine scheduling moves it a long way), and decode job starts are at least the reads,
  as above. (Recheck R1, S1 and T1.)
- `io_dropped_on_its_pools_only_worker_returns`, and `dropping_io_cancels_reads_in_the_decode_stage`
  with the drop on the test thread. (Recheck R2.)
- `content_package_reads_decode_on_jobs` (euc_asset_pipeline): `Content::open_with_jobs` on a
  cooked package loads a texture and a scene byte-identical to `Content::open`'s; the `Io`'s
  stats show decodes and no IO-thread decodes.
- `client_job_pool_follows_kernel_workers` (euc_client): the pool built from a lookup with
  `kernel.workers` = 3 has 3 workers, and 0 gives the core count minus 2.
- The existing euc_io scheduler, compression and signing tests pass unchanged.

**Settings.** No new key. `io.max_in_flight_mb` keeps its key, default, range, scope and
`restart`, and stays live. Its help becomes "Memory for data read from disk and waiting to be
decoded, and for decoded data waiting for its consumer, counted together. A read starts when its
sizes fit." The spec's row says the same.

**Done when.**
- `cargo test -p euc_io -p euc_asset_pipeline -p euc_client`;
  `cargo test -p euc_io --release --test compression -- --ignored bench_zstd_parallel` (the PR
  gives both numbers and the machine; the streaming path stays above the spec's 1.5 GB/s hard
  limit on a 4-vCPU machine); `cargo run -p xtask -- ci`.
- Module spec: Implementation status (the IO-05 paragraph's "until IO-12" sentence and its
  decoded-bytes sentence), the `io.max_in_flight_mb` row. This build spec's Where the code stands;
  `progress.md`'s IO row; status `review`.

**Review.**
- No decode on an IO thread when a usable job system is present; no `scope` on an IO thread.
- Decode priorities follow the module spec's Threading mapping.
- Hostile package headers still error before allocation (rule 1); admission sizes come from
  tables checked at open.
- `Critical` keeps its reserve and passes both counters (rule 2).
- The request model and `RequestHandle` behaviour are unchanged for consumers (rule 3).
- zstd stays behind `euc_compress` (rule 4); no new dependency.

**Built.**
- `package.rs`: `StoredRead` and `StoredBlocks`, and `PackageReader::read_level_stored`,
  `read_range_stored`, `level_sizes` and `range_sizes`. Blocks are read and hash-checked on the
  calling thread. A package held in memory keeps its blocks borrowed through the reader's `Arc`.
  When every block is raw, the bytes are assembled and cut there as `Ready`.
  `StoredBlocks::decode_on` decodes into one buffer, inline or one block a job with `scope`. An
  `AtomicBool` stops the other blocks after a cancel, and is not asked again. After a failure,
  only higher-numbered blocks are skipped (the lowest failing index is kept in an `AtomicU32`),
  so the error is always the lowest-numbered failing block's. `read_level_on` now reads the stored blocks on its calling
  thread and decodes them through the same path, so jobs no longer read the file.
- `lib.rs`: `MountSource::read_stored` and `stored_sizes`, with defaults. `PackageMount` answers
  both for assets, ranges and path reads (level 0, clamped) and holds its reader in an `Arc`.
  `ModMount` and `Arc<T>` forward them, and `Vfs::read_stored` and `Vfs::stored_sizes` route them.
- `sim.rs`: `ReadBackend::read_stored`. `SimulatedBackend` charges the stored bytes.
- `sched.rs`:
  - `Io::with_jobs`.
  - `Io::request` looks up the sizes.
  - `pop_admitted` holds a request that is not `Critical` until its sizes fit with
    `stored + unclaimed`, or both are 0. A request without sizes waits while the limit is held.
  - Admission charges the lead and its coalesced neighbours in the same critical section that
    admits them, so IO threads cannot admit together (review blocker 3). A coalesced group is
    admitted as one read. `finish` releases the stored charge and swaps the decoded charge for
    the real bytes.
  - A `Blocks` read goes to the stage's queue for its class (`High` or `Background`), by request
    priority, then admission order, when `stage_takes_jobs` finds workers and the normal mode
    (a shuffle or deterministic pool decodes on the IO threads, recheck S2);
    otherwise it decodes on the IO thread (`io_thread_decodes`). The IO thread spawns an
    `euc.io.decode` job only while the class has fewer than `worker_count()` outstanding. Each
    job decodes one read, then hands its place to a successor while reads wait (review blocker
    1, recheck R1). A job's place (`StageSlot`) is made before the spawn and moved into it, so a
    job dropped unrun still gives it back.
  - A coalesced group decodes the union once and `split_group` cuts each request's part.
  - `Io::drop` cancels the requests in the stage and finishes the ones no job has taken; it does
    not wait. `euc_kernel`'s `JobSystem::drop`, run on one of its own workers, joins none of
    them (recheck S3), so a decode job that
    holds the last reference to the pool drops it safely (review blocker 2, recheck R2).
    `Client::jobs` is declared after `content`.
  - `IoStats` and the `io_stats` tool gain `stored_bytes`, `decodes`, `io_thread_decodes` and
    `decode_ns`.
- `Content::open_with_jobs`. The client builds `job_pool` from `kernel.workers`, opens its content
  with it and keeps it as `Client::jobs`. This adds `euc_io` to `euc_client`'s dependencies for
  `IoSettings`.

Tests:
- `tests/decode_stage.rs`, 11 tests: the review's six; `dropping_io_cancels_reads_in_the_decode_stage`;
  and, from the PR review, `decode_backlog_is_bounded` (1 and 4 workers),
  `admission_charges_under_one_lock`, `visible_decode_is_not_held_behind_a_background_backlog`
  and `io_dropped_on_its_pools_only_worker_returns`. `read_everything` also reads a path range
  through the package. `decode_priority_follows_the_request` builds a pool and an `Io` for each
  priority;
- `tests/decode_pool_drop.rs`: `dropping_the_pool_first_does_not_join_a_worker_from_itself`, in
  its own file so its worker-panic counter sees no other test;
- `a_job_can_drop_the_last_reference_to_its_pool` (`euc_kernel`), in the normal mode and 20
  times in the deterministic mode with 2 workers, where joining the other workers hung (recheck
  S3);
- `a_cancel_stops_the_decode_before_its_next_block` (`package.rs`) and
  `the_decode_stage_skips_pools_that_cannot_take_jobs` (`sched.rs`);
- `content_package_reads_decode_on_jobs` in the cook tests;
- `client_job_pool_follows_kernel_workers`.

Every earlier euc_io test passes unedited, apart from the bench.

`bench_zstd_parallel` now reads through `Io` with a 4-worker pool, and `bench_zstd_io_thread`
reads with no pool. Release build, 4-vCPU cloud VM, medians of 15 samples. After the review
fixes, the first PR head (`71da76b9`) and the fixed head ran in turn on one VM:

| Bench | Run 1 | Run 2 | Run 3 | Run 4 |
|---|---|---|---|---|
| `bench_zstd_parallel`, first PR head | 1.89 GB/s | 1.66 GB/s | 1.81 GB/s | 1.82 GB/s |
| `bench_zstd_parallel`, fixed head | 1.89 GB/s | 1.85 GB/s | 1.84 GB/s | 1.83 GB/s |
| `bench_zstd_io_thread`, fixed head | 0.63 GB/s | 0.65 GB/s | 0.64 GB/s | 0.63 GB/s |

The bench makes one request at a time, so the bounded stage does not change it. On this VM the
numbers vary from run to run (the fixed head's runs ranged from 1.50 to 1.93 GB/s over nine
runs); every run was at or above the 1.5 GB/s hard limit. After the recheck fixes, two more runs on the
same VM gave 1.60 and 1.53 GB/s (`bench_zstd_io_thread` 0.60 and 0.59 GB/s); the reviewer found
main and the PR equal, at about 2.45 GB/s, on a faster VM. No cloud-VM samples go into
`verify/baselines`. The reviewer measured 2.60 and
2.63 GB/s on a faster VM, against 2.40 and 2.25 GB/s for main's old `PackageMount` path.

Mutations:

| Mutation | Fails |
|---|---|
| Every decode at `High` | `decode_priority_follows_the_request` |
| Admission ignores sizes | `admission_counts_decoded_size` |
| No stored charge | the critical, cancel and drop tests |
| No decode stage | `io_threads_never_decode` and the priority test |
| A decode job spawned for every read, uncapped | `decode_backlog_is_bounded` |
| The cancel check removed from `decode_blocks` | `a_cancel_stops_the_decode_before_its_next_block` |
| Shuffle pools allowed | `the_decode_stage_skips_pools_that_cannot_take_jobs` |

Through `Io`, allowing shuffle pools is an equivalent mutant today (a shuffle pool has no
workers), so the decision is unit-tested as `stage_takes_jobs`, which also refuses the
deterministic modes.

Provisional on: IO-05 (review), met: IO-05 was marked done on 2026-10-30.

**Done.** Marked done on Ollie's instruction of 2026-10-30 ("If io-12 need io-05, do it."), in the
order IO-01, IO-02, IO-05, IO-12, after the done-readiness audit (`reviews/io-chain-done-audit.md`
on the project mount) and the review of the PR that marked them
(`reviews/io-chain-pr262-review.md`).

**Fix (2026-11-06).** Admission set a read `InFlight` only after it released the scheduler lock
that popped and charged it. A `cancel` or a dropped handle in that gap found nothing to remove
from the queue and saw `Queued`, so it did nothing. For a dropped handle, the read completed and
its bytes stayed counted in `unclaimed_bytes` for good, against `io.max_in_flight_mb`. For an
explicit `cancel` on a handle that was kept, the request ended `Done` instead, `cancelled` was
undercounted, and its bytes were freed only when the handle was taken or dropped. Either way the
read was admitted into residency. It showed as a 1-in-20 flake of
`critical_reads_pass_a_full_decode_stage`, which waits on `stored_bytes` and then asserts
`InFlight`. The status now changes in the critical section that charges the read, taking the
scheduler lock and then the request's, the order `Io::drop` already uses. Readers of the status
and the charge: `RequestHandle::cancel` and `Drop`, the only ones that acted on the gap;
`RequestHandle::status`; `wait_timeout` and `Drop`'s finished check, for which `Queued` and
`InFlight` are both unfinished; `finish`'s and `decode_and_finish`'s `Cancelled` checks, which run
after admission; admission itself; and `IoStats`, through the `io_stats` tool and
`IoOverlay::unclaimed_bytes` (reviews/ioadmit-pr316-review.md). Test:
`a_handle_dropped_right_after_admission_leaks_nothing`, which drops 2,000 handles right after
admission; it fails on main's scheduler in every run, leaking 120 to 300 KB.

**Still open.** `Io::drop`'s ready drain marks the requests it drops `Cancelled` without counting
them in `stats.cancelled` (reviews/ioadmit-pr316-review.md, N3).

### IO-13 The io tools and the overlay page read the game's IO service

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | IO-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the IO-04 done ruling (`reviews/done-sweep/batch16-ruling-a.md` A4). `euc_engine_mcp`
registers `IoSurface::new(root)`, an idle service of the server's own that no game reads through,
so in use the tools report zeros and an empty residency; and nothing draws `IoOverlay` (DIAG-06 is
done without an IO page). Route the `io_*` tools to a session's `Io` as the other surfaces do, and
add the client overlay's streaming page.

**Tests.** A session that streams an asset shows it in `io_residency`; the overlay page draws the
categories.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (agent surface and overlay).

**Built.**
- **A session's service.** Every `io_*` tool takes an optional `session`. Without it the tool reads the server's own service as before; with it, it reads that session's `SessionIo` part, the `Io` the session streams through, attached with `euc_io::attach_session_io`. A session with none attached is not found ("No IO service is attached to this session") and nothing is started: a read never spawns a service. `IoSurface::with_sessions` takes the host's `SessionAccess`, and `euc_engine_mcp` registers it with its sessions, as the other session surfaces do. `session` on a host without sessions is an invalid argument; an unknown session is not found and names the open ones. `catalogue.json` is regenerated.
- **The real service, attached.** `world_setup` takes `disk`: `scripted` (the default, unchanged) or `io`, a real `euc_io` service over a memory mount of the generated cells, read through `euc_world::IoBridge` on the service's threads and attached to the session. `euc_world_cook::install_partition_with_io` does the same for a host's own partition and service. The world-partition spec says so.
- **The streaming page.** `OverlayPageId::Streaming` (`diag.overlay = "streaming"`, after net in the overlay key's cycle) shows the `euc.io.*` rows. While it shows, `euc_client` publishes its content's IO service each frame as `IO_METRICS` (`publish_io`): each category's resident bytes, the categories over budget, the queue, reads in flight, the prefetch share and the deadline misses. The rows are listed by name, like the other pages. Off the page nothing is read, since the residency report allocates.
- **Tests** (`euc_engine_mcp/tests/io.rs`). `a_streaming_session_shows_its_reads_in_the_io_tools`: `world_setup` with `disk: "io"` and a pinned region, stepped until the reads finish; `io_stats` with `session` shows the partition's submitted and completed requests and bytes read from the real service, `io_mounts` its mount, and the server's own service none of it. `a_host_attached_service_shows_its_asset_in_io_residency`: `io_stats` reads 0 submitted, a texture is read through the attached service, and the next call reads 1, so both calls read the same service; `io_residency`, `io_mounts` and `io_overlay` show the texture. `a_session_that_streams_through_no_service_is_an_error_and_starts_none`: every tool errors and the session has no `SessionIo` afterwards. `a_partition_installed_with_an_io_service_attaches_it`: a second install leaves the first service attached. `a_session_needs_a_host_that_runs_sessions` (`euc_io`). `overlay_draws_the_streaming_page_categories` and `io_gauges_follow_the_categories` (`euc_client`): the page draws every category's row, with the texture's 4,096 bytes; `pages_cycle` (`euc_diagnostics`) includes the page.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row IO-13; record `reviews/done-sweep/IO-13.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### IO-14 Loose reads refuse symlinks out of their root

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Filed by the #715 review (`reviews/p4m-b8-pr715-review.md`, S3; not a regression).
`join_under` is lexical, so `..`, absolute and empty paths are refused, but `is_file()` and
`File::open` follow symlinks: `DirMount::read` and `read_stored` read a file a symlink inside the
mount points at outside it, and the asset pipeline's cook (`content_root.join(rel)`) does the
same. Refuse an escape on every loose read: open with `O_NOFOLLOW` per component, or canonicalise
and check the result is under the canonical root, on every platform.

**Tests.** A symlink inside a `DirMount` to a file outside it is refused (`EscapesMount`) by
`read`, `read_stored` and `read_prefix`, and by the cook's reads; a symlink to a file inside the
root still reads, where the platform allows symlinks.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (mounts).

**Built (review).** Batch 9. Canonicalise and check the prefix, on every platform:
`euc_io::file_under(root, path)` refuses a path that is not plain and relative (as `join_under`
did), canonicalises the joined path and the root, and refuses (`EscapesMount`) a file whose real
path is not under the real root. A path that does not resolve for any other reason (missing, a
file where a folder should be, a link loop, no permission) is `None`, so a `Vfs` read falls
through to the mount below as it did before (review S7); only an escape stops the search. `DirMount::read` and `read_stored`
(so `Vfs::read_prefix`) use it. The cook's reads (`cook.rs`, eleven sites: source hashes, the
job's bytes, references, `.mtl` and sprite-sheet callbacks, the up-to-date check, the copy of
loose files) go through `source_file`, which maps it to `std::io` errors (`PermissionDenied`
for an escape). `Content::exists` on a folder and `eucalyptus-cook provenance agent`'s reads use
`file_under` too (review S6). The file is then opened by the checked path; a folder swapped for a link
between the check and the open is not caught (no `O_NOFOLLOW` walk). Tests (Unix, where tests can
make links): `euc_io` `loose_reads_refuse_links_out_of_the_mount` (a file link and a folder link
out of the mount are refused by `read`, `read_prefix`, `read_stored` and `file_under`; a link to
a file inside reads; a missing path and a folder are `None`),
`unresolvable_loose_paths_fall_through_to_the_mount_below` (`a.png/x` and a link loop fall through
to a lower mount; an escape does not), `cook` `the_cook_refuses_a_link_out_of_the_content_root`,
`a_cook_never_reads_through_a_link_out_of_the_content` (a whole cook over a linked source, a
linked `.mtl` and a linked texture: no outside bytes in any artifact, the output, the DDC or the
database, and `Content::exists` refuses the links; it fails with the pre-IO-14 cook) and
`record_links` (`provenance agent` refuses a link and a `..` path; it fails with the old binary).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #1; record `reviews/done-sweep/IO-14.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### IO-15 A loose mount whose root does not resolve is an error

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | IO-14 | done |

**Goal.** Filed by the #731 re-review (`reviews/p4m-b9-pr731-review.md`, S7 on Windows). After
IO-14, any `canonicalize` failure is `None`, the root's too. On a file system where
`GetFinalPathNameByHandle` fails (some RAM disks, virtual or WebDAV file systems on Windows), or
when the root folder is missing, every loose read then silently falls through or reads as not
found. A root that does not resolve is a broken mount: report an error. A path under a root that
resolves still falls through when it does not resolve. The re-review added one item: the source
generation pass of #737 (`generate.rs`) read and wrote `content_root.join(path)` with only a
lexical check, which leaves the symlink escape IO-14 closed in the cook. Route its reads through
`file_under`, and refuse a write whose folder resolves outside the content folder.

**Tests.** A test that runs on every platform, not Unix only: a read through a mount whose root
does not resolve is an error and does not fall through to the mount below; once the root exists,
a missing file falls through again. For generation, a symlink test each for a read, a write
through a folder link and a write over a file link.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (mounts).

**Built (review).** `file_under` canonicalises the root first and maps a failure to
`IoError::NotFound` ("mount root … does not exist") when the folder is missing and to
`IoError::Read` ("does not resolve") for any other failure; either stops the search. A path that
is not plain and relative is still `EscapesMount` before the root is looked at. `Content::exists`
treats the error as absent, and the cook's `source_file` maps an escape to `PermissionDenied`, a
missing file or content folder to `NotFound` and anything else to `Other` (#741 review S3). Tests:
`an_unresolvable_mount_root_is_an_error_not_a_missing_file` (no `cfg(unix)`) and
`a_missing_content_folder_reads_as_not_found`. Generation:
`GenerateCtx::read` and `exists`, the hand-edit check and the unchanged-bytes check read through
`file_under`; each generated file's target passes `write_target` in the check pass, before
anything is written, and again at the write: the nearest folder on its way that exists must
resolve inside the content folder (so no write goes through a link to a folder outside, and the
folders still to make are made inside), and the target may not itself be a link. A folder swapped
for a link between the check and the write is not caught, as for reads. Tests (Unix):
`generation_never_reads_through_a_link_out_of_the_content` (an input linked from outside is
refused and not seen to exist; a link inside reads),
`generation_never_writes_through_a_folder_link_out_of_the_content` (also into folders still to
make under it) and `generation_never_writes_over_a_file_link_out_of_the_content`; all three fail
with the generation pass at a1671d2b.

The #741 review (`reviews/p4m-b10-pr741-review.md`, B1) wrote outside the folder through the
write's temporary file: `euc_asset_db::write_atomic` wrote `<path>.tmp<pid>` with `fs::write`,
which follows a link planted there. `write_atomic` now creates its temporary file new
(`create_new`: `O_EXCL` on POSIX and `CREATE_NEW` on Windows refuse an existing link) under an
unpredictable name
(a UUID v7), and takes another name, up to 16 tries, when one is taken; the rename replaces a link
at the target itself, never what it points at. Every `write_atomic` user (`.meta` sidecars, the
database) gains it. Tests: `a_link_at_the_temporary_name_is_never_written_through` (a link and a
dangling link planted at the first two names: neither is followed, the third name is used, and
an error when every name is taken; it fails with a following open) and
`generation_never_writes_through_a_link_at_a_temporary_name` (the review's repro at
`<path>.tmp<pid>`; it fails with the old `write_atomic`).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #2; record `reviews/done-sweep/IO-15.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.

### IO-16 Content over HTTP for a browser build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | PLAT-24, VER-31 | done |

**Goal.** A browser build loads its cooked content: the page fetches `content.mpak` (with a
progress line) before the game starts, and the client mounts it from memory. Today the IO threads
are off in a browser and `content_source` points at the build machine's `content/` folder, so the
2D starter's first browser run stopped with "content folder … not found".

**Read first.** `euc_io/src/sched.rs` (the wasm32 branch), `euc_asset_pipeline/src/content.rs`
(`ContentSource`), `euc_client/src/content.rs`, `docs/game-engine/web-play.md` ("Content").

**Change.** `ContentSource::Memory(Arc<[u8]>)` beside `Folder` and `Package`; the package reader
opens a package from bytes; on wasm32 the IO scheduler completes reads from a memory mount inline
on the owner's thread (no threads, no files); `euc_client::content_source` on wasm32 returns the
page-relative package URL, and `euc_client::run` fetches it (`fetch` through `web-sys`, streamed
into one buffer, progress to the loading line) before it makes the game.

**API.**

```rust
// euc_asset_pipeline
pub enum ContentSource {
    Folder(PathBuf),
    Package(PathBuf),
    /// The cook's package, already in memory: a browser build fetches it whole.
    Memory(Arc<[u8]>),
}

// euc_io
impl PackageReader {
    /// Reads a package held in memory, shared rather than copied.
    pub fn from_shared(name: &str, bytes: Arc<[u8]>, verify: VerifyMode) -> Result<Self, IoError>;
}
impl Vfs {
    /// `mount_package_verified` for a package held in memory.
    pub fn mount_package_bytes_verified(&self, name: &str, bytes: Arc<[u8]>, key: &VerifyingKey)
        -> Result<MountId, IoError>;
}
impl Io {
    /// An IO service with no IO threads: reads are served on the thread that submits or waits
    /// for them. `Io::new` gives this on wasm32.
    pub fn inline(vfs: Arc<Vfs>, residency: Arc<ResidencyManager>, config: IoConfig) -> Self;
}
```

**Steps.**
1. `euc_io`: the package reader's memory source holds `Arc<[u8]>`; `from_bytes` calls
   `from_shared`. `mount_package_verified` and the new bytes form share one check (signature,
   every block, the Merkle root).
2. `euc_io` scheduler: split the IO thread's loop into admitting the next read and serving it, so
   an inline service runs the same admission, coalescing and finishing on the caller's thread
   from `request`, `resume` and `wait`, and decodes there (no decode jobs). A wait on an inline
   read that cannot start (paused, or held by `io.max_in_flight_mb`) is an error, never a block.
   `Io::new` on wasm32 is `Io::inline`.
3. `euc_asset_pipeline`: `Content` opens `Memory` as it opens `Package` (same `io.verify_blocks`,
   paths from the package's table, no placeholders), with no registry beside it.
4. `euc_client`: on wasm32 `content_source` is `Package("content.mpak")`, the page-relative URL.
   `run` hands the description to `web::with_content`, which fetches a `Package` source with
   `fetch`, reads its body stream into one buffer with "Loading content… n%" on the page's
   `euc-status` line, swaps in `Memory` and then starts the event loop. The client removes the
   line once the game has started; any start error (a missing package, a bad one, a content
   folder) goes to the console and to that line as "The game could not start: …". `xtask web`'s
   page leaves the line to the client.
5. VER-31's fixture reads its texture from its package: `xtask web --smoke` writes a package
   holding one generated cooked texture (the fixture's colour cells) and serves it beside the
   page, so the smoke's marker check passes only when the package was fetched, mounted and read.

**Tests.** A package opened from bytes reads the same assets as from its file (native test); a
memory mount's reads complete with zero IO threads; a missing package on the page is a clear
error on the page and in the console, not a panic.

**Settings.** none.

**Done when.** `cargo test -p euc_io -p euc_asset_pipeline`; VER-31's fixture loads a sprite from
its package.

**Review.** The package's signature check (IO-03) runs on the memory mount too.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md).

**Built (review).**
- **Inline IO (`euc_io`).** The IO thread's loop is split into `admit_next` (admission,
  coalescing, charges) and `serve` (the backend read, then finishing or staging). `Io::inline`
  makes a service with no IO threads whose `request`, `resume` and `wait` serve queued reads on
  the caller's thread through those same two steps, decoding there (never on decode jobs, so
  `io_thread_decodes` counts them); a wait on a read that cannot start (paused, or held by
  `io.max_in_flight_mb`) is `IoError::Unsupported`, not a wait nothing would end. `Io::new` is
  inline on wasm32, where reads used to stay queued.
- **Packages in memory.** The reader's memory source is `Arc<[u8]>`; `PackageReader::from_shared`
  opens one without copying it (`from_bytes` calls it). `Vfs::mount_package_bytes_verified`
  runs the same signature, block and Merkle root checks as `mount_package_verified`, which now
  share one function. `ContentSource::Memory(Arc<[u8]>)` reads as `Package` does
  (`io.verify_blocks`, paths from the package's table, no placeholders, no `.mreg` beside it);
  its `Debug` prints the length, its `path()` is `content.mpak`. Like a package file, `Content`
  checks no signature, since it has no trusted key (the module spec's "Still to do"): the review
  item holds for `Vfs`, not for `Content`.
- **The browser client (`euc_client`).** On wasm32 `content_source` is `Package("content.mpak")`,
  the URL beside the page. `run` passes the description to `web::with_content`, which fetches a
  package source (`fetch`, the body's stream read into one buffer, "Loading content... n%" on the
  page's `euc-status` line), swaps in `Memory` and then starts the event loop; with no content
  it starts at once, and a content folder is an error. The client removes the line once the game
  has started; a start error, a fetch error (with the HTTP status and how to build with
  `xtask web --content`) and a panic before the start go to the console and to the line as "The
  game could not start: …". New dependencies, wasm32 only: `js-sys` 0.3 and
  `wasm-bindgen-futures` 0.4 (MIT OR Apache-2.0, both already linked through winit, wgpu and
  cpal; `check-server` passes), and web-sys features `Headers`, `Node`, `ReadableStream`,
  `ReadableStreamDefaultReader` and `Response`.
- **The smoke (`xtask web`).** The page no longer removes its loading line when the module loads;
  the client does. With `--smoke` and no game, xtask writes the fixture's package
  (`fixture_package`: the fixture's six colour cells as one RGBA8 cooked texture at
  `fixture/cells.png`, zstd blocks, generated, nothing checked in) to
  `target/web-smoke/content.mpak` and serves it beside the page; the fixture reads its texture
  from it, so the marker check passes only when the package was fetched, mounted from memory
  and decoded on wasm32. Then it opens the same page and module from a folder with no package
  and requires the line and a console error to name `content.mpak` and the 404, with no panic.
  xtask gains `euc_io`, `euc_asset_format` and `euc_asset_db` for the generated package.
- **Tests.** `euc_io`: `a_memory_mounts_reads_complete_with_no_io_threads` (reads are `Done`
  when `request` returns, from a package in memory and a memory mount, decoded on the caller
  with a job pool attached), `an_inline_read_that_cannot_start_is_an_error_not_a_wait` (and
  `resume` serves them in priority order), `a_package_in_memory_mounts_only_when_its_signature_checks`.
  `euc_asset_pipeline`: `a_package_in_memory_loads_what_its_file_does` (a cooked texture,
  cooked texture, sprite sheet and data file load the same from the bytes as from the file; a
  missing asset names the package; bytes that are not a package do not open). `xtask`:
  `the_fixture_package_holds_its_cells`, `a_missing_package_must_be_said_on_the_page_and_in_the_console`,
  and the page and fixture-argument tests extended. `cargo run -p xtask -- web --smoke` passed
  on Windows in Playwright's headless Chromium: the marker turned green from the package's
  texture, and the page without its package said so.
- **Not run here.** `cargo run -p xtask -- ci` (Windows cannot run it; the coordinator's Linux
  gate does). On Windows, `png_scene_and_sound_keys_are_pinned_and_ktx2_ignores_the_colour_default`
  (`euc_asset_pipeline`, the sound's pinned key) and two `xtask` starter tests (backslashes in a
  path) fail; this WP changes neither.
- Provisional on: PLAT-24, BUILD-30, VER-31.

**Still open:**
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Build the `2d_top_down` starter with `xtask web --content <its cooked content.mpak>` and play it in desktop Chrome: it shows the loading line, then plays with its content.
- Person check (carried from VER-31; delegated, Decision Maker, 2026-11-28: filed as VER-36 (the ruling's VER-35; renumbered because main took VER-35), reviews/done-sweep/batch30-ruling.md F1): approve the fixture's golden screenshot; its frame is unchanged, its colours now come from its package.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 9; carries: the starter check to VER-23 (P1), the golden to VER-36 (F1); record `reviews/done-sweep/IO-16.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### IO-18 IOCP read queue on Windows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-07 | todo |

**Scope.** Split from IO-07, which built the platform read queue with portable and io_uring
backends: an IOCP backend for `euc_platform::ReadQueue` on Windows, overlapped `ReadFile` into
the caller's buffers with completions from `GetQueuedCompletionStatusEx`, passing IO-07's parity
test (`tests/read_queue.rs`) on a Windows machine. A file handle can be bound to only one
completion port and must be opened with `FILE_FLAG_OVERLAPPED`, so the queue needs either one
port per process shared by `euc_io`'s queues (completions routed by key) or files opened per
queue; decide which here. IO-07's code type-checks for Windows but never ran there, so this WP
is not merged on a type-check alone. Person check: the parity test and the bench on Windows.

**Spec.** Task slicing step 9; platform module spec "File system primitives".

### IO-17 Streamed reads over HTTP

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | L | IO-16, APIPE-38 | done |

**Scope.** A 3D game's package is too big to fetch whole before play. An IO backend for the
browser serves the scheduler's reads with HTTP range requests (`fetch` with `Range`), completing
them on later frames, with the package's table fetched first, reading the chunk layout APIPE-38's web cook
writes; the IO overlay shows bytes in flight. A game starts once its first level's chunks are in.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (backends).

**Goal (expanded at build time against the code).** A browser build reads a package in range
chunks a chunk at a time, and starts once what it names is in. The design ruling
(option 1, with conditions):
- The start set is `ClientDesc::start_content`: the paths named plus their dependency closure, as
  the cook records it. A named asset never comes in without its sub-assets. A named path the
  package lacks fails the start with its name. With no start content the whole package is
  fetched, in chunks, before the start.
- Every block read over HTTP is hash-checked before use, a refetched one too. That hash is a
  32-bit non-cryptographic one, so it catches broken fetches, not forged blocks: the ranged mount
  is unverified, and a verified ranged mount refuses until IO-22 (review ruling R1).
- Filed as follow-ups: a start set the cook derives from locality (IO-20), and chunk cache
  eviction under a budget setting (IO-21).
- The Chrome smoke covers a game with start content and one without.

**Done when.** A read whose chunks are not in parks and completes on a later frame once they
are; a block that fails its hash is fetched again; a verified ranged mount refuses; a length the
server gives that the tables do not bear out is refused, and an answered range that is not the
one asked for fails the fetch; the `web-client` cook writes a dependency
index; `Content::fetch_start` brings in the start set, or the whole package with none; the browser
client reads a range-chunked package over HTTP and the dev server answers range requests;
`xtask web --smoke` passes with and without start content; `cargo run -p xtask -- ci` passes.

**Tests.** `euc_io` `tests/ranged.rs`:
`reads_complete_on_a_later_frame_once_their_chunks_are_in` (with the overlay's fetch line),
the threaded park and pump, a block that fails its hash fetched again, a failed or wrong-length
fetch, packages without chunks or tables refused,
`a_verified_ranged_mount_refuses_until_blocks_have_signed_hashes` and
`a_length_the_tables_do_not_bear_out_is_refused` (`u64::MAX / 2` among them). `euc_client`
`a_content_range_gives_the_range_and_the_length`.
`euc_asset_pipeline` `a_web_client_start_set_is_its_paths_with_everything_they_need` (the index,
the start set over frames, a missing path, the whole package). xtask
`the_server_answers_a_byte_range_from_the_file_itself`. `xtask web --smoke` plays the fixture's
package in range chunks over HTTP with and without start content.

**Built.**
- `euc_io`: `ranged::RangedBytes`, a package of which the tables are held and range chunks
  arrive through a `RangeFetcher` (`deliver`, `want`, `ready`, `has`, `forget`, `stats`).
  `PackageReader::from_ranged` reads it with every block checked whatever `io.verify_blocks`
  says; a block that fails its hash drops its chunks, so the next read fetches them again. The
  block hash is 32-bit xxh3, not cryptographic: the reader is unverified.
  `RangedBytes::new` refuses a length below the last block's end or past that end's chunk
  (`data_end`), since the length comes from the server. A read
  whose chunks are not in is `IoError::Pending`: the scheduler parks it, releasing its admission
  charge, and `Io::pump` (which the client calls each frame) retries parked reads; a failed fetch
  fails the read once with why, and the next read asks again. `Vfs::mount_package_ranged` mounts
  it unverified; `mount_package_ranged_verified` refuses ("ranged verified mount needs per-block
  signed hashes"): the signature covers the tables and the Merkle root, but a ranged reader holds
  no whole package to check the root against, and a forged block matched the 32-bit hash in
  1.6 s in review (`reviews/p4w-pr969-review.md` R1). IO-22 is the fix. `IoStats` and the IO
  overlay show bytes in flight, bytes held and reads waiting ("fetching X MB over HTTP"); the
  client's overlay adds `euc.io.fetch_in_flight` and `euc.io.parked`.
- `ranged::DependencyIndex` (`euc/dependencies`, type `euc.dependencies`): for each content path,
  every asset its source's hard dependency closure cooked to, sub-assets included. The
  `web-client` cook writes it into the package, so its block hashes and the signature cover it.
- `euc_asset_pipeline`: `ContentSource::Ranged` and `Content::fetch_start(paths) ->
  StartProgress { bytes_in, bytes_total, done }`, polled until done: the index's chunks first,
  then the chunks of each path's closure, or every data chunk to `data_end` with no paths. A
  synchronous read of content outside the start set whose chunks are not in fails with
  `IoError::Pending` and has asked for them; the caller retries on a later frame after
  `Io::pump` (documented on `ContentSource::Ranged`).
- `euc_client`: `ClientDesc::start_content`. In a browser `with_content` asks for the package's
  first 4 KiB with a `Range` header; a 206 for a package in range chunks fetches the tables, then
  the start set with its progress on the loading line, and the game starts on
  `ContentSource::Ranged` with later chunks fetched as reads need them. Each 206's
  `Content-Range` must name the range asked for. A server without range requests (its 200's
  body cancelled), or a package without range chunks, is fetched whole as in IO-16.
- xtask: `web`'s dev server answers single byte ranges of the file itself (206, 416), and the
  smoke plays the fixture's range-chunked package (cells, 256 KiB of filler it never reads, and
  the index) with start content, where the filler stays out, and with `?start-content=none`, where
  all of it comes in.
- The chunks fetched are kept for the session: nothing evicts them yet (IO-21), and every
  missing chunk a read needs is asked for at once.
- The `web-client` cook refuses a content file at `euc/dependencies`, and the index is hashed
  into the build id.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 4: MARK; built in #969 (`cb4c3331a`), reviewed in `reviews/p4w-pr969-review.md` (R1 to R3 and C1 to C4 met at main, checked in this ruling) (its conditions met); its R3 full ci in `ci-logs/p4w/io17-ci.log`; the verified ranged mount is IO-22's since, and its test is now `a_verified_ranged_mount_refuses_a_package_it_cannot_check`; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### IO-20 A start set from the cook's locality

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-17 | done |

**Goal.** Filed by the IO-17 design ruling. Today a game names its start content by path
(`ClientDesc::start_content`). The cook already records a locality per asset; derive the start
set from it (the first level's cells, say), so a game need not list paths, and write that set
into the dependency index. Keep the rule that a named asset comes with its closure.

**Goal (expanded at build time against the code).** The premise above did not hold:
`PackageAsset::locality` exists and orders a package's data, but every writer passed 0, and no
cook path puts world-partition cells into the content package (`euc_world_cook`'s output never
reaches `write_release`; the asset pipeline is layer 1 and the world crates layer 3). Ruling
(Decision Maker for Ollie, 2026-12-18, `reviews/io20-start-set-ruling.md`): set locality from
cook-named start roots now, and file locality from cells as IO-34.
- `cook.start_content` (asset pipeline setting, text, comma-separated content paths, default empty,
  live), read into `PipelineSettings::start_content`, sorted without repeats.
- Only targets with range chunks (`web-client`, `web-client-etc2`) apply it. Locality 0 for the
  dependency index and every artifact of every source in the roots' hard closure
  (`EdgeMask::HARD`); 1 for the rest, so the start set is one run at the start of the data. A root
  the cook does not have fails the cook, naming it.
- `DependencyIndex::start`: the start set's ids, sorted, in a trailer after the paths (`u32`
  count, 16 bytes an id), written only when not empty. Decode takes no trailer or exactly one,
  never an empty one, and nothing after it.
- Build id: unchanged without start roots; with them, a `start` field and the sorted roots.
- `Content::fetch_start`: named start content wins; else the index's start set (fetched as named
  content is, refused past `io.web_chunk_budget_mb`); else the whole package cut to the budget.
  The index comes in first either way.

**Tests.**
- `euc_io` `tests/ranged.rs`: `a_dependency_index_without_a_start_set_keeps_its_bytes`,
  `a_dependency_index_with_a_start_set_round_trips`, `a_bad_start_set_trailer_is_refused`.
- `euc_asset_pipeline` `cook_tests.rs`:
  `a_web_client_start_set_is_its_paths_with_everything_they_need` extended: the cooked start set
  equals the scene's closure and lies before every other asset; a second cook is byte-identical;
  an empty start fetches the cooked set and leaves `far.png` out; named content wins; a cooked set
  over the budget fails naming `io.web_chunk_budget_mb` and `cook.start_content`; the pc-client
  package is byte-identical with and without the setting; a missing root fails naming it.
  `start_content_reads_from_its_setting`.
- `xtask web --smoke`: the fixture's package over HTTP with named start content, with the cook's
  start set (`?start-content=none`, cells only, not the filler), and with neither (the whole
  package).

**Done when.** `cargo test -p euc_io -p euc_asset_pipeline`; `cargo run -p xtask -- web --smoke`;
`cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Built.** As above. Deviations: a start path on a target without range chunks is ignored
silently, without the cook-report line the ruling asked for, since `CookReport` has no field for
notes and adding one is outside this WP; the setting's help says it applies to web cooks. The
whole-package path now waits one frame for the index, so a package whose index names a start set
is never fetched whole by mistake.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), IO-17.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1103. The unreported start path on a target without range chunks, named under Built, is accepted. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### IO-34 Locality from world-partition cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-20 | todo |

**Scope.** Filed by the IO-20 ruling (`reviews/io20-start-set-ruling.md`). Set each asset's
locality from the world-partition cell that first hard-references it, as the module spec's
package layout says, once the world cook writes cells into the content package. The asset
pipeline stays free of world crates: a higher-layer caller passes the locality in (a
`BTreeMap<AssetId, u64>`, say). The start set then can be a level's first cells.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Package layout.

### IO-21 Evict fetched range chunks under a budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | IO-17 | done |

**Goal.** Filed by the IO-17 design ruling. `RangedBytes` keeps every chunk it fetched for the
session, so a long browser session holds the whole package in the end. Evict chunks no parked or
in-flight read needs, least recently used first, under a budget declared in
`io-streaming.settings.ron` (not live until read), and show the held bytes against it on the IO
overlay. Cap the range fetches in flight too (review N2).

**Ship precondition** (`reviews/p4w-pr969-review.md` C2). This must land before a 3D web game
ships whose package is over about 1 GiB, and before VER-33's slice if that slice's package is.
wasm32 has at most 4 GiB of address space and Chrome caps a tab below that.

**Built.**
- `euc_io::ranged::RangedLimits { budget_bytes, max_fetches }` and `RangedBytes::with_limits`;
  `IoSettings::ranged_limits` from `io.web_chunk_budget_mb` (default 768, 64 to 3072 MB) and
  `io.web_fetches_in_flight` (default 8, 1 to 64), both live: the browser client reads them from
  the game's saved values (`PlayerSettingsDesc::game_values`) when it opens a ranged package.
- Chunks carry a last-use stamp; past the budget the least recently used chunks that no waiting
  read needs are dropped, when a chunk arrives and at each frame's end (`RangedBytes::end_frame`,
  from `Io::pump` through `Vfs::end_fetch_frame` and `MountSource::end_fetch_frame`). A read that
  got `IoError::Pending` keeps its range's chunks, past the budget if it must, until it reads
  them or for `WAIT_HOLD_FRAMES` (300) frames without asking again, so a cancelled read's hold
  runs out. A read whose chunks are all in copies them under one lock.
- At most `max_fetches` fetches are outstanding; `want` asks for the rest on a later call.
- `RangedStats` gains `bytes_budget` and `evictions`, `IoStats` `fetch_budget` and
  `fetch_evictions`, and the IO overlay's fetch line reads "x / y MB held, n dropped" with
  "OVER" past the budget.
- Tests (`euc_io` `tests/ranged.rs`): `chunks_past_the_budget_are_dropped_least_recently_used_first`
  (LRU, not first fetched; a dropped chunk fetched again; the overlay line),
  `a_waiting_read_keeps_its_chunks_and_fetches_are_capped` (a read of 5 chunks with a one-chunk
  budget and 2 fetches at once completes, at most 2 in flight), `a_cancelled_reads_hold_runs_out`;
  `saved_values_reach_the_scheduler_and_budgets` covers the settings.
- Provisional on: IO-17, APIPE-38, AUD-20 (all `done`).

**Follow-up.** This answers `reviews/p4w-pr987-postmerge-review.md`, F1 to F5.
- **F1.** `Content::fetch_start` fetches with `RangedBytes::prefetch`, which asks within the fetch cap, holds nothing, and reports a failed fetch.
  - With no start content, the start set is the package's chunks from `data_off` that fit `io.web_chunk_budget_mb`.
  - A named start set larger than the budget fails with an error that names the setting and both sizes.
  - Test: `a_web_client_start_set_is_its_paths_with_everything_they_need`, budget sections.
- **F2.**
  - `ready` registers its hold inside `want`'s lock, before any fetch starts (`want_and_wait`).
  - `PackageReader::stored_blocks` copies a ranged span with one `bytes_at` under one lock, then checks each block.
  - `read_range` reads its blocks through `stored_blocks` too, so a range is held and copied as one span. `read_block` and `read_block_into` are gone.
  - Test: `a_read_keeps_its_chunks_from_before_its_fetches_start`, with a fetcher that delivers inside `fetch` and a one-chunk budget.
- **F3.**
  - A failed fetch releases the read's hold (`take_failure`).
  - A block that fails its hash had already released its hold, because the span is copied before it is checked.
  - Test: `a_failed_read_stops_keeping_its_chunks`.
- **F4.** Tests `a_range_read_larger_than_the_budget_completes_and_lets_its_chunks_go` and `asking_for_a_chunk_that_is_in_marks_it_used`. Mutation pass, each mutant caught:
  - the release in `copy_in`: 4 tests fail;
  - the touch in `want`: 1 test fails;
  - holding in `ready`: 5 tests fail;
  - the release on a failed fetch: 1 test fails.
- **F5.**
  - Holds keep a per-chunk count (`held`).
  - `evict` walks the LRU only until enough bytes are freed, with no copy of the LRU and no rebuilt set.
  - The module spec's "Still to do" line is fixed.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 5: MARK; built in #987 (`07f29d45c`) and #991 (`abbbbfe24`), reviewed in `reviews/p4w-pr987-postmerge-review.md` and `reviews/p4w-pr991-review.md` (its conditions met); F1 to F5 recorded met in `reviews/batch56-ruling.md` B5, whose hold is cleared; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### IO-22 Signed per-block hashes for packages read over HTTP

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-17 | done |

**Goal.** Filed by the IO-17 review as a security ship-blocker (`reviews/p4w-pr969-review.md`
R1). A signed package's signature covers its tables and Merkle root, but the root is a hash over
every block's blake3, which a reader over HTTP never holds, and the only per-block value in the
tables is a 32-bit xxh3, which a forged block matched in 1.6 s. So
`Vfs::mount_package_ranged_verified` refuses today. Store each block's 32-byte blake3 (the
Merkle leaves) in a table before `data_off`, where the signature covers it. Check at mount that
the leaves hash to the signed root, and check each ranged block's blake3 against its leaf on
every read, a refetched one too. Then the verified ranged mount can mount.

This changes the package format and the signed message, which are cryptographic and protected:
a security plan is read and approved before code. It must land before any signed web package
ships, before `Content` mounts with a trusted key in a browser, before a package is served from
an origin other than the page's, and before web-play.md's "the package's signature check runs
either way" is claimed as met.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), IO-17;
`reviews/p4w-pr969-review.md` section 3.

**Built.** Under the security plan `reviews/io22-plan.md` and its ruling
`reviews/io22-plan-ruling.md` (C1 to C14).
- **Format.** The informational header flag bit 3, `FLAG_BLOCK_LEAVES`, says a block hash table
  follows the block table: `block_count` 32-byte leaves, each the blake3 of a block's stored
  bytes, at the fixed place `block_off + 24 × block_count`, with the path table right after it.
  No header field is added, so a build before IO-22 reads such a package, and checks its
  signature, as before. The Merkle root does not change: it is
  `blake3(field("euc.mpak merkle v1") || leaf 0 || ... || leaf n-1)`.
- **Parse.** The flag on v1, a table that runs into the path table, and counts that overflow
  are refused before anything is read (`Extents::check`). `PackageReader::build` hashes the
  leaves and refuses a table that does not make the header's root, for every package with the
  flag, signed or not.
- **Reads.** A reader with leaves checks each block's blake3 against its leaf on every read,
  after the xxh3 and before anything decodes the same bytes, whatever `io.verify_blocks` and the
  first-read bit say. A ranged block that fails drops its chunks, so the next read fetches it
  again. `verify_all` compares each block with its leaf too.
- **Mount.** `Vfs::mount_package_ranged_verified` refuses a package that is not signed or has no
  leaves ("re-cook it for web-client"). Otherwise it checks the signature from the tables the
  `RangedBytes` already holds and mounts; nothing is fetched first.
- **Cook.** Only the `web-client` cook writes leaves (`PackageWriter::set_block_leaves`), and
  only its build id gains a `block leaves` field. Every other package keeps its bytes (a fixed
  hash in `a_package_without_leaves_keeps_its_bytes`, the same on main) and its build id.
- **Tests.**
  - `package.rs`: the table's place and root, hostile tables (C2), a block whose xxh3 was
    rewritten failing its leaf before decode in every verify mode, and a reader that ignores
    bit 3 reading every asset and passing its signature check.
  - `tests/ranged.rs`: a signed package with leaves mounting verified and reading over HTTP
    with nothing fetched to mount; refusals for unsigned, no leaves, a changed leaf, a changed
    leaf and root, bit 3 cleared, and another key; a forged block with a matching xxh3 refused
    and fetched again on every read.
  - Mutants of the per-read check, the open check, the leaf refusal, the signature check, the
    `verify_all` leaf comparison and a first-read-only leaf check each fail a test. Removing
    the mount's own unsigned refusal changes nothing, since the signature check refuses an
    unsigned package too.
- **Not in this WP.** `Content` still mounts without a trusted key, so web-play.md's "the
  signature check runs either way" is not met yet. The WPs the ruling's C13 asks for are below.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 6: MARK; built in #993 (`313d0995f`) and #1020's follow-ups (`180c614bf`), reviewed in `reviews/p4w-pr993-review.md`, `reviews/p4w-pr993-addendum.md` and `reviews/p4w-pr993-postmerge.md`, under `reviews/io22-plan-ruling.md` (its conditions met); its conditions recorded met in `reviews/done-sweep/batch-p4w-1020-ruling.md` row 8, whose hold is cleared; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### IO-23 The signed message covers every header byte

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | IO-03 | done |

**Scope.** Filed by the IO-22 ruling (`reviews/io22-plan-ruling.md` C13 i). The signed message
hashes the header as `to_bytes` re-serialises it, so header bytes past the last field this build
knows (198 to 4096) are not signed: harmless while nothing reads them, a trap for the next header
field. Either hash the raw `0..4096` with the signature zeroed and `FLAG_SIGNED` set (the same
message for every honest package, so existing signatures stay valid), or have `parse` refuse
non-zero bytes past the last known field. Land it before any header field is added. The milestone is provisional (the
plan needs one): a person sets it.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Data formats.

**Ruling (Decision Maker for Ollie, 2026-12-18).** Option A: hash the header bytes the reader
parsed, with `FLAG_SIGNED` set and the signature zeroed, and have `sign_package` keep every other
header byte. No separate security plan: the change keeps the message identical for honest
packages, changes no format and only narrows what verifies, so the ruling plus an adversarial
review of the PR is enough. Option B (refuse non-zero reserved bytes) is not added: it would
make every older build refuse a package with a future informational header field. P5 confirmed as
the milestone. Conditions: hash exactly the bytes parse read, never a re-read of the file; a
named constant for the end of the known fields; tests that a changed byte at 198 and 4095
refuses (in memory, on disk, over HTTP), that signatures recorded before the change still
verify, that signing keeps a reserved byte and unknown informational flags and signing twice
verifies, and that the old message fails at least one test; the docs below.

**Built.**
- `package::HEADER_FIELDS_END` (198). `PackageHeader::reserved` keeps bytes 198..4096 as parsed;
  `to_bytes` writes them back, so a header round-trips byte for byte. Writers leave it empty
  (zero).
- `signing::message` is unchanged in shape: it re-serialises the parsed header, which now carries
  its reserved bytes, so the hash covers all 4096 header bytes. No reader reads the header from the
  file again to sign or verify. `sign_package` writes the parsed header back with only the flag
  and signature changed.
- Tests: `the_header_round_trips_its_reserved_bytes` (`package.rs`);
  `a_reserved_header_byte_is_covered_by_the_signature`,
  `packages_signed_before_io23_keep_their_signatures` (signatures of a plain, a range-chunked and
  a block-leaves package recorded on main before the change),
  `signing_keeps_reserved_bytes_and_unknown_flags` (`tests/signing.rs`);
  `a_changed_reserved_header_byte_refuses_the_verified_mount_over_http` (`tests/ranged.rs`).
  With the old `PackageHeader` (no reserved bytes) two of them fail and the golden one passes.
- Not covered: a v1 golden (the writer writes only v2); v1 headers share the same layout, so the
  same identity holds. The tables at `4096..data_off` of a file mount are read once at open and
  once again when the signature is checked; that gap predates IO-23 and is noted for IO-25.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1107. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### IO-24 Pin the expected build and serve content at versioned URLs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-22, IO-23, IO-25 | done |

**Scope.** Filed by the IO-22 ruling (C13 ii). A signature proves who made a package, not that it
is the one this client expects: an older, validly signed package can be served in its place
(rollback), and a CDN mid-deploy can mix chunks from two builds. The client pins the expected
`build_id` or Merkle root baked into its wasm, and a web release serves content at versioned URLs.
The milestone is provisional (the plan needs one): a person sets it.

**Ruling (Decision Maker for Ollie, 2026-12-19, `reviews/io24-ruling.md`).** P5 and M confirmed;
depends on IO-22, IO-23 and IO-25, and is not marked `done` before they are. No separate security
plan: the ruling and an adversarial review of the PR, which lists every route from the page to a
mounted package (ranged; whole fetch after a 200; whole fetch of a package without range chunks;
each content variant) and confirms each checks the pin before any block is read or any chunk
past the tables is fetched. The pin is the package digest, `blake3(field("euc.mpak digest v1")
|| signed prefix || merkle root)`, not `build_id` (anyone can write one) and not the bare root
(it leaves out the tables). It lives in the release page, not the wasm (amending the scope: same
trust, no rebuild of the wasm for a content-only release, variants pinned without plumbing), in
`<meta name="euc-content-digests">`. A mismatch stops loading in any build, with no fallback of
any kind; a page without the meta loads unpinned with one warning, and no switch turns pinning
off. PKG-24's content-hashed names are the versioned URLs (no `content/<build_id>/` folders);
`_headers` is unchanged; `If-Range` is rejected. Every later 206 must keep the total length.
Native installs are not pinned here (the patcher's rollback hole is PKG-33). No settings.
Follow-ups filed: IO-37, PKG-33, PKG-34.

**Built.**
- `euc_io`: `PackageDigest` (`to_hex`, `from_hex` refusing any other length, uppercase or other
  characters, `Display`); `PackageReader::digest` (from the signed prefix taken at open, now for
  every package with leaves; a package without leaves is refused, "re-cook it") and `check_pin`;
  `IoError::WrongPackage { package, expected, found, build_id }`; `RangedBytes::with_pin` and
  `pin`, checked by `PackageReader::from_ranged` after the leaves and before it returns, from the
  tables held.
- `euc_client` (`content.rs`, re-exported at the crate root): `CONTENT_DIGESTS_META`,
  `parse_content_digests`, `content_pin`, `pinned_memory`, and the crate's `check_range_answer`.
  `web::with_content` takes the pin for the URL `chosen_package` picked and hands it to
  `RangedBytes::with_pin` on the ranged route and to `pinned_memory` on both whole-fetch routes;
  a pinned failure, a malformed meta or a meta without the URL ends loading through `fail`, with
  no other route, URL or variant tried; success logs `euc: content pinned <16 hex> (build ...)`,
  and a page without the meta logs one warning. `fetch_range` and `WebFetcher` check every 206
  after the first keeps the length the tables' answer gave.
- `euc_package` (`web.rs`): `CONTENT_DIGESTS_META`; `pack_web` opens each package it ships,
  refuses one that does not open, has no leaves ("re-cook it for web-client") or fails
  `verify_all`, before anything is written; writes the digests meta (one entry a URL, replacing
  any the site's page had) and records each package's path, digest and build id in
  `WebRelease::packages`, which `report()` prints.
- `xtask`: `xtask web` pins the dev page's `content.mpak` and `content-etc2.mpak` when they have
  leaves, else prints why it does not; the 2D fixture's packages carry leaves. The browser smoke
  checks the page logs its pin, pins the ranged package it serves, and stops with the
  `WrongPackage` text on a wrong pin, fetched whole and over HTTP. `check_page` (and the
  no-browser site check) checks a page's pins when it has the meta: every named package pinned,
  each pin the file's digest; a page naming packages without the meta gets a warning line.
- Tests: `euc_io` `a_package_digest_is_64_lowercase_hex_digits`,
  `every_header_and_table_byte_changes_the_digest`, `a_package_without_leaves_cannot_be_pinned`,
  `the_pin_check_names_both_digests_and_the_build` (`package.rs`);
  `the_digest_is_the_same_before_and_after_signing` (`tests/signing.rs`);
  `a_pinned_page_refuses_an_older_signed_release_on_every_route` (HTTP with zero fetches, memory,
  the verified mount with the right key; unpinned, the older release mounts),
  `a_package_without_leaves_cannot_be_pinned_over_http`,
  `chunks_from_another_build_fail_at_every_read` (`tests/ranged.rs`). `euc_client`
  `the_pages_digests_read_and_a_malformed_meta_is_refused`,
  `a_page_that_pins_must_pin_the_package_it_loads`,
  `a_whole_package_mounts_only_when_it_is_the_pinned_one`,
  `a_range_answer_must_keep_the_length_and_the_range`. `euc_package`
  `the_page_pins_each_package_it_ships` (one package; BC plus ETC2; the cook's package and the
  shipped file give the page's digest; the report), and
  `a_package_the_release_cannot_pin_is_refused_before_anything_is_written`; the existing
  `a_web_release_is_the_same_bytes_twice` passes. `xtask`
  `a_game_pages_package_pins_are_checked`, `the_dev_page_pins_its_packages_when_they_have_leaves`,
  `a_wrong_pin_must_stop_the_page_and_say_so`.
- Mutants, each run and failing a test: the pin check dropped from `from_ranged` (the rollback
  test and the no-leaves test over HTTP); the header left out of the hash (the sweep); the
  tables, or the tables, leaves and paths, left out (the sweep); `digest` accepting a package
  without leaves (a package signed before IO-22, whose signed prefix is taken, in
  `a_package_without_leaves_cannot_be_pinned`). `content_pin` giving `None` with the meta
  present fails `a_page_that_pins_must_pin_the_package_it_loads` by construction.
- Smoke: `xtask web --smoke` (Chromium 1243, SwiftShader) passed: the dev page pinned and
  played on WebGPU and WebGL2, the ranged package pinned three ways, and a wrong pin stopped
  the page with the `WrongPackage` text fetched whole and over HTTP; the screenshot matched
  the golden. `xtask web --smoke --package`: the release page pinned and played on WebGPU, and
  its digest is the dev page's; the run then stops at `check_precompressed` ("content.<hash>.mpak
  has a precompressed file beside it but came over the wire as 4096 of 4096 bytes": the
  client's first `Range` request for the header), which fails the same way on main at
  `ff383f20d`, so the release's GL run and negative cases did not run there. `--smoke
  --no-browser`, dev and `--package`, passed with the pins checked.
- Fixed after IO-24 (2026-12-21): `check_precompressed` held the client's range request for the
  package's header to the precompressed copy, but a range is of the file itself (IO-17). It now
  skips answers with status 206 and still requires every whole file to arrive compressed.
  `xtask web --smoke --package` passes on WebGPU and WebGL2, with the release's missing-package,
  ranged and wrong-pin cases.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), threat model and Data formats.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. Its blockers are cleared and the adversarial route review passes. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### IO-25 Block leaves in every signed cook, lazy verified file mounts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-22, IO-23 | done |

**Scope.** Filed by the IO-22 ruling (C13 iii). Every signed package carries the block hash table, not only `web-client` cooks, so a desktop or console verified mount checks blocks as it
reads them instead of hashing the whole file at mount (`verify_all`); patch deltas and a
DirectStorage path can use the leaves too. Decide the time-of-check to time-of-use gap of a local
file read under `FirstRead`, which a local writer could swap after the first read. The milestone is provisional (the
plan needs one): a person sets it.

**Ruling (Decision Maker for Ollie, 2026-12-18, `reviews/io25-ruling.md`).** Every release cook
writes leaves; `sign_package` refuses a package without them; verified file and memory mounts
refuse one without them ("re-cook it"), check the signature and skip `verify_all`, relying on the
per-read leaf check. The reader keeps the digest of the header and tables it parsed, and the
signature check uses it, never a re-read (the gap was real: forged tables parsed, genuine ones put
back before the check, passed). No separate security plan: the ruling and an adversarial review
of the PR, which lists every path from a mounted package to decoded bytes. P5 confirmed; IO-23
lands first. Patch deltas and DirectStorage use of the leaves are filed as IO-35 and IO-36.

**Built.**
- Cook: `release_layout` sets `block_leaves: true` on every target. `PackageWriter`'s default is
  unchanged (`a_package_without_leaves_keeps_its_bytes` keeps its hash).
- `sign_package` opens the package with `PackageReader::open_to_sign` and refuses one without
  leaves. `Vfs::mount_reader_verified` refuses unsigned, then no leaves, then checks the
  signature; it no longer calls `verify_all`.
- `PackageReader::signed_prefix`: the blake3 of the header (signed flag set, signature zeroed)
  and `HEADER_SIZE..data_off`, built at open from the table bytes the reader parsed and the
  padding between them (read in 1 MiB pieces), for every signed package and for the signer;
  `signing::message` uses it. The four constructors (file, memory, tables, ranged) take it.
- Every path from a mounted package to decoded bytes goes through `stored_blocks` or
  `stored_block` and so `check_block`, which checks the leaf on every read for a package with
  leaves: `read_level`, `read_range`, `read_range_stored` (the decode stage's stored reads, which
  `PackageMount` serves) and the ranged reads. A memory source's blocks are borrowed from an
  immutable buffer; a file's and a ranged source's are copied before the check. Dictionaries are
  read at open and covered by the signed digest. `verify_all` compares each block with its leaf
  too.
- Tests: `a_file_swapped_after_open_is_refused` (fails with the old re-read in `message`),
  `a_block_changed_after_mount_is_refused_at_every_read`,
  `a_package_without_leaves_is_not_signed_or_mounted_verified` (file, memory, sign),
  `tampered_block_refuses_mount` and `a_package_in_memory_mounts_only_when_its_signature_checks`
  (a changed block now mounts and fails its read, at every read: the mount reads no block),
  `tampered_compressed_block_refuses_mount` (likewise; a rewritten xxh3 is in the signed block
  table and fails the signature), `packages_signed_before_io23_keep_their_signatures` (the
  recorded signatures still verify; signing a package without leaves is refused),
  `the_web_client_cooks_bc_and_opus_in_range_chunks` (pc-client and pc-server packages carry
  leaves). Packaging's fixtures write leaves as a release cook does.
- Measured: a 64 MiB zstd-3 level read again from memory under `FirstRead`, one thread, on a
  4-core container with a build running: about 640 MB/s with leaves, 975 MB/s without. No
  budget covers it; the module's sustained need is 50 to 90 MB/s a source.
- Not done: no console target exists in the cook's presets, so the second target checked is
  `pc-server`. Mutants of the per-read leaf check and the no-leaves refusals are caught by the
  IO-22 tests and the new refusal test; the post-sign `verify_all` is in `sign_package`
  (unchanged) and `verify_install`, and is covered by `a_corrupt_package_is_not_signed`.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Data formats.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1108. IO-23 is done with it. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### IO-35 Patch deltas use the block leaves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | IO-25, IO-09 | todo |

**Scope.** Filed by the IO-25 ruling. A patch compares an installed package's blocks with a new
one's by their leaves, so unchanged blocks are kept without reading or hashing them again, and a
patched package is checked block by block against its signed leaves.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Data formats.

### IO-36 DirectStorage reads check the block leaves

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | IO-25, IO-08 | todo |

**Scope.** Filed by the IO-25 ruling. When the DirectStorage backend lands (IO-08), a verified
mount checks each block it decodes against its signed leaf, on bytes copied out of any buffer a
writer can still change, as the portable path does.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Data formats.

### IO-37 `Content` mounts with a trusted key on every route

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | IO-22, IO-24, IO-25, PKG-24 | review |

**Goal.** A release carries its content key, compiled in by the tool that signs its package, and
`Content` mounts only the package signed with it on every route, the page's pin checked as well;
a refusal is a load error. An unverified mount never shadows a verified package, except a mod's
allowed ids. Ruling: `reviews/io37-ruling.md` (points 2 to 10 are the design, API and tests).

**Read first.** That ruling; `reviews/io24-ruling.md`; the module spec's threat model and mount
stack; `euc_io` `lib.rs` and `signing.rs`; `Content::open_on`; `euc_client` `web.rs`;
`euc_package` `pack.rs` and `web.rs`; `xtask/src/web.rs`.

**Tests, Done when, Review.** Ruling points 10 and 11.

**Built.**
- `euc_io`: `Vfs::mount_verified`, which the three `mount_package_*verified` calls now use;
  `IoError::Untrusted` with `SignatureFault`; `VerifyingKey::id`; `MountInfo::verified`; the shadow
  rule, by id in `resolve_index` and by path in `path_order`, from trust only `Vfs` records.
  `io_mounts` is version 2.
- `euc_asset_pipeline`: `Content::open_trusted`; a folder is refused; the signature is checked
  before the `.mreg` is read.
- `euc_client`: `ContentKey`, `content_key!()` and `ClientDesc::content_key`; `ranged_package` and
  `pinned_memory` check the pin, then the signature. The console says `euc: content signed by <key
  id> (build ...)`, or that the build carries no key.
- `euc_package`: `content_key.rs` (the variable's format, the scan of a program, `content-key` and
  `sign-content`); `pack` and `pack_web` refuse a program whose key is not the one its packages are
  signed with. The scan takes the 64 digits after the prefix whatever follows them, since strings
  in a program are packed with no gap.
- `xtask web --key`, which needs `--content`; the smoke signs its fixture with a key it derives at
  run time, and checks that an unsigned package and one signed with another key each stop the
  page, whole and over HTTP. The new-game scaffold has the `content_key!()` line.
- The 2D fixture's wasm grew from 9891.7 to 9963.0 KiB, and from 6565.3 to 6629.1 KiB after
  binaryen 123's `wasm-opt -Oz` (1730.1 to 1753.7 KiB with brotli). The key survives `wasm-opt`: the
  release smoke passes with it.
- The ruling's seven mutants each fail a test; the one in `ranged_package` fails the browser smoke.

Follow-up filed: IO-40.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), threat model and VFS mount stack.

### IO-40 The registry beside a package is checked with it

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | IO-37 | todo |

**Scope.** Filed by the IO-37 ruling. A `.mreg` beside a package can redirect one asset id to
another and is trusted by its build id alone. Bind it to the signed package (its digest in a signed
asset, or a signature of its own), and refuse a mismatch when the build carries a key.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), threat model.

### IO-19 The io_uring ring keeps count of what a partial submit left

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | IO-07 | done |

**Goal.** Filed by the IO-07 done ruling (`reviews/done-sweep/batch34-ruling.md` F2; `reviews/done-sweep/retro-b34-prs.md` N5).
`Ring::reap(wait = true)` sets `unsubmitted = 0` after an `io_uring_enter` that may have consumed
fewer SQEs than it was asked to (`reads_uring.rs`, `reap`), and `submit` loops while `enter` returns
0. Either can leave a read's SQE unsubmitted while `wait_completions` blocks on it: a liveness issue
only, no memory is at risk. Subtract the count `enter` returns in `reap`, as `submit` does; treat a
0 return with SQEs pending as an error (`EAGAIN`-like) rather than looping; keep `ReadQueue`'s
contract unchanged.

**Tests.** A unit test of the bookkeeping through a seam that makes `enter` consume fewer than asked
(a `cfg(test)` hook), showing every read still completes; the parity, cancel and drop tests
unchanged. This changes `unsafe`-adjacent code in `euc_platform`, so a person reads it (module
spec, Human review required).

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), IO-07.

**Built.** In `reads_uring.rs`, `Ring::reap(wait = true)` subtracts the count its
`io_uring_enter` returns instead of setting `unsubmitted` to 0, and `Ring::submit` returns
`EAGAIN` when `enter` consumes no SQE while some are written, rather than looping. The kernel
does not wait after a partial submit, and the reap's own `submit` passes the rest, so
`ReadQueue::wait_completions` keeps its contract unchanged. The `write_sqe` SAFETY comment now
says why SQEs left by a partial submit cannot be overwritten (each slot has at most one SQE and
the ring has as many entries as slots). The seam is a `cfg(test)` `submit_cap` that clamps what
`enter` is asked to submit, and a `cfg(test)` pointer to the kernel's SQ head. Three unit tests:
a waiting reap whose enter takes one of four SQEs keeps the other three counted (the count is
checked against the kernel's head) and all four reads complete with the right bytes; a submit
capped at three per enter consumes all eight; a submit the kernel takes none of is `EAGAIN`
with the count kept, and both reads complete once the cap is lifted. Against the old `reap`,
the first test fails with "the ring counts 0 SQEs unsubmitted; the kernel has 3". The parity,
cancel and drop tests (`tests/read_queue.rs`) are unchanged and pass. Changes `unsafe`-adjacent
code in `euc_platform`: a person reads it (module spec, Human review required).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a2-ruling.md` row 14: MARK; built in #960 (`69f82922b`), reviewed in `reviews/p4-batch957-965-security.md` §3 (the person read, approved) (its conditions met); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run), after the green full ci at `b9124849d` (`ci-logs/p4w/batch-ci-b9124849-full.log`). Every dependency is `done`.

### IO-26 Mesh LODs cooked into package levels

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-06 | done |

**Read first.** IO-06's Built paragraph (`LevelStreamer`, `StreamedAsset::detail_m`, the texture split in `write_release`); `euc_asset_format/src/texture_stream.rs`; `euc_asset_pipeline/src/mesh.rs` (`simplify_mesh`, `encode_cooked_mesh`, `decode_cooked_mesh_with_meshlets`); `cook.rs` (the scene cook's mesh loop, `texture_levels`, `write_release`); `content.rs` (`cooked_scene`, `streamed_texture`); `collider.rs` (`ColliderAssetSettings::from_importer`, how importer settings read).

**Change.** New `euc_asset_pipeline/src/mesh_lod.rs` (the settings, the LOD set and level records, the split); `mesh.rs` (a cooked mesh's bytes may be a LOD set or a level: the decoders read the mesh inside); `cook.rs` (the scene cook makes LODs where the `.meta` asks; `write_release` splits a LOD set into package levels; the build id names it); `content.rs` (`cooked_scene` reads a split mesh's finest level; `Content::streamed_mesh` and `StreamedMesh`); `lib.rs` exports; the asset-pipeline guide page if it lists importer options.

**API.** Decided here (the Scope's three questions, under the standing instruction; a person confirms): **Importer option**: `lods` (Int 0 to 6, default 0) and `lod_ratio` (Float 0.1 to 0.9, default 0.5) in a mesh source's `.meta`: LOD k keeps `ratio^k` of the triangles. **Error record**: each LOD's geometric error in metres in the mesh's space (`simplify_mesh`'s error times the mesh's extent), carried by every level so level 0 alone tells the streamer each level's detail; the finest level's error is 0. **Collider and meshlets**: the collider is cooked from the finest mesh only (physics wants the exact shape, and a collider does not stream); each LOD is a whole cooked mesh with meshlets of its own, so the meshlet path draws any level. Records: `MLDS` (the cook's artifact: every LOD with its error, coarsest first, the finest last) and `MLOD` (one package level: its index, every level's error, its mesh). `MeshLodSettings::from_importer`, `cook_mesh_lods(mesh, finest_bytes, settings) -> Vec<u8>`, `split_mesh_levels(bytes) -> Option<Vec<Vec<u8>>>`, `MeshLevel::{encode, decode}`, `mesh_level_errors(bytes)`; `Content::streamed_mesh(path) -> StreamedMesh { id, coarsest: MeshIr, errors_m }` with `StreamedMesh::asset(center, radius) -> Option<StreamedAsset>`.

**Steps.** Filed by IO-06. A mesh whose `.meta` asks for LODs cooks them with the pipeline's
`simplify_mesh` and stores them as package levels, coarsest first, each a whole cooked mesh with
its geometric error, so `LevelStreamer` streams them as it streams texture mips and
`Content` reads the finest whole. Decide the importer option, the error record and whether a
mesh's collider and meshlets follow its LODs.

**Tests.** `cook_tests.rs` `meshes_with_lods_cook_into_levels_that_stream`: a mesh with `lods: 2` cooks an `MLDS` whose decode is the finest mesh, and a release package of three levels, coarsest first with fewer triangles and falling errors; `Content::scene` reads the finest whole (the same mesh as a cook without LODs); `Content::streamed_mesh` gives level 0 and the errors, and a `LevelStreamer` brings the finer levels up close and drops them far away; a mesh without `lods` keeps its bytes and one level. `mesh_lod.rs` unit tests: the records round-trip and refuse hostile counts and truncation; bad `lods` and `lod_ratio` values are refused naming the key.

**Settings.** None: the LODs are a per-asset `.meta` option, not a module setting.

**Done when.** The tests above; `cargo test -p euc_asset_pipeline` and `-p euc_io`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** A package without LOD meshes keeps its bytes and build id; hostile level records error before allocating (module rule 1); the collider comes from the finest mesh; `MSH2` readers see a mesh whatever record holds it.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), IO-06;
[asset-pipeline.md](../../modules/assets/asset-pipeline.md).

**Built (review).** Decided under the standing instruction (a person confirms): the importer option is `lods` (0 to 6) with `lod_ratio` (0.1 to 0.9, default 0.5), LOD k keeping ratio^k of the triangles through `simplify_mesh` (`max_error` 1.0 and the count forced, so a LOD reaches its count); the error record is each level's geometric error in metres in the mesh's space (`simplify_mesh`'s error times the mesh's largest side), carried by every package level so level 0 alone gives the streamer every level's detail, the finest 0; the collider follows the finest mesh only, and each LOD is a whole cooked mesh with meshlets of its own. New `euc_asset_pipeline::mesh_lod` (`MeshLodSettings`, `cook_mesh_lods`, `MeshLevel`, `split_mesh_levels`, `mesh_level_errors`, `is_mesh_lod_record`); the cook's mesh artifact is an `MLDS` set when LODs were asked; `write_release` splits it into `MLOD` levels and names `mesh lods` in the build id only when a mesh splits; `decode_cooked_mesh` reads the mesh inside either record, so the impostor, cluster, HLOD and lighting cooks are unchanged; `Content::scene` asks for a split mesh's finest level (`request_finest`); `Content::streamed_scene_meshes` and `StreamedMesh::asset(center, radius, scale)`. Tests: `meshes_with_lods_cook_into_levels_that_stream` (the 2,048-triangle sheet with `lods: 2`: three levels coarsest first, at most 512 and 1,024 triangles below the finest, falling errors, the scene read whole is the finest and equal to a cook without LODs, a `LevelStreamer` brings all three in at 2 m and drops to one at 100 km, the plain package keeps one level and its bytes), `mesh_lod`'s `the_settings_read_and_refuse_bad_values` and `the_records_round_trip_and_refuse_hostile_bytes`; `cargo test -p euc_asset_pipeline` passes, clippy clean. Not in scope: the renderer drawing streamed LODs (IO-27's consumer), LODs for skinned meshes beyond what `simplify_mesh` keeps.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 4: MARK; built in #1074 (`5c1972d12`). Retro read in the ruling (no review was written for #1074's IO-26). Its three choices (`lods` and `lod_ratio` in the `.meta`, each level's geometric error in metres carried by every level, the collider from the finest mesh with meshlets per level) are confirmed by delegated review. `meshes_with_lods_cook_into_levels_that_stream` passes. Drawing the levels through the streamer is IO-30. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### IO-27 The client and renderer stream textures through the level streamer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-06 | done |

**Read first.** IO-06's Built paragraph (`LevelStreamer`, `StreamedTexture`, `texel_sizes`); IO-26's (`streamed_scene_meshes`, the LOD levels); `euc_io/src/streaming.rs` (the events, `add` replacing an asset, `remove`); `euc_asset_pipeline/src/content.rs` (`cooked_scene`, `fetch_texture`, `streamed_texture`); `euc_client/src/scene_spawn.rs` (`load_scene`, `spawn_scene`, `SceneInstance::despawn`, `rgba8`); `client.rs` (`render`, `draw`, the content `Client::new` opens); `euc_materials` (`MaterialRuntime::upload_texture_with` replacing a texture of the same name).

**Change.** `content.rs`: `cooked_scene` reads a split embedded texture whole (before, a cooked scene's large embedded textures came back as their mip tails), and a new `Content::streamed_scene(path) -> StreamedScene { scene, textures }` reads the same scene with each split texture's tail in place of the whole and its `StreamedTexture` beside it. New `euc_client/src/texture_stream.rs`: the client's `TextureStreaming` (a `LevelStreamer` over the content's IO service, each streamed texture's name, upload options, tail and held levels, and the bounds of the instances that draw it). `scene_spawn.rs`: `load_scene` reads `streamed_scene`, uploads a streamed texture's tail and records which nodes draw it; `spawn_scene` adds its textures to the streamer with the bounds of what it spawned; `SceneInstance::despawn` takes them back out. `client.rs`: `render` steps the streamer from the camera before it draws and uploads each texture again from the levels it holds. `lib.rs` exports; io-streaming spec, progress, the guide page on scenes if it names texture loading.

**API.** Decided here (under the standing instruction; a person confirms): **Where it lives**: the client owns one `LevelStreamer` (with the content's `io.stream_*` settings) and ticks it once a frame in `Client::render`, before drawing, with the camera as the one source (its position, its velocity from the last frame) and the view's height and `1 / tan(fov_y / 2)`. **Which textures**: a cooked scene's textures the release cook split (embedded or external); a folder's scene and one-level textures load whole as before. **Bounds and size**: a texture streams over the union of the bounding spheres of the spawned nodes whose materials sample it, with its world size the diameter of the largest one (one texture across one mesh); spawning the same scene again widens the sphere, despawning shrinks it, and the last despawn removes it from the streamer. **Upload**: a level arriving or dropping uploads the texture again under the same material name from `CookedTexture::from_stream_levels` of the levels held (RGBA8 formats; a float texture stays at its tail), so materials never rebind. `Client::texture_streaming() -> TextureStreamStats { textures, resident_levels, uploads, ... }` and `Client::streamed_texture_level(path, texture) -> Option<LevelState>` for tools and tests. **Feedback**: this WP feeds the streamer by distance only; the renderer's per-draw mip report (`report_feedback`), assets leaving with world-partition cells, and the simulator soak need the renderer's feedback pass and the cell streamer, and are left Still open for a person to file.

**Steps.** Filed by IO-06. The client keeps a `LevelStreamer` over its content's IO service,
fed by the camera and world partition's sources; a material's texture loads from
`Content::streamed_texture`, uploads again from `CookedTexture::from_stream_levels` as levels
arrive and drop, and reports the level its draws sampled (a mip computed per draw, or sampler
feedback where the adapter has it) through `report_feedback`. Streamed assets leave with their
cells. Measure the drive soak on the simulator.

**Tests.** `content.rs` / `cook_tests.rs`: a cooked scene with a 256px embedded texture split at `stream_tail_px` 128 reads whole through `Content::scene` (256 wide, every mip) and as its tail through `Content::streamed_scene`, with the texture's `StreamedTexture`. `euc_client/tests/texture_streaming.rs` (GPU, skips without an adapter): a client on that package spawns the scene; far away the texture holds one level, close up it brings the 256 mip in and uploads it again, far again it drops back to the tail; a despawn removes it from the streamer; a folder scene streams nothing. Unit tests in `texture_stream.rs`: the union sphere of several instances, and the world size.

**Settings.** None new: the streamer reads the existing `io.stream_*` settings through the content's `IoSettings`.

**Done when.** The tests above; `cargo test -p euc_asset_pipeline` and `-p euc_client --features world`; `cargo run -p xtask -- check-plan`; `cargo run -p xtask -- ci`.

**Review.** A package with no split textures loads and draws as before; no read blocks the frame (the streamer only polls); the material keeps its texture name through every upload; a despawned scene leaves nothing in the streamer.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), IO-06;
[renderer.md](../../modules/rendering/renderer.md).

**Built (review).** `Content::scene` now reads a cooked scene's split embedded textures whole (before, a large embedded texture came back as only its mip tail), and `Content::streamed_scene` reads the scene with each split texture as its tail and its `StreamedTexture` beside it. `euc_client`'s texture streaming (`texture_stream.rs`) keeps one `LevelStreamer` over the content's IO service with the `io.stream_*` defaults. `Client::spawn_scene` loads a scene's split textures (embedded, or external through `Content::streamed_texture`) at their tail, and each spawn registers, for each such texture, the bounding sphere of every node whose materials sample it; the texture streams over the union of those spheres, laid across the largest one's diameter, and moving or despawning the scene updates or releases them. `Client::render` steps the streamer from the camera (its position, and its velocity since the last frame) before it draws, and uploads a texture again under the same material name from `CookedTexture::from_stream_levels` whenever the levels it holds change, so materials never rebind; a texture no spawn draws leaves the streamer and goes back to its tail. `Client::texture_streaming` and `Client::streamed_texture_level` report it. A folder's scene and one-level textures load whole as before. Tests: `a_scene_reads_its_split_textures_whole_or_streamed`; `euc_client` `texture_streaming.rs` (far holds the tail and uploads nothing, 1.2 m brings the 256 mip in with one upload, far again drops it, a despawn removes it, a folder scene streams nothing) and the sphere unit tests. Filed (`reviews/p4-other-ai-prs-ruling.md` §5): the renderer's report of the mip each draw sampled (IO-28), textures leaving with world-partition cells (IO-29), mesh LODs drawn through the streamer (IO-30), the client building `io.stream_*` from the game's saved settings (IO-31), the drive soak on the simulator (IO-32), and a level uploaded alone within a per-frame budget (IO-33).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 5: MARK WITH FILING (IO-28 to IO-33); built in #1074 (`5c1972d12`). `reviews/p4-other-ai-prs-ruling.md` §5: CONFIRM WITH CONDITIONS (the streamer in the client, the union sphere and its world size, the upload again under the same material name, as interim choices). Condition 1 is written into the module spec's Implementation status by this marking; conditions 2 and 3 are filed as IO-28 to IO-33. `a_scene_reads_its_split_textures_whole_or_streamed` and `euc_client`'s `texture_streaming.rs` (lavapipe) pass. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### IO-28 The renderer reports the mip each draw sampled

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 2a), at done sweep 8
(`reviews/done-sweep/sweep8-ruling.md`). The client streams textures by distance only, over the
union of the bounding spheres of the instances that draw each texture (IO-27). A texture shared by
many instances spread over a level gets a sphere the level's size with the camera inside it, so it
stays fully resident. `LevelStreamer::report_feedback` exists (IO-06), and nothing calls it.

**Scope.**
- A renderer feedback pass (or sampler feedback where the adapter has it) that reports, for each
  streamed texture, the finest mip its draws sampled in the frame, into `report_feedback`, at a
  bounded cost.
- Optional (the ruling's condition 4): `LevelStreamer` takes several bounds per asset and measures
  distance to the nearest one, the spec's "distance to nearest source".

**Tests.** A texture shared by instances spread over a large scene: with feedback, a view that sees
only far instances drops its finer mips, and one close instance in view brings them back.

**Done when.** The test above on lavapipe; `cargo test -p euc_io -p euc_client --features world`;
`cargo run -p xtask -- ci`.

**Review.** Rendering with io-streaming: the feedback pass's cost is measured and within its row.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (feedback);
[renderer.md](../../modules/rendering/renderer.md); IO-27.

### IO-29 Streamed textures leave with world-partition cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 2b), at done sweep 8.
A spawned scene's textures leave the client's streamer when the scene is despawned (IO-27), but a
cell that world partition streams out does not take its streamed assets with it.

**Scope.** A world-partition cell's streamed textures join the client's streamer when the cell
loads and leave it, with their levels, when the cell unloads (mesh LODs too, once IO-30 draws
them).

**Tests.** A cell that loads registers its texture; unloading the cell removes it from the
streamer and drops its levels.

**Done when.** The test above; `cargo test -p euc_client --features world`;
`cargo run -p xtask -- ci`.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md);
[world-partition.md](../../modules/world/world-partition.md); IO-27.

### IO-30 Mesh LODs drawn through the streamer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-26, IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 2c), at done sweep 8.
IO-26 cooks mesh LODs into package levels, and `Content::streamed_scene_meshes` gives level 0 and
every level's error, but no client draws a mesh's LODs through the `LevelStreamer`:
`Content::scene` reads the finest level whole.

**Scope.** The client registers a spawned scene's LOD meshes with its streamer, uploads each level
as it arrives, draws the finest level it holds, and frees a level when it drops.

**Tests.** A cooked scene with a `lods: 2` mesh: far away the client draws level 0; close up the
finer levels arrive and are drawn; far again they drop and their memory is freed.

**Done when.** The test above on lavapipe; `cargo test -p euc_client --features world`;
`cargo run -p xtask -- ci`.

**Review.** Rendering with io-streaming: a level swap never draws a missing mesh.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md);
[geometry.md](../../modules/rendering/geometry.md); IO-26, IO-27.

### IO-31 The client builds `io.stream_*` from the game's saved settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 2d), at done sweep 8.
The client's streamer runs on the `io.stream_*` defaults: its content opens with default
`IoSettings`, except a browser client's `io.web_*` (IO-21), so a game's saved `io.*` settings are
never read.

**Scope.** `Client::new` builds `IoSettings`, the stream settings among them, from the game's saved
settings, and the streamer takes a changed live setting on its next step. A setting the engine now
reads becomes `live: true` in `io-streaming.settings.ron`.

**Tests.** A client started with `io.stream_detail_pct` and `io.stream_max_requests` saved at
non-default values streams with them.

**Done when.** The test above; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (settings); IO-27.

### IO-32 The 300 km/h drive soak on the simulator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 2e), at done sweep 8.
IO-06 left the spec's 300 km/h soak to IO-27 and a world, and IO-27 left it open ("Measure the
drive soak on the simulator"): nothing yet drives the client's streamer against a slow device, and
the budget row "`Visible` deadline misses during 300 km/h drive soak" (`soak_drive_300`: 0 an hour,
hard limit 3 an hour, none over a frame) has no test.

**Scope.** `soak_drive_300`: a camera driven at 83 m/s along a fixed path over a synthetic streamed
world, with `euc_io`'s simulator standing in for the device (the spec's drive profiles), recording
the reads in flight, the levels resident against the levels wanted, every `Visible` deadline miss
and its length, and the memory against its budget.

**Tests.** `soak_drive_300` (ignored, release; a short form in the gate if it fits) against the
budget row.

**Done when.** The soak runs, its figures are recorded here and checked against the row (a miss
over the hard limit files a WP); `cargo run -p xtask -- ci`.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md) (benchmark and stress suites,
the budget row); IO-06, IO-27.

### IO-33 A texture's arriving level uploads alone, within a per-frame budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | IO-27 | todo |

**Goal.** Filed by `reviews/p4-other-ai-prs-ruling.md` §5 (IO-27, condition 3), at done sweep 8.
Whenever the levels a streamed texture holds change, the client rebuilds the whole held chain with
`CookedTexture::from_stream_levels` and uploads it again under the same material name on the
render thread: an allocation and a possible hitch on a large texture, and a burst of arrivals all
lands in one frame.

**Scope.**
- A streamed texture is allocated once with its full mip chain; an arriving level uploads only
  that level, and a min-LOD clamp (on the sampler or the view) holds sampling to the finest level
  held; a dropped level raises the clamp.
- A per-frame upload byte budget, declared as a setting, so a burst of arrivals spreads over
  frames, nearest first.

**Tests.** A 4096² texture's level change allocates nothing on the render thread and uploads only
that level's bytes, within the budget; a burst of arrivals over the budget spreads across frames;
materials keep their binding throughout.

**Done when.** The tests above on lavapipe; `cargo test -p euc_client --features world -p
euc_materials`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Renderer and materials, with io-streaming. A change to `euc_rhi` for the clamp is a
protected path and needs its sign-off.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md);
[materials-shaders.md](../../modules/rendering/materials-shaders.md); IO-27.

### IO-38 IO threads and decode jobs charge `MemTag::Streaming`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | KERN-37 | done |

**Goal.** Filed by the MEM-23 ruling. Streamed payload bytes are charged to `MemTag::Streaming`
("in flight, and resident under the IO residency budget"), not `Untagged`: `DECODE_REQUEST_JOB`
(`sched.rs`) and `DECODE_JOB` (`package.rs`) take `MemTag::Streaming`, and each IO thread runs its
body under `euc_memory::with_tag(MemTag::Streaming, ..)` and calls `flush_thread_counters` before it
exits, as the kernel's workers do. The stale "euc_memory has no IO tag yet" comments go.
`COMPRESS_JOB` is unchanged (the PR notes where it runs). No new tag; no change to `euc_memory`.
**Tests.** A test binary in `euc_io` with `EucAllocator` installed: reading a zstd package whose level
is past 64 KiB, decoded on a one-worker pool (flushed by a job on that worker) and on the IO threads
alone, raises `tag_stats(MemTag::Streaming).allocations`, and while the decoded level is held its
bytes are live under `Streaming` (large blocks carry their tag), not `Untagged`.
**Spec.** io-streaming.md (Implementation status); memory.md is unchanged.

**Ruling.** `reviews/mem23-ruling.md`, point 8 (Decision Maker, 2026-12-20): filed this WP, with the text above, which binds.

**Built.** `DECODE_REQUEST_JOB` (`euc.io.decode`, `sched.rs`) and `DECODE_JOB` (`euc.io.decode_blocks`, `package.rs`) take `MemTag::Streaming`. `DECODE_JOB` is also what `PackageReader::read_level_on` spawns for a caller that decodes a level on a pool itself, so those per-block jobs charge `Streaming` too. Each IO thread, after its PLAT-20 stack guard (whose allocations stay the thread's default `Untagged`), runs `io_thread` under `euc_memory::with_tag(MemTag::Streaming, ..)` and then calls `euc_memory::flush_thread_counters`. The two "euc_memory has no IO tag yet" comments are gone. `COMPRESS_JOB` keeps `Untagged`: it runs only in `PackageWriter::finish_on` (and the package-file writer that calls it), when a package is written by a cook or a tool, not while streaming; its comment now says so. Not changed: an inline service (`Io::inline`, IO-16, the browser build) has no IO threads and serves and decodes a read on the thread that waits for it, under that thread's tag. No change to `euc_memory`, no new tag, no setting.

Test: `euc_io/tests/streaming_tag.rs`, its own binary with `EucAllocator` installed and one test, `streamed_levels_are_charged_to_streaming`, so nothing else in the process charges `Streaming`. A zstd package holds one 1 MiB level (16 blocks). Read through an `Io` with one IO thread, first decoded on a one-worker pool (`decodes` 1, `io_thread_decodes` 0; the worker flushed by a job on it), then on the IO thread alone (`io_thread_decodes` 1), each read raises `tag_stats(MemTag::Streaming).allocations`; while the level is held, `Streaming`'s live bytes are up by at least ¾ MiB and `Untagged`'s by less than ¼ MiB; freeing it on the untagged test thread gives `Streaming` back at least ¾ MiB (a large block charges its own tag). Last, dropping the `Io` joins its IO thread and `Streaming`'s allocations rise: after its last flush the thread made a small allocation (the read's result list) that only its exit flush counts. Ignored under Miri (libzstd). Checked against the old code: with the decode jobs `Untagged`, or the IO thread untagged, the test fails at the first allocation check; without the exit flush it fails at the last check (3 runs out of 3). 100 runs in a row, and 30 pinned to one CPU, all passed.

MEM-23 re-measured (Linux container, dev profile, 2026-12-20; MEM-23's commands, the exact run in its own target directory): **96.7% after 2,000 ticks, 48.4% of live bytes on the wrong tag** (73.6% and 36.8% before IO-38). It is 23.6% at tick 100, 54.9% at 1,000 and 96.7% at 2,000, still rising (mean of the growing series 57.0%); the all-tag totals of the two runs differ by at most 7 KB in 19 MB. At tick 2,000 the normal build has `World` −7.1 MB, `Streaming` +9.4 MB and `Untagged` −2.2 MB. The `World` part is the drift MEM-23 measured, the same 7.1 MB, now against `Streaming` instead of `Untagged`, as the ruling expected (named, not reduced). The other 2.2 MB is a second handoff that was hidden while both its sides were `Untagged`: blocks made under `Streaming` and freed or resized under `Untagged`. It builds up in the first ~100 ticks in doubling steps (about 35, 35, 70, 139 and 278 KB at ticks 4, 5, 6, 8 and 12, measured with a sample every tick), then stays nearly flat (−2.22 MB at tick 100, −2.25 MB at 2,000). It comes from the decode jobs' tag, not the IO threads': with only the IO threads left untagged it is still −2.2 MB (94.7% at worst). Which untagged code frees or grows those blocks is not identified; the doubling looks like a growing buffer. So the figure rises rather than staying the same, and since it is the same mechanism (producer and consumer tags that differ) it changes nothing for MEM-24. In the test's module docs, "decode jobs are `Untagged` until IO-38" and the control (`EUC_MEM23_TICK_TAG=Untagged`) now say that the decode jobs and IO threads charge `Streaming` and that the control is `EUC_MEM23_TICK_TAG=Streaming`; the IO threads flush only when they exit, after the last sample, so `LAG_BYTES` stands (they now count only `Streaming`). That control is no longer near 0: 23.7% at worst, flat from tick 100 (23.2% at 2,000), all of it the 2.2 MB between `Untagged` and `Streaming`, so it still shows that the `World` drift is zero when the tick and the decode share a tag, but not that the whole error is. The memory spec's MEM-23 paragraph said today's engine "decodes under `Untagged`"; that one sentence now says it decodes under `Streaming` since IO-38 and points here (the WP says memory.md is unchanged; this is a status sentence, not a design change), and MEM-23's Built gets one sentence that points here.

Checks (from `engine/`): `cargo test -p euc_io`, `-p euc_memory` and `-p euc_world`; `cargo clippy -p euc_io -p euc_world --all-targets -- -D warnings`; `cargo fmt --all --check`; `xtask check-plan`, `check-settings`, `check-deps`, `check-server`, `check-code-pins`. Not run: the full `xtask ci`, Miri, Windows and macOS.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1129. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### IO-39 A budget row for the World category

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | TILE-19 | review |

**Scope.** Filed by `reviews/p5/batch1-questions-ruling.md` (point 5). `World` is the only residency
category whose budget no setting reaches: it always takes its 5% share of `io.streaming_pool_mb`. Add
`io.budget_world_mb` (0 takes the share), live and shaped like `io.budget_misc_mb`, and map it in
`IoSettings::budget_key`. Test the override and the default. `docs/guide/big-maps.md` says to set it
above `tile.stream_budget_mb` plus the other world assets on small pools.

**Spec.** [io-streaming.md](../../modules/assets/io-streaming.md), Residency; TILE-19.

**Goal.** A game with a small streaming pool can give the world category the memory its streamed
maps need.

**Read first.** `reviews/p5/batch1-questions-ruling.md` point 5; `euc_io/src/settings.rs`
(`budget_key`, `from_values`, `budgets`); `euc_io/src/residency.rs` (`default_share_pct`).

**Change.** `euc_io/src/settings.rs`; `io-streaming.settings.ron`; the module spec, `progress.md`
and `docs/guide/big-maps.md`.

**API.** `IoSettings::budget_key(StreamCategory) -> &'static str`: with `World` mapped, every
category has a key, so the `Option` goes.

**Tests.** `every_category_takes_its_budget_setting`: the pool's share by default and at 0; every
key, `World`'s among them, moves its own category's budget and no other.

**Settings.** `io.budget_world_mb` (Int 0 to 65536, default 0, MB, Game, phase 5, live).

**Done when.** `cargo test -p euc_io`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask
-- ci`.

**Built (review).** As above. `budget_key` had no caller outside `settings.rs`. The guide's
figures: the smallest pool (256 MB) gives `World` 12.8 MB (5%), below
`tile.stream_budget_mb`'s default of 32; at the defaults a pool of 640 MB is where the share
reaches 32 MB, before `tile.stream_edits_mb` and other world assets.

Provisional on: TILE-19 (`review`).

Still open: like the other category budgets, it reaches a game only where the game builds
`IoSettings` from its saved values; the client opens its content with the defaults until IO-31.

## Module rules for implementers

1. Hostile package headers error before anything is allocated.
2. `Critical` reads keep their reserve; nothing starves them.
3. The request model (priority, deadline, level) stays stable; consumers never see backend details.
4. DirectStorage is not a dependency until a person decides its licence. zstd is used only through
   `euc_compress`, at the pinned versions.
