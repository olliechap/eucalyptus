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
  (IO-03, review).
- `Io`: worker-thread reads, five priorities, deadlines, aging, critical reserve, cancellation.
  `.mpak` v2 with xxh3 block hashes and a blake3 Merkle root over the stored blocks. `Vfs` mount stack. `ResidencyManager`
  with per-category budgets and pressure.
- IO-05 (review): `.mpak` v2 compresses blocks with zstd through the new L0 crate `euc_compress`
  (libzstd 1.5.7, BSD-3-Clause), with a raw fallback, per-type dictionaries and decoding on kernel
  jobs when a job system is supplied (`read_level_on`, `PackageMount::with_jobs`); v1 still
  mounts. The cook writes at `io.zstd_level` (default 9). `Content` and `Io` pass no job system
  yet, so game reads still decode on the IO thread (IO-12).
- **Missing:** dictionary training, LZ4, GPU decompression and DirectStorage (licence open),
  io_uring/IOCP adapters, patch and DLC packages, drawing the overlay, streaming by distance.
  Settings: 20 keys, 16 live (`io.gpu_decompress`, `io.residency_tick_ms`, `io.simulate_device`
  and `io.overlay` are unread).
- IO-02 (review): adjacent byte ranges within `io.coalesce_gap_kb` share one device read, and
  prefetch reads are held to `io.prefetch_bandwidth_pct` beside more urgent reads.
- IO-04 (review): read-only `io_stats`, `io_residency`, `io_misses`, `io_mounts` and `io_overlay`
  tools in `euc_engine_mcp`, and `IoOverlay`, the overlay's streaming page as data. `io.overlay` is
  session scope, so like `io.simulate_device` it cannot be live.
- IO-01 (review): `sim.rs` has the `ReadBackend` seam (`Io::with_backend`), `SimulatedDevice` with
  the five `io.simulate_device` presets and `SimulatedBackend` on a logical `SimClock`.
  `io.simulate_device` is session scope, which the settings check never lets be live, so it stays
  without `live: true` though presets are read by value.

## Work packages

### IO-01 Device simulator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** A simulated device with latency, throughput and queue depth makes scheduler and streaming
tests deterministic without real disks.

**API.** `pub struct SimulatedDevice { pub latency_us: u32, pub mb_per_s: u32, pub queue_depth: u32 }`
and `Io::with_backend(Box<dyn ReadBackend>)`, where `ReadBackend` is the existing internal seam made
public (or new if there is none).

**Tests.** `simulated_device_throughput_matches_model` (logical clock, not wall time).

**Settings.** `io.simulate_device` live.

**Done when.** `cargo test -p euc_io`; `cargo run -p xtask -- ci`.

**Review.** Simulator runs on a logical clock; tests never sleep.

### IO-02 Read coalescing and prefetch bandwidth limit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | IO-01 | review |

**Goal.** Adjacent reads within `io.coalesce_gap_kb` merge into one device read, and prefetch reads
never take more than `io.prefetch_bandwidth_pct` of measured throughput.

**Tests.** `adjacent_reads_coalesce`, `gap_over_limit_does_not_coalesce`,
`prefetch_capped_under_contention` (on IO-01's simulator); the existing scheduler property tests pass.

**Settings.** Both keys live.

**Done when.** `cargo test -p euc_io`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Coalescing never delays a `Critical` read past its deadline.

### IO-03 Package signing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### IO-04 IO agent surface and overlay data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | IO-02 | review |

**Goal.** Agents read queue state, residency by category and recent misses (`io.*` tools), and
diagnostics' overlay (DIAG-06) has an IO page model.

**Tests.** Contract tests per tool; `overlay_model_lists_categories`.

**Settings.** `io.overlay` live.

**Done when.** `cargo test -p euc_io -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Read-only tools only.

### IO-05 Block compression

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | IO-02 | review |

**Goal.** `.mpak` blocks compress with zstd (format v2), decoding in parallel on kernel jobs.

**Steps.** Licence decided (BSD-3-Clause, `euc_compress`; decision record
`reviews/io05-zstd-decision.md`). Add `euc_compress`, then add the format version, compress per
block, keep v1 readable.

**Tests.** `v1_and_v2_both_mount`, `compressed_round_trip`, decode throughput budget row.

**Done when.** `cargo test -p euc_io -p euc_asset_pipeline`; `cargo run -p xtask -- ci`.

**Review.** Hostile compressed blocks are bounded (decompressed size in the TOC is checked first).

### IO-06 Mip and LOD streaming by distance

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | IO-02, APIPE-01, REND-04 | todo |

**Scope.** Texture mips and mesh LODs stream in and out by screen size and distance, driven by the
renderer's feedback; `Content` stops reading whole assets for streamed categories.

**Spec.** Task slicing steps 8 and 11; [Evolution path](../../modules/assets/io-streaming.md#evolution-path) v2.

### IO-07 Native backends

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | IO-01 | todo |

**Scope.** Adapters over platform's `submit_reads` for io_uring and IOCP, with a parity test against
the fallback.

**Spec.** Task slicing step 9.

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
| P3a | S | — | review |

**Scope.** The `io_*` tools live in `euc_engine_mcp/src/io.rs` today. Move them into `euc_io`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

### IO-12 Decode stage for game reads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | IO-05 | todo |

**Scope.** IO-05 decodes a level's blocks as kernel jobs only when the caller supplies a job system
(`PackageReader::read_level_on`, or a `PackageMount` built `with_jobs`). `Content` and `Io` do not
pass one yet, so game reads of compressed packages still decode on the IO thread that read them.
Give `Io` and `Content` the engine's `JobSystem` so package mounts decode on jobs at streaming
priority, and make decoding its own stage: `io.max_in_flight_mb` counts stored bytes in flight and
decoded bytes awaiting a consumer separately, and admission checks a level's uncompressed size from
the TOC before it reads (IO-05 review ruling 2). Test that IO threads never decode with a job
system present, and point `bench_zstd_parallel` at the streaming path.

**Spec.** This module's Architecture ("IO threads ... doing no decoding") and Memory.

## Module rules for implementers

1. Hostile package headers error before anything is allocated.
2. `Critical` reads keep their reserve; nothing starves them.
3. The request model (priority, deadline, level) stays stable; consumers never see backend details.
4. DirectStorage is not a dependency until a person decides its licence. zstd is used only through
   `euc_compress`, at the pinned versions.
