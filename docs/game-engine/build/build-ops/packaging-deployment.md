# Packaging and deployment build spec (`euc_package`)

| | |
|---|---|
| Module spec | [build-ops/packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) |
| Crates | `euc_package` (L6, the `euc-package` binary; `xtask package`) |
| Level now | v1 partial: signed desktop archive, PC store pieces, FastCDC chunk store, PSO warm-up |
| Next level | `.mpak` roots in the manifest and the CI step (M1), lasting warm-up (P3a), server image (P3b), patches (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- 7,623 lines, 44 tests. `manifest.rs` (canonical RON `manifest.mpman`, blake3 per file, FastCDC
  chunks, `.mpak` mounts, `.mreg` hash, PSO payload, notices), `sign.rs` (detached ed25519; dev keys
  cannot sign shipping manifests; keys live outside the project), `pack.rs` (`Packager::pack`),
  `archive.rs` (deterministic zip), `verify.rs` (fail closed), `codesign.rs` (`signtool`/`codesign`
  only when its `EUC_*` variables are set), `notices.rs` (licence texts from `cargo metadata`),
  `chunk.rs` (`ChunkStore`, pinned FastCDC cut points), `plan.rs` (`PatchPlan`), `store.rs`
  (`Sideload`, `SteamPipe`, `FirstPartyDepot`; nothing uploads without `--upload` and variables set
  outside the repository), `warmup.rs` and `prewarm.rs` (`PsoWarmup`).
- PKG-01 (done): manifest format 2 records each `.mpak`'s Merkle root and whether it is signed
  (`mpak_roots`); `verify_install` checks a `.mpak` through its root, blocks and signature instead
  of its whole-file hash, and format 1 manifests still verify. `euc_io` is no longer behind `tools`.
- PKG-02 (done): a pipeline's `Package([...])` step runs `xtask package` under
  `build.pre_merge_timeout_min` (`PipelineStep::time_limit`), and `xtask ci --pipeline <file>`
  runs a pipeline other than `pre-merge.ron`. The engine MCP server's `package` surface has
  `package_pack` (`asset.write`: a sideload image and zip for this machine, signed with a dev key
  the server makes in memory on its first pack) and `package_verify` (`asset.read`: an image or an
  archive against that key). Nothing reads a key from the repository or uploads.
- PKG-04 (done): the warm-up lasts. The first launch's blocking walk writes the RHI's on-disk
  pipeline cache before it records done; every later launch starts a background boot walk
  (`BootWarmup`) that builds the payload's pipelines from that cache without blocking the first
  frame, with progress for a menu. `launch_install` picks the walk; `warm_pipelines` calls it.
- PKG-06 (done): patches. `PatchPlan` downloads in three phases (`Boot` with each `.mpak`'s
  tables, `CurrentCell` from a `PatchFocus` of new-image spans, `Rest`), and `apply::Patcher`
  downloads a phase, reads the new tables from what has arrived, rebuilds the new build beside
  the install, verifies it and swaps it in, resuming or rolling back after an interruption.
- PKG-07 (review): the release checklist report. `cert.rs` judges one built package by the
  checklists in `cert/`, `euc-verify`'s gate reports and a person's sign-offs for that build
  (`euc-package cert check` and `cert report`).
- **Missing:** a loading screen or menu that draws the warm-up progress, real signing and store upload (need a person with
  certificates and accounts), live patch, DLC, the mod packer, console
  targets with their checklist. Settings: 4
  keys, 2 live.

## Work packages

### PKG-01 Record `.mpak` Merkle roots in the manifest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | IO-03 | done |

**Goal.** The manifest records each `.mpak`'s Merkle root and signature from io-streaming, and
`verify_install` checks a package through its root instead of rehashing the whole file.

**Read first.** Module spec invariant 1 (`.mpak` bytes come only from `PackageFormat`); `euc_io`
`package.rs` and IO-03's `sign_package`; `manifest.rs`, `verify.rs`.

**Change.** `PackageManifest` gains `mpak_roots: Vec<MpakRoot { path, root: [u8; 32], signed: bool }>`
(manifest format version bump; old manifests still verify). Reuse IO-03's key handling.

**Tests.** `manifest_records_mpak_root`, `tampered_mpak_block_fails_verify_install`,
`old_manifest_still_verifies`; the end-to-end test still produces identical bytes twice.

**Done when.** `cargo test -p euc_package -p euc_io`; `cargo run -p xtask -- ci`.

**Review.** No second container format; nothing here writes `.mpak` bytes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B3; record `reviews/done-sweep/PKG-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PKG-02 `CiStep::Package` and an agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-08 | done |

**Goal.** A pipeline can run a sideload pack of a game as a step, and agents can run a pack and
verify an archive through `package_pack` and `package_verify` tools (with a dev key generated per
run).

**Tests.** A fixture pipeline with a package step; contract tests for the two tools.

**Done when.** `cargo test -p euc_package -p euc_build -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No tool uploads or uses a key from the repository; `package_pack` needs a write permission.

**Fixed in the done sweep** (`reviews/done-sweep/batch16-ruling-c.md` C2): `package_pack` took
`product` unchecked, so `"../../.."` or an absolute path sent the default `out` outside the
project, and the tool removed `out/image` there before packing. `product` must now be one plain
folder name (not empty, no `/` or `\`, not `.` or `..`), and `out` must be inside the project
before anything is removed. Tests: `a_product_cannot_leave_the_project` (a folder outside the
project survives), `packing_needs_asset_write` (a read-only grant is refused).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch16-ruling-c.md` C2 and the sign-offs, with the path fix in #555 (5646d2f0) cleared by the Decision Maker, merged as 90155bad; the qa-lead acceptance (delegated) of `engine/xtask/src/main.rs`'s `ci --pipeline`; BUILD-27 filed; record `reviews/done-sweep/PKG-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the fix was read at #555's head, merged as 90155bad). Every dependency is `done`.

### PKG-03 Server container image

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | BUILD-07, KERN-10 | done |

**Goal.** `euc-package --target linux-server` builds a dedicated server from the `server-ship`
profile into an OCI image descriptor (a Dockerfile-free layout: rootfs tarball, config JSON, the
manifest), running as a non-root user, recording `editor` and `tools` as off.

**Read first.** Module spec task slicing step 7 and invariant 5; BUILD-07's profiles; KERN-10's
server tick loop; online services' fleet needs (ONLN-05).

**Change.** `src/server_image.rs`; a `PlatformTarget::LinuxServer` variant. The base layer is a
minimal distroless-style root filesystem chosen by a person: the WP writes the descriptor and leaves
the base image reference as a setting for that person to fill.

**Tests.** `server_image_is_deterministic` (same inputs, same bytes), `server_image_has_no_client_crate`
(from the build's crate list), `runs_as_non_root` (config user is not 0).

**Done when.** `cargo test -p euc_package`; `cargo run -p xtask -- check-server`; `cargo run -p xtask -- ci`.

**Review.** A person reviews the base image and the non-root user before the first image is used.

**Built.** Under the plan review's rulings (`reviews/pkg03-plan-review.md`, Decision Maker,
2026-11-09; the base-image and user person checks taken, delegated):

- **Target.** No new variant: `--target linux-server` parses to `DedicatedServer` with this
  machine's CPU, and `linux-server-x86_64` or `linux-server-arm64` names one.
- **Layout.** `src/server_image.rs` writes an OCI image layout: `oci-layout`, `index.json`,
  `blobs/sha256/` (one uncompressed tar layer, the config, the manifest) and `images/server.json`.
  Deterministic: mtime 0, uid and gid 0, explicit modes, sorted entries, canonical JSON.
  Compression is in the spec's Still to do.
- **Digests.** `ServerImage.digest` stays the blake3 of the manifest bytes and `oci_digest` adds
  their sha256 (`sha2`, already in the workspace); the type change is a Resolution beside the
  spec's descriptor row.
- **User and command.** `65532:65532`; `Entrypoint ["/server/<bin>"]`, an empty `Cmd`;
  `<port>/udp` exposed and the `org.eucalyptus.health-port` label.
- **Base.** `package.server_base_image` (new, live, empty by default) empty means `FROM
  scratch`: the packer refuses a binary with `PT_INTERP` or `DT_NEEDED`. A named base goes in the
  `org.opencontainers.image.base.*` annotations with `needs_base: true`; assembly is in Still to
  do.
- **Proof.** Sides from `cargo metadata` over the `cargo tree` closure of the game's build with
  its resolved features; a `client` or `tool` crate or an `editor` or `tools` feature refuses the
  pack; `FeatureProof` in the labels and the descriptor.
- **Tests.** `tests/server_image.rs`: `server_image_is_deterministic`,
  `server_image_has_no_client_crate`, `the_closure_comes_from_cargo_tree_and_metadata`,
  `runs_as_non_root`, `the_entrypoint_names_the_packed_binary`,
  `a_static_binary_packs_and_a_dynamic_one_is_refused` (fixture ELFs, and the host's `/bin/sh`
  read as dynamic), `a_binary_for_the_wrong_arch_is_refused` (machine and type checked with or
  without a base, and a crafted header is truncated, never a panic; review C1 of #405), `the_base_image_setting_is_declared_and_read`,
  `linux_server_names_the_dedicated_server_target`.
- Person check (delegated, Decision Maker, 2026-11-09): base image and non-root user: met, reviews/pkg03-plan-review.md:8, :13; on main the user is 65532:65532 and the default base is scratch (tests/server_image.rs:242). A non-empty base named later is a new image, which needs its own review before it is used (`reviews/done-sweep/batch13-ruling-a.md` A6).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-a.md` A6, with the Review line's base-image and non-root user checks recorded (delegated); record `reviews/done-sweep/PKG-03.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### PKG-04 Warm-up that lasts past the first launch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-05 | done |

**Goal.** The first-launch warm-up writes the RHI's on-disk pipeline cache, later launches reuse it,
and a loading screen shows warm-up progress through the existing progress callback.

**Read first.** `warmup.rs`, `prewarm.rs`; RHI-05; `prewarm::warm_install_with`.

**Tests.** `second_launch_skips_compiled_pipelines`, `driver_change_reruns_warmup`,
`progress_reports_monotonic`.

**Done when.** `cargo test -p euc_package -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** The first-launch hitch gate on the reference GPU needs a person with that GPU; record it
as not run if none is available.

**Built.** The Decision Maker agent chose the walk for later launches (2026-10-25), since the
materials spec asks for install-time and background boot prewarm and zero uber-fallback frames
after boot: a blocking walk on every later launch would grow with the payload and has no driver
blob to speed it on D3D12 or Metal. `prewarm.rs` now has:

- The blocking walk (`warm_install`, `warm_install_with`). Its `PipelinePrewarm` hook's `finish`
  calls `PipelineCache::save_to_disk` when the device has a cache path, so the record says done
  only once the `.mpso` file is written. A device without a path keeps pipelines in memory.
- `launch_install`, which `warm_pipelines` calls: the blocking walk on a first launch, a driver
  change, a payload change or an interrupted run, and otherwise a `BootWarmup`. Both come back in
  `LaunchWarmup`.
- `BootWarmup` requests every entry through `PsoPrewarmer::request_entry` (new: a non-blocking
  `get_or_create` on the RHI's compile worker), so a run-time request for the same pipeline shares
  its handle. `progress()` counts the pipelines no longer pending and never goes down; `wait` and
  `is_finished` are for tests and tools.

Tests (`tests/prewarm.rs`): `second_launch_skips_compiled_pipelines` (the first launch walks 8
pipelines and writes the file; the second has no blocking walk, and its boot walk makes 8 disk hits,
no disk miss and no blocking compile, and a later request shares a handle), `driver_change_reruns_warmup`
(a record for another driver walks again, then the next launch boots), `progress_reports_monotonic`
(a walk stopped at 4 and resumed, and a polled boot walk). No test depends on timing: on lavapipe a
compile from the blob costs as much as a fresh one. The first-launch hitch gate on the reference GPU
was not run (no person with that GPU). No loading screen draws the progress yet: the client warms
before it has a swapchain, and it drops the boot walk's handle.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-22): the first-launch hitch gate on the reference GPU (real hardware with a vendor
  driver, not lavapipe). Package a game with its PSO payload from `euc-materials pso-payload`
  (`cargo run -p xtask -- package --game <crate> --out <dir> --key <file> --pso <dir>`) and start it
  with no pipeline cache on disk: the warm-up finishes before the first gameplay frame, and no frame
  in the first 60 s goes over 2× the frame budget because of a pipeline compile (packaging spec,
  Performance budgets). Start it again on the same driver: there is no blocking walk, the boot walk
  is served from the `.mpso` cache, and the same 60 s limit holds. No first-launch gate tool exists
  yet. The cache counters are `PipelineCacheStats` from `PipelineCache::stats` in
  `euc_rhi/src/pipeline.rs` (`blocking_compiles` for a compile that stalled, `disk_hits` and
  `disk_misses` for the cache), which nothing in a running game prints yet; `euc_materials`'
  `pso_cache_timing` example prints them. Frame times come from the frame metrics
  (`euc.frame.time_us`, the DIAG-06 frame page). Record the GPU, the driver, the counters and the
  worst frame here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A5, with its person check carried to VER-20 and PKG-19 filed; record `reviews/done-sweep/PKG-04.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### PKG-05 Real signing and store upload runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XS | PKG-01 | blocked: needs a person with signing certificates and store accounts |

**Scope.** Run code signing, notarisation and a store upload end to end with real credentials held by
a person, and record what changed in the module spec. No code is expected unless the real tools
disagree with the stand-ins.

**Moved.** From P3b to P5 on 2026-11-22 by Ollie: no game ships for a while, so the run waits for
the milestone that prepares a release, beside the certification reports (PKG-07).

**Spec.** Module spec Implementation status, "Still to do".

### PKG-06 Delta patches and the patch phase

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PKG-01 | done |

**Goal.** A client goes from its installed build to a new one by downloading only the chunks it
lacks, phase by phase (boot set, then its current cell, then the rest), and the delta applicator
rebuilds the new build beside the old one, verifies it and swaps it in. An interrupted download,
apply or swap resumes or rolls back, and the old build stays playable until the swap.

**Read first.** Module spec "What to build" steps 4 to 6, "Install image and patches", the
`PatchPlan` sketch and the patch rows of Performance budgets and Testing; `plan.rs`, `chunk.rs`,
`store.rs` (`FirstPartyDepot`, `install_from_depot`), `verify.rs`; io-streaming's
`PackageReader::level_span` and `PackageHeader::table_len`; world partition's `PayloadRecord`
(a cell's payloads are assets in a `.mpak`).

**Change.** Expanded from the outline (2026-12-11):

- `PatchPhase` gains `CurrentCell` between `Boot` and `Rest`. `Boot` also takes every `.mpak`'s
  header and tables, so a client can read where the new package keeps an asset before its data
  arrives; for that the manifest records `MpakRoot::table_len` (optional and left out when
  absent, so older manifests read and hash as before; no format bump).
- `PatchFocus`: byte spans of the new image the current cell reads, added by span or by
  `(AssetId, level)` over the new package's tables. Packaging names no world-partition type:
  the client turns its cell's `PayloadRecord`s into assets. `PatchPlan::plan_with` puts every
  chunk overlapping a span in `CurrentCell`, and a chunk needed twice downloads once, in its
  earliest phase.
- `euc_io::PackageReader::from_tables`: a reader over only a package's tables (spans and
  lookups; data reads fail).
- `apply.rs`: `ChunkSource` (a depot's `ChunkStore` is one), and `Patcher` over an install,
  working in `<install>.patch/`: `download` one phase (resumes: chunks already there are checked
  and kept, a damaged one fetched again), `package_tables` and `read_prefix` (the new tables
  from what has arrived), `apply` (signed manifest checked first; refuses before writing if any
  chunk is missing; rebuilds changed files from downloads and the old install's chunks, links or
  copies unchanged ones, resumes files an earlier run finished; `verify_install` on the staged
  build; a journal, then two renames), and `recover` for a swap cut between its renames.

**Tests.** `plan.rs`: `package_tables_come_at_boot_and_the_current_cell_before_the_rest`,
`a_chunk_needed_twice_downloads_once_in_its_earliest_phase`,
`a_current_cell_in_a_file_the_build_lacks_is_refused`. `apply.rs`:
`a_one_byte_change_downloads_a_few_chunks_and_applies_exactly`,
`the_same_build_downloads_nothing_and_applies_as_a_no_op`,
`apply_needs_every_chunk_and_changes_nothing_without_them`,
`an_interrupted_download_and_apply_resume_where_they_stopped`,
`a_swap_cut_between_its_renames_is_finished_or_rolled_back`,
`a_client_names_its_current_cell_from_the_new_tables_and_gets_it_first`. `euc_io`:
`a_reader_over_only_the_tables_finds_spans_and_reads_no_data`.

**Done when.** `cargo test -p euc_package -p euc_io`; `cargo run -p xtask -- ci`.

**Review.** The old build is never written before the swap; every byte of the new build is
checked (chunk hashes, file hashes, then `verify_install`); no network code (a downloader is a
`ChunkSource` a launcher supplies).

**Built.** As in Change. Within the engine's rules: no new crate dependency
(`euc_asset_db` was already a dev-dependency and is now an optional one under `tools`), and the
applicator sits under `tools` like the depot install it extends.

- **One-byte patch.** A one-byte change inside one asset of a 9.6 MB package, plus one byte of
  the binary, downloads the package's header and tables (its Merkle root changed), the edited
  data chunk and the binary's chunk: under 3% of the image and within six max-sized chunks.
  Applied, the install matches the new build byte for byte.
- **Resume.** A download cut after five chunks keeps them; one damaged on disk is fetched again.
  An apply cut after three files keeps them (checked again) and removes a stray `.part`.
- **Swap.** Cut between the renames, `recover` (and every `Patcher::open`) puts the new build in
  place, or the old one back when the new one is gone.
- Also in this change: the one-line `cfg(all(mesh, not(import)))` on `euc_asset_pipeline`'s
  `ktx2_level_bytes` stand-in, without which `main`'s clippy fails.

Still open:
- `bench_plan` and `bench_apply` (Performance budgets) are not written; nothing here is timed.
- The applicator is behind `tools`, so a game that links only the small part has none; a
  launcher feature without the packer comes with live patch (PKG-09), as does applying at a cell
  boundary with a mount swap.
- The agent surface's "explain a patch plan" and the golden `PatchPlan` JSON for a fixture
  corpus are not written.
- Filed as PKG-32 (sweep-all-a1-ruling row 12, as PKG-31 there): `recover` reports a swap whose first rename failed as finished.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 12: MARK WITH FILING (PKG-32; PKG-31 in the ruling, renumbered); built in #995 (`867d0c765`); retro read against its Review list in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

**Spec.** Task slicing step 4; module spec Patching.

### PKG-07 Certification checklist report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BUILD-13 | review |

**Goal.** `euc-package cert report` says whether one built package is ready to release, from a
checklist whose automatic rows name verification gates and whose manual rows need a person's
sign-off for that build. A gate that is unknown, skipped or did not run fails it, and cannot be
waived. The engine's own checklists for PC, dedicated servers and the web are in `cert/`; nothing
from a platform holder is in the repository. Ruling: `reviews/pkg07-ruling.md` (points 2 to 12 are
the data, API, rows and tests).

**Read first.** That ruling; `euc_verify` `report.rs` and `gate.rs`; `euc_package` `verify.rs`,
`server_image.rs` and `web.rs`; `verify/gates/engine.ron`.

**Tests, Done when, Review.** Ruling points 12 and 13.

**Spec.** Task slicing step 8; invariant 6.

**Built (review).** `euc_package/src/cert.rs` behind `tools` (`Checklist`, `gate_ids`,
`GateEvidence`, `SignOff`, `CertBuild`, `CertReport::evaluate`, which reads no file and no clock),
the command in `src/bin/euc-package/cert.rs`, and `PackageError::CertBlocked`. No new third-party
crate, setting or layer change; `euc_verify` takes `euc_package` as a dev-dependency only. `cert`
is a protected area of the qa-lead (`agents/protected-areas.ron`).

- **Two rows are `Manual` where the ruling has `Auto`.** EUC-PC-05 and EUC-SRV-04 name
  `gate.fuzz` for damaged packets and hostile input, but that gate runs the crates with a
  `tests/fuzz.rs`, and no networking crate has one. The replication and RPC decoders are fuzzed by
  `gate.cargo_fuzz`, which runs nightly and not at a release. By the ruling's point 10 the rows are
  `Manual`, so the count is 10 `Auto` and 24 `Manual`, not 12 and 22. VER-71 can make them `Auto`.
- EUC-SRV-02 says "the engine's headless simulation": `gate.determinism` runs `euc_ecs`'s headless
  world, not a game's.
- `CertBuild::open` checks more than the ruling's table, so that a build key names what was
  checked. For a server image: every blob against its digest, `index.json`, and the unsigned
  descriptor against the image's labels. For a web release: the hashed module and wasm against
  their names, and every `.mpak` in the folder pinned. The web key is the first
  32 hex digits of a blake3 over every file's path and blake3, not the page's hash as the ruling
  has it: the page does not name wasm-bindgen's snippets or the notices by hash
  (`reviews/p5/held-batch-questions-ruling.md` point 5). `.br` and `.gz` copies are left out of it
  and checked against the files they hold.
- Beside the ruling's API: `people`, `ron_files`, `SignOff::load`, `CertStatus::is_open`,
  `CertReport::{require_ready, summary, write}`, `CertEvidence` and the report's file names, which
  the command uses. `write` refuses a confidential report a folder inside the project.
- Tests: `euc_package/tests/cert.rs` (the ruling's 18, and `the_unit_test_evidence_names_real_tests`,
  which fails when a test a `gate.unit` row names is renamed) and `euc_verify/tests/cert_report.rs`.
  The ruling's five mutants each fail a test.
- Person check: a person reads the three checklists before the first real release.

### PKG-08 Mod packer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | SCRIPT-09 | todo |

**Scope.** Pack mods against scripting's schema; console mods without an AOT artefact do not pack.

**Spec.** Task slicing step 6.

### PKG-09 Live patch at a cell boundary and DLC mounts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XL | PKG-06, IO-09 | todo |

**Scope.** Apply a patch without a client restart at a world-partition cell boundary, DLC mounts with
entitlements. Patch and DLC packages mount through `Vfs::mount_verified`, so they may shadow a
verified base package; an unverified one never does (IO-37).

**Spec.** Task slicing step 10; [Evolution path](../../modules/build-ops/packaging-deployment.md#evolution-path) v2.

### PKG-10 Console export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | RHI-17, PKG-07 | blocked: decision (console SDK access) |

**Scope.** Console package targets behind the first console backend, and a console `CertPlatform`
whose checklist is kept outside the repository (`reviews/pkg07-ruling.md`, points 2 and 3).

**Spec.** [Evolution path](../../modules/build-ops/packaging-deployment.md#evolution-path) v1.

### PKG-11 v3 packaging

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | PKG-09 | todo |

**Scope.** 80 GB install budget, streaming-host image, UGC metadata on the online-services contract,
multi-store patch automation.

**Spec.** [Evolution path](../../modules/build-ops/packaging-deployment.md#evolution-path) v3.

### PKG-12 Move the `package_*` agent surface into `euc_package`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `package_*` tools live in `euc_engine_mcp/src/package.rs` today. Move them into `euc_package`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_package`; `cargo test -p euc_engine_mcp --test contract`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A6, with PKG-20 filed and the Done when line added; record `reviews/done-sweep/PKG-12.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### PKG-13 Integrity manifests for anti-cheat

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | PKG-03, ACHT-06 | done |

**Scope.** Filed by ACHT-10's ruling (`reviews/acht10-plan-review.md`, M9). Packaging writes each
client platform package's `BuildManifest` as `integrity.ron`, derived from the signed
`PackageManifest` (the executable and the native modules by package path, blake3 of the raw
bytes, which is `euc_package::Digest`). The server image (PKG-03) carries the accepted set, one
manifest per client platform package, at a fixed path its config names, and the dedicated server
reads it into `AcceptedManifests` at start. The file IO lives in packaging and the server's
launch code: `euc_anticheat` stays without file IO. This is a dependency of a dedicated server's
competitive launch, not of ACHT-10: until it lands, a competitive server is given its accepted
manifests by hand. Tests: a packed client attests `Ok` against the set its server image carries;
a one-byte change to the executable or a module does not.

Amended by the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`, PKG-13 and its addendum), S to M: the sidecar ships inside the client; modules are chosen by content; the image accepts only signed packages (a loose file only behind `--accepted-unsigned`); the read lives in a new `side = "server"` crate, `euc_anticheat_server`, and fails closed. Crates: `euc_package`, `euc_anticheat`, `euc_anticheat_integrity`, `euc_anticheat_server` (new), `euc_verify_scenes`, and `layers.ron` (protected).

**Built.** `euc_package::integrity` (`build_manifest`, `is_native_object`, `accepted_from_package`, `accepted_unsigned`); `pack` writes `integrity.ron` after sealing, unlisted; `verify_install`, `write_archive`, `extract_archive` and the store layouts carry it. `ServerImageInput::accepted` places `/server/integrity/<id>.ron`, sets `EUC_ACCEPTED_MANIFESTS` in the config's `Env`, and records the sorted ids in the `org.eucalyptus.accepted-manifests` label and `ServerImage::accepted_manifests`, with `accepted-unsigned`; a build accepted twice is refused. The CLI takes `--accepted`, `--trust`, `--dev` and `--accepted-unsigned`. `euc_anticheat_server::accepted_for_launch` and `read_accepted_dir` fail closed; `AcceptedManifests::from_ron_files` is pure. The soak server launches through it. Tests: `euc_package/tests/integrity.rs` (modules by content, `libfoo.so.1` listed and a Java class not; the sidecar ships unlisted; a client from its signed zip attests `Ok` against the set read from the unpacked image layer, and a one-byte change to the executable or to a module does not; a tampered or missing sidecar, an untrusted key, a dev key under the strict policy and a loose file are refused; the labels and `server.json` carry the ids), `euc_anticheat_server/tests/launch.rs` (unset or empty variable, relative path, missing or empty folder, malformed, duplicate, stray file or folder, integrity off reads nothing, valid manifests load), `euc_anticheat/tests/integrity.rs` (`accepted_files`). The follow-up the addendum asks for is BUILD-28.

Review fixes on #706 (`reviews/p4m-b6a-pr706-review-pkg.md`):
- A game file named `integrity.ron` at the package root is refused when the manifest is checked, so the sidecar's name is reserved.
- An accepted client signed by a dev key is recorded: `ServerImage::accepted_dev` and the `org.eucalyptus.accepted-dev` label.
- The soak server's launch fails loudly when the accepted set cannot be read.
- Deviation from the addendum: under `accept_dev` (a `tools` dev server), an unset `EUC_ACCEPTED_MANIFESTS` gives an empty accepted set instead of a refusal, so a local session runs without an image. Without `accept_dev` it fails the launch.

**Spec.** Anti-cheat's module spec, Integrity; this module's spec, the manifest.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row PKG-13; with the architect sign-off on c165d43 (`engine/layers.ron`) given (A2); record `reviews/done-sweep/PKG-13.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PKG-14 One release id at run time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PKG-01 | done |

**Scope.** Three ids name a build today: packaging's `BuildId(u128)`, the compile-time
`EUC_BUILD_ID` stamp and telemetry's `BuildId(u64)`. Bring the run-time id to the release id
(packaging, diagnostics, telemetry). The recommended direction from
reviews/tele06-plan-review.md (R12): the running game reads its release id from its installed
manifest, passes it to `set_crash_identity` and to `TelemetryClient`; telemetry's id widens to
128 bits with ingest accepting both widths during the change; the compile-time stamp is retired,
and a dev build reports `dev` and its GNU id. A person may revisit the direction.

**Spec.** Module spec, the manifest; the diagnostics and telemetry specs' build id notes.

**Built (2026-12-10).** The recommended direction, as written. Packaging:
`euc_package::installed_release(executable)` (base crate, no `tools`) reads the `build_id` of the
manifest in the executable's `install_root`, checking the manifest's hash; `Ok(None)` outside an
install. Diagnostics: the `EUC_BUILD_ID` stamp is gone; the release id defaults to
`DEV_RELEASE` (`dev`), whose binary the report's modules name by GNU build-id (TELE-06), and
`set_release_id` sets it without touching the session; `release_id()` reads it. The game client
reads `running_release()` once at start (`euc_client`, which now takes `euc_package` without
`world` too), sets diagnostics' release id before the crash hook installs, hands the same id to
the hook (`CrashHook::install` takes any `&str` now) and to `TelemetryClient`. Telemetry:
`BuildId` is `u128`, shown as 32 hex digits; `BuildId::parse`, which ingest runs, reads 1 to 32
digits, so a live build's 16-digit id reads as the same number (`ingest_reads_both_build_id_widths`).
The renderer's capture sidecar names `euc_diagnostics::release_id()` (tools only). Not changed:
the dedicated server host still takes its `BuildId` from its caller, and remote config's
`build_min` stays a `u64` compared against the wider id, though a content-derived release id has
no order (both noted for the telemetry owner); `EUC_BUILD_IDENTITY`, the soak's source-tree
identity, is a different thing and stays.

Still open, filed as TELE-26 (sweep-all-a1-ruling row 11): remote config's `build_min` against an id with no order, and the dedicated server's id from its manifest. TELE-26 (review) answered both: entries name releases in `builds`, and the server image sets `EUC_RELEASE`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 11: MARK WITH FILING (TELE-26); built in #988 (`c048aecb2`); on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.


### PKG-15 Shipped binaries carry no build-machine paths

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | M | TELE-06 | done |

Filed from reviews/onln16-pr428-review.md (TELE-06 ride-along and Follow-ups). A binary
stripped by `strip` still holds absolute build-machine paths in `.rodata`: the panic and
`#[track_caller]` locations of every dependency. The review's stripped test binary held 116
`/root/.cargo/registry/src/...` strings and one absolute workspace path. On a person's machine
those carry the home directory, often their user name. No strip removes them, and the
repository has no `--remap-path-prefix` and no `trim-paths`.

**Scope.** Shipping profiles remap `CARGO_HOME` and the workspace root (`--remap-path-prefix`
or Cargo's `trim-paths`). `check_stripped`, or a pack check, refuses a binary that contains the
build machine's home or workspace path, naming the first one found. Before any shipping build.

**Tests.** A fixture compiled the way a shipping profile builds it packs clean; a fixture built
without the remap is refused by the check; a test packs a fixture and searches its bytes for
the build machine's home and workspace paths.

**Done when.** `cargo test -p euc_package -p euc_build`; `cargo run -p xtask -- ci`.

**Built (review).** Built with the additions in `reviews/p4m-b6a-plan-ruling.md` (PKG-15): C code and the target folder.

- **The remap.** A shipping profile's plan (`BuildProfile::plan`) remaps the build machine's folders from `BuildHost::paths` (`euc_build::BuildPaths`). Least specific first, since the last match wins: home → `/home`, `RUSTUP_HOME` → `/rustup`, `CARGO_HOME` → `/cargo`, the workspace → `/build`, and a `CARGO_TARGET_DIR` that is set → `/target`.
  - rustc gets them as `--remap-path-prefix`, in `CARGO_ENCODED_RUSTFLAGS` after the profile's own flags. Cargo's `trim-paths` is not stable on 1.99.
  - C and C++ build scripts get them as `-ffile-prefix-map` in `CFLAGS` and `CXXFLAGS`, shell-quoted with `CC_SHELL_ESCAPED_FLAGS=1`, which `cc` and the `cmake` crate read (libopus, SDL3, zstd, ring). MSVC has no prefix map, so an `-msvc` target gets none, and the pack check catches what remains: a Windows shipping pack whose C code names a build folder is refused until PKG-23 lands.
  - `xtask build` fills the paths from `HOME` (or `USERPROFILE`), `RUSTUP_HOME`, `CARGO_HOME`, the resolved workspace and `CARGO_TARGET_DIR`. A dev profile is unchanged, and the golden arguments are unchanged.
- **The pack check.** `euc_package::machine_paths::check_no_machine_paths` runs in `prepare_executable` on every shipping executable, before symbols and stripping, for both the desktop pack and the server image. It refuses a binary holding this machine's home, rustup or Cargo folder, or the workspace the binary was built in (the folder above its `target` folder), each followed by a separator. It also refuses a Cargo `registry/src` or `git/checkouts` folder under any `.cargo`. The error names the first one in the file, with its byte offset and the string.

Tests:
- `euc_build`:
  - `a_shipping_build_remaps_the_build_machines_folders` (order, encoding, C flags, MSVC, dev and root left alone).
  - `tests/remap.rs`: a Rust fixture and a C fixture (`__FILE__`) built with the plan's flags name no folder, and without them they do.
- `euc_package`:
  - `machine_paths::tests` (first path named, any machine's Cargo source folder, separator, root left out).
  - `tests/symbols.rs` `a_shipped_binary_names_no_build_machine_folder`: an unremapped fixture in `<ws>/target/release` is refused naming the workspace; a remapped one packs, and the shipped bytes hold neither the workspace nor `HOME` and `CARGO_HOME`.
- The `cc` crate passing `CFLAGS` through a build script was checked by hand on a fixture crate with an absolute source path. Without the flags the binary held the path; with them it held `/build/src/w.c`.

Still open:
- Carried to PKG-23 (delegated review, Decision Maker, 2026-11-28): S5 of `reviews/p4m-b6a-pr706-review-pkg.md`: the C path through a build script (`cc` or `cmake` reading `CFLAGS` with `CC_SHELL_ESCAPED_FLAGS`) was checked only by hand; PKG-23's Tests now hold it.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch25-ruling.md` #16 (sample, read in full), with #708 retro-reviewed (`reviews/done-sweep/retro-708.md`, clear) and a carry: S5 of `reviews/p4m-b6a-pr706-review-pkg.md` becomes a Tests item on PKG-23; record `reviews/done-sweep/PKG-15.md`, on `main` 488f5297 (`ci-logs/done-sweep/main-ci-488f5297.log`, every step to budgets, no skips, and `main-ci-488f5297-tail.log` for the browser smoke and cargo deny at the same sha, both exit 0; the ruling read the later commits to ac4870e4). Every dependency is `done`.


### PKG-16 A static key copier for the fleet's init step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PKG-03, ONLN-05 | done |

Filed from reviews/onln05-pr432-review.md (ruling 1). ONLN-05's local cluster copies the
connect-token key from its Secret into a 0600 file owned by 65532 with an `alpine/kubectl` init
step, because a scratch image has no copier. That was accepted for the local kind cluster only.

**Scope.** An engine-built static copier (copy one file to a path with mode 0600, refuse a
symlink, no shell and no lookup) packed `FROM scratch` by `euc-package --target linux-server`,
and the fleet's init step switched to it. Before any deployment beyond the local cluster.

**Tests.** The copier refuses a symlink and an existing target and writes mode 0600; its image
passes PKG-03's proof; the cluster test runs with it.

**Done when.** `cargo test -p euc_package`; the ONLN-05 cluster script runs; `cargo run -p xtask -- ci`.

**Built.** A new crate, `engine/crates/build-ops/euc_keycopy` (side `server`, ships,
std and libc only; layer 5 beside `euc_package` in `engine/layers.ron`, a protected file whose
one new line needs the architect's approval), with the binary `euc-keycopy SRC DST [SRC DST ...]`.
"Refuse a symlink" is read as: never create, replace or write through a link at the target
(`O_CREAT | O_EXCL | O_NOFOLLOW`), and follow a source link only within the source's own folder.
A Kubernetes Secret volume's files are links into its `..data` folder, so refusing every source
link would refuse every Secret. The source must be a regular file of at most 64 KiB, checked
on the handle opened with `O_NOFOLLOW | O_NONBLOCK`; the target is set to 0600 on its handle
and synced, and removed if the copy fails after creating it. Several pairs are allowed, for the
services' init step, which copies two keys.

The cluster files (`euc_online_svc/cluster`): `up.sh` builds `euc-keycopy` static with the
other images, packs it with `euc-package package --target linux-server --game euc_keycopy
--product key-copier --port 1`, imports it by digest and renders `@KEYCOPY_IMAGE@` into
`fleet.yaml.in`'s and `services.yaml.in`'s init steps, which now pass the paths as `args`.
`alpine/kubectl` is still pulled by digest as the Agones chart's hook image and the services
test's `nc` probe pod (`init_image` in the cluster file); `keycopy_image` is added beside it.

Evidence on the cloud container: `cargo test -p euc_keycopy` (9 tests in `tests/copy.rs`,
listed in the module spec) and `cargo test -p euc_package --test server_image
the_key_copier_s_closure_packs` pass; clippy, check-deps (layers and sides) and check-server
are clean. A static build packed as above gave a FROM scratch image (user 65532, entrypoint
`/server/euc-keycopy`, `features_proof` all false); loaded into Docker and run read-only with
no capabilities as 65532, it copied a Secret-style key to a 0600 file owned by 65532, refused
the same target a second time (exit 1) and printed its usage on one argument (exit 2).

The cluster script ran at #947's `b5b0c7c40` (`ci-logs/pkg16-cluster-run-b5b0c7c.log`): the key
copier packed FROM scratch and imported by digest as the init steps' image, the cluster tests
passed and `run.sh: ok`, with no key, join key or token in the log.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 10: MARK; built in #947 (`d82d9b5fe`); reviewed in `reviews/pr947-keycopy-layers-review.md` (C1, C2 met); cluster run `ci-logs/pkg16-cluster-run-b5b0c7c.log`; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### PKG-17 A `services-ship` profile for the online services' image

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PKG-03, ONLN-18 | todo |

Filed from reviews/onln18-plan-review.md (Q4). ONLN-18 packs `online-accounts` (without `tools`,
static, `FROM scratch`, user 65532) in the local cluster's `up.sh` only, as `online-beacon` is
packed, with the `linux-server` target's closure proof (editor and tools off). That target writes
`ExposedPorts` only as `<port>/udp`, and the services listen on TCP, so the services' Deployment
declares its own ports. Required before any deployment beyond the local cluster; it does not block
ONLN-18. `engine/ci/profiles.ron` is a protected qa-lead area, so a person approves this WP.

**Scope.** A `services-ship` profile in `engine/ci/profiles.ron`, a `Service` side in
`euc_build::BuildProfile`, and a packer target or flag that writes TCP ports. The closure check for
the profile allows tokio (services may link it) and still refuses `tools`, the editor and any
client crate.

**Tests.** The services image packs under the profile with `<port>/tcp` in its config; a closure
that reaches `tools` or a client crate is refused; the cluster script uses the profile.

**Done when.** `cargo test -p euc_package -p euc_build`; the ONLN-18 cluster script runs;
`cargo run -p xtask -- ci`.

### PKG-18 The server closure refuses test-only features

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PKG-03 | done |

Filed from reviews/phys21-22-pr437-review.md (N1). `cargo build --all-targets` unifies
dev-dependency features, so a binary built beside tests carries them: the `test-faults`
features of `euc_physics` (whose switches, read from `EUC_PHYSICS_BEFORE`, turn PHYS-21, PHYS-22
and ACHT-12's credit rule off), `euc_replication` and `euc_transport`, and the `test-net` features
of `euc_transport` and `euc_platform` (TRAN-27). No shipping build turns them on today; nothing
refuses one that does.

**Scope.** `server_image::build_closure` refuses a `test-faults` or `test-net` feature on any
crate, as it refuses `tools` and `editor`, and names the crate. `FeatureProof` records it.
The same check covers the `test-hooks` of `euc_engine_mcp` and of `euc_verify_scenes`, where the
tap now compiles (MCP-23, #440 delta review N3, #446 review F5: it records each UDP session's key
for tests), and `xtask ci` runs it on the builds without dev-dependencies of `eucalyptus-mcp`,
`eucalyptus-session`, `net-soak` and `euc-verify`, which the server closure does not hold:
`xtask check-test-hooks` (MCP-23 PR 2b), a step of `xtask ci`.

**Tests.** A closure with `euc_physics/test-faults` is refused; one with `euc_platform/test-net`
is refused; the shipping closure packs.

**Done when.** `cargo test -p euc_package`; `cargo run -p xtask -- ci`.

**Built.** Following `reviews/p4m-b6a-plan-ruling.md` (PKG-18), the rule is by name: `server_image::is_test_only_feature` is true for every feature whose name starts with `test-` (`test-faults`, `test-net`, `test-hooks`, `test-crash-gate`, `test-scene` and any added later) and for `euc_ecs`'s `determinism-fixture` and `cross-build-fixture`. `prove_features` refuses any such feature on any crate, naming each `crate/feature`. The check runs after the client and tool crate check and the `editor` and `tools` check. `FeatureProof` gains `test_only` (always `false` in an image), and the image config gains the label `org.eucalyptus.test-only: "false"`.

`xtask check-test-hooks`, the session hosts' check (MCP-23, VER-14), already covered the four hosts and is a step of `xtask ci`. It moves to the same rule on any crate. One exception: a tools host may have a test-only feature that the same crate's own `tools` feature turns on. Today that is only `euc_renderer/test-scene`, which backs the `render_*` surface (REND-08). A server image refuses that case through `tools` itself.

Tests:
- `tests/server_image.rs`:
  - `a_test_only_feature_on_any_crate_is_refused_and_named` covers every listed feature, a new `test-*` name, and two near misses.
  - `a_closure_with_physics_test_faults_is_refused`, `a_closure_with_platform_test_crash_gate_is_refused` and `a_closure_with_platform_test_net_is_refused` use real `build_closure` closures from `cargo tree`.
  - `the_shipping_closure_packs` covers `euc_gameplay_net` over normal edges.
- `xtask` `soak::tests` covers the prefix, the fixtures on any crate, and the tools exception.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row PKG-18; record `reviews/done-sweep/PKG-18.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PKG-19 A loading screen draws the PSO warm-up progress

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PKG-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PKG-04 done ruling (`reviews/done-sweep/batch20-ruling-a.md` A5, F3): the Goal's last
clause, "a loading screen shows warm-up progress", is not built (the client drops the boot walk's
handle). `euc_client` keeps `LaunchWarmup` and draws first-launch progress through
`warm_install_with`'s callback, with a swapchain made before the walk, and draws
`BootWarmup::progress` on later launches.

**Tests.** Progress reaches `total` on lavapipe.

**Built.** Planned in the batch 6b plan (`plans/p4m-batch6-plan.md`, 6b-1).
- `euc_package::prewarm`: `WarmupBar` (`new`, `quads`, `draw`, `overlay`, `due`, `present`)
  over `euc_rhi::SpriteRenderer`; `warm_pipelines_with(game, device, progress)`, which
  `warm_pipelines` now calls with a no-op; `LaunchWarmup::progress`.
- `euc_client`: the swapchain is made before the warm-up (after the first launch's quality
  pick); the first launch presents the bar between pipelines, at most every 33 ms and always at
  the end; a later launch keeps `LaunchWarmup` and a bar, draws the boot walk's progress over
  each frame until it is done, then drops the bar; `Client::warmup_progress` for a menu; a device
  loss drops both.
- Test: `tests/prewarm.rs` `the_loading_screen_bar_reaches_total` on lavapipe: the bar drawn at
  each report of the first launch's walk never shrinks, starts empty and is full (120 of 200
  pixels) at 8 of 8; the next launch's boot progress, drawn over a frame, is full.
- Test: `prewarm::tests::the_bar_is_presented_first_at_most_every_33_ms_and_last` (PR 710
  review S4): the first launch's present throttle presents the first report, then at most one
  bar every 33 ms, and always the last.
- Not tested: presenting on a real swapchain, which lavapipe's headless device has none of; the
  bar's draw is the same call on an offscreen target. The client glue (`launch_warmup`,
  `draw_boot_warmup`) needs a window and swapchain, so the person check below covers it.

Still open:
- Person check: a packaged playtest build on a real GPU and window (at least one of Windows or
  Linux, X11 or Wayland). A first launch with the PSO cache cleared shows the bar filling and
  reaching full; a second launch shows the boot walk's bar over the first frames, then gone; a
  resize or minimise during the first launch's walk does not fail the launch. Carried to VER-23 (batch-m1-ruling.md P4).
- Not done (PR 710 review N3): the overlay makes an atlas and a vertex buffer each frame while
  the boot walk runs, and draws over whatever the game shows with no opt-out, beside
  `Client::warmup_progress` for a game's own bar. Filed as PKG-28.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (PSO warm-up).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row PKG-19; MARK WITH CARRY AND FILING, the window run carried to VER-23 (P4), filed PKG-28 (F3); record `reviews/done-sweep/PKG-19.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PKG-28 The warm-up overlay reuses its buffers, and a game can draw its own bar

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PKG-19 | done |

**Goal.** Filed by PKG-19's done ruling (`reviews/done-sweep/batch-m1-ruling.md`, F3): the PR 710 review's N3, recorded under
PKG-19 as not done. `WarmupBar` makes an atlas and a vertex buffer every frame while the boot walk
runs, and draws over whatever the game shows with no opt-out. Keep both across frames, and add a
setting or client option that leaves the overlay off for a game that draws
`Client::warmup_progress` itself. The setting goes in `packaging-deployment.settings.ron`, not
live until read.

**Tests.** A boot walk of N frames creates the atlas and buffer once; with the overlay off,
nothing is drawn and `warmup_progress` still reaches the total.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (PSO warm-up).

**Built.**
- **Kept buffers.** `WarmupBar` makes its one-texel atlas and a 12-vertex buffer once, in
  `new`, and destroys them when dropped. Each draw writes the buffer only when the fill
  changes, into a byte vector it reuses, and records through `SpriteRenderer::record_kept`
  (`euc_rhi`), which draws from a caller's atlas and buffer. `SpriteRenderer::record` is
  unchanged for every other caller. `draw` and `overlay` now take `&mut self`.
- **Overlay off.** `ClientDesc::warmup_overlay` (on by default; ruling in
  `reviews/p4m-pr980-review.md`: a client option, not a setting). Off, a later launch keeps no
  bar and draws nothing over its frames while the boot walk runs; `Client::warmup_progress`
  is unchanged. It never covers the first launch's loading-screen bar, which runs before the
  game draws anything.
- `LaunchWarmup::boot_bar(device, format, overlay)` decides whether a later launch makes a
  bar, and `LaunchWarmup::overlay(bar, device, target)` draws it while the walk runs and lets
  it go when the walk ends or a draw fails. The client calls both, so both are tested without
  a window.

**Tests.**
- `prewarm::the_boot_bar_keeps_its_buffers_and_can_be_left_off` (lavapipe): the bar from
  `boot_bar(.., true)` creates one texture and one buffer. 64 frames at a changing fill then
  create none, and each frame lights the fill it was given (about 15 pixels per pipeline
  done). Drawing through `LaunchWarmup::overlay` until the boot walk ends creates none, and
  the bar goes. `boot_bar(.., false)` gives no bar: nothing is drawn over the frame, nothing
  is made, and the progress reaches 8 of 8.
- Mutations: a bar that reuses its old vertices fails the fill check at frame 1; drawing
  through `SpriteRenderer::record` (a new atlas and buffer each frame) fails the count; a
  `boot_bar` that ignores `overlay` fails the off check.
- `euc_rhi` CTS `sprites::a_kept_buffer_rewritten_between_submits_draws_each_frames_quad`: one
  kept atlas and buffer, rewritten between 8 submits with no wait, draw each frame's own quad
  in its own colour into its own target.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 6: MARK; record `reviews/done-sweep/PKG-28.md`; built in #980 (8c50f168); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### PKG-20 Agent package paths stay in the project on Windows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | — | done |

**Goal.** A security item, off the P3b → P4 gate. Filed by the PKG-12 done ruling (`reviews/done-sweep/batch20-ruling-a.md` A6, F4); the
code is PKG-02's. `PackageSurface::path` (`euc_package/src/agent_surface.rs`) refuses only absolute
paths and `..`; on Windows `\Windows\x.exe` and `C:x.exe` are not absolute and `root.join` resolves
them outside the project, and `executable` has no `starts_with(root)` check, so an agent with
`asset.write` can pack any host file into a package inside the project. Accept only `Normal` and
`CurDir` components, as `euc_script`'s surface does, and apply the `starts_with(root)` check to
`executable` and to `verify`'s path.

**Tests.** A `RootDir` path is refused, and a `cfg(windows)` test refuses `C:x`.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (agent surface).

**Built.** `PackageSurface::path` accepts only `Normal` and `CurDir` components, `/`-separated, with no `\` or
`:` on any OS, and `reaches_inside` requires the canonical path under the project root for
`executable`, `runtime_dir`, `content_dir`, `out` and verify's path (#571). Tests:
`windows_style_paths_are_refused_everywhere`, `a_link_out_of_the_project_is_not_packed`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_package`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B8, on #571 (merged as d6ce5c29) with `ci-logs/pkg20-oldcode-a23930b.log` (fails on the old code) and `ci-logs/pkg20-targeted-c9a08ca.log` (passes, with fmt, clippy and the dependents; c9a08ca's `euc_package` tree equals d6ce5c29's); PKG-21 filed; the Built and Done when lines added. Every dependency is `done`.

### PKG-21 Links inside a packed folder stay in the project

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | PKG-20 | done |

**Goal.** A security item, off the P3b → P4 gate. Filed by the PKG-20 done ruling (`reviews/done-sweep/batch21-ruling-b.md` B8).
`files_under` (`verify.rs`) lists a symlink as a file and `copy_in` (`pack.rs`) uses
`std::fs::copy`, which follows it, so a link placed inside `runtime_dir` or `content_dir` that
points at a host file is packed into an image inside the project. Refuse, in both packed folders,
any entry whose canonical path is not under the project root, or refuse links outright.

**Tests.** A link in `cooked/` to a file outside the project fails `package_pack`, and no copy of
the host file is written.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (agent surface).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_package`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-b.md` B7, on #574 (merged as 92133822) with `ci-logs/pkg21-oldcode-f067433.log` (fails on the old code at log lines :6 to :8, the panic at `agent_surface.rs`:578) and `ci-logs/pkg21-targeted-e7a865c.log` (passes, with fmt, clippy and the `euc_package`, `euc_engine_mcp` and `euc_client` tests); PKG-22 filed; the Done when line added. Every dependency is `done`.

### PKG-22 Package walk: directory links and notices reads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | PKG-21 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PKG-21 done ruling (`reviews/done-sweep/batch22-ruling-b.md` B7), from the decision
maker's two notes on #574; they are outside PKG-21's threat model, so not security items.
- A link to a directory inside the root is listed as a file, and `copy_in` then fails on it.
  Either walk it, guarding against cycles, or refuse it with a clear error.
- `notices.rs` reads dependency licence files from Cargo metadata with no containment check.
  Bound those reads to the registry or the workspace.

**Tests.** One per case.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (agent surface).

**Built.** `files_under` refuses a link to a folder inside the root by name ("is a link to a folder; replace it with the folder itself") instead of listing it as a file. `crates_from_metadata` reads a dependency's licence file only when its canonical path is inside the crate's own folder (a registry or git crate, one with a `source`) or, for a path crate only, the workspace root from `cargo metadata`, and reads at most 1 MiB of it; path crates are first-party and their texts are not read today, so every text read comes from the crate's own folder; otherwise the pack fails naming the crate and the `licence_texts/` override. Tests: `agent_surface::tests::a_link_to_a_folder_inside_a_packed_folder_is_refused_by_name`, `notices::tests::a_licence_file_outside_the_crate_and_workspace_is_refused` (a climbing `license-file`, refused for a registry crate even inside the workspace, a path crate's workspace file accepted by `contained_licence`, and a `LICENSE` link out of the crate).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row PKG-22; record `reviews/done-sweep/PKG-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PKG-23 MSVC C code carries no build-machine paths

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | PKG-15 | done |

**Goal.** Filed by the #706 review (`reviews/p4m-b6a-pr706-review-pkg.md`, S2). PKG-15 remaps C and C++ build scripts with `-ffile-prefix-map`, which MSVC (`cl.exe`) does not take, so an `-msvc` target's C code (libopus, SDL3, zstd, ring) keeps its `__FILE__` and debug paths. The pack check refuses such a binary, so until this lands a Windows shipping pack may be refused. Give MSVC builds a supported remap (`/pathmap` through `CFLAGS`, or building the C code under clang-cl with `-ffile-prefix-map`), choosing the documented route; `/d1trimfile` is undocumented and is not used.

**Tests.** On a Windows runner, a C fixture built with the plan's flags names no build folder, and the pack check passes on a shipping build of the game client.
Carried from PKG-15 (delegated review, Decision Maker, 2026-11-28; `reviews/done-sweep/batch25-ruling.md` #16, S5 of `reviews/p4m-b6a-pr706-review-pkg.md`): a fixture crate whose `build.rs`
compiles C with `cc` under the plan's environment, whose output `check_no_machine_paths` passes and, without the flags,
refuses, on Linux and macOS as well as Windows.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md); build system's shipping profiles.

**Built.** The documented route is `clang-cl`. Microsoft documents `/pathmap` only for the C# and Visual Basic compilers, not `cl.exe`, and `/d1trimfile` is not documented. Clang documents `-ffile-prefix-map`, and `clang-cl` documents `/clang:<arg>`, which passes an argument to the Clang driver.
- **The plan.** A shipping plan for an `-msvc` target (`BuildProfile::plan`, the target's triple, or the host's when there is none) sets `CC` and `CXX` to `clang-cl` (`euc_build::MSVC_C_COMPILER`) and `CMAKE_GENERATOR` to `Ninja` (`euc_build::MSVC_CMAKE_GENERATOR`). `cc` reads `CC` and `CXX` (ring, zstd). The `cmake` crate (0.1.58) passes `cc`'s compiler to CMake on a Windows host only under Ninja: its default there is the Visual Studio generator, which builds with the toolset's `cl.exe` whatever `CC` says, and `cl.exe` ignores the `/clang:` flags (D9002). So libopus and SDL3 need Ninja to build with `clang-cl` (review B1).
- **The flags.** `CFLAGS` and `CXXFLAGS` get `BuildPaths::msvc_c_flags`, shell-quoted under `CC_SHELL_ESCAPED_FLAGS=1` as for GCC and Clang. That is each mapping as `/clang:-ffile-prefix-map=<from>=<to>`, plus `/clang:-gno-codeview-command-line`. With `/Z7`, CodeView otherwise records the compiler's whole command line, folders and all.
- **What it needs.** A Windows shipping build needs `clang-cl` on `PATH`, from Visual Studio's "C++ Clang tools for Windows" component or LLVM's installer, and Ninja on `PATH`, which Visual Studio's CMake component ships. Dev builds are unchanged.
- **The pack check and debug info.** The pack check reads the executable. CodeView in the objects (the object's own name among it) goes to the PDB, which `euc-package` publishes to the symbol store and does not ship.
- **Tests.**
  - `euc_build`:
    - `a_shipping_build_remaps_the_build_machines_folders`: an MSVC target's plan sets `CC`/`CXX`, `CMAKE_GENERATOR=Ninja` and the quoted `/clang:` flags; a Linux one sets none of them.
    - `tests/remap.rs` `an_msvc_c_fixture_built_by_clang_cl_with_the_prefix_map_names_no_folder`: it cross-compiles a C file's COFF object for `x86_64-pc-windows-msvc` with `/Z7`, so it needs no Windows headers or linker. It uses `clang-cl`, or `clang --driver-mode=cl` where only that is installed (this host). Without the flags the object names the workspace; with them it names `/build/src/codec.c` and no home or workspace folder.
  - `euc_build` `tests/c_build_script.rs` (S5, carried from PKG-15; in `euc_build`, which takes `euc_package` for the pack check, so `euc_package` does not dev-depend on `euc_build` and widen what `ci --affected` reaches): `tests/fixtures/c_build_script`, a crate outside the workspace whose `build.rs` compiles `src/where.c` by its absolute path with `cc` (the lock's 1.10.0, offline), is copied into a fake home and built with `client-ship`'s plan environment.
    - With the plan's environment, `check_no_machine_paths` passes on the binary.
    - With the same plan minus its C flags, it is refused, and the error names `where.c`.
- **Still open:**
  - Person check (VER-23, with the other Windows runs): run both tests natively on a Windows runner with `clang-cl` and Ninja, and pack a `client-ship` game client: the pack check passes on that MSVC host, and the SDL3 and libopus objects name no folder. This host cannot run MSVC or link a Windows binary. Carried to VER-23 (already listed there; batch-m2-ruling.md).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row PKG-23; MARK WITH CARRY, the MSVC clang-cl and Ninja run carried to VER-23 (already listed); record `reviews/done-sweep/PKG-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### PKG-24 A web package for static hosts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | BUILD-30, IO-16 | done |

**Scope.** `euc_package` writes a game's web release: `wasm-opt -Oz` when installed, content-hashed
file names for long caching, precompressed `.br` and `.gz` beside each file, a `_headers` example
for hosts that read one, and a size report against `package.web_max_wasm_mb` (declared in
`packaging-deployment.settings.ron`; it gains `live: true` when PKG-24 reads it). The folder works on any
static host (itch.io, GitHub Pages, a CDN) with no server code. The starter's first release build
was 8.7 MB of wasm before compression.

**Goal.** `euc-package package --target web --site <folder> --out <dir>` (and `xtask package` with
the same arguments) turns the folder `xtask web` wrote into a release folder for a static host:
the wasm shrunk by `wasm-opt -Oz` when binaryen is installed, `game.js`, `game_bg.wasm` and
`content.mpak` renamed with their content hash so a host can cache them for a year, every file
precompressed as `.br` and `.gz` beside it, a `_headers` file for hosts that read one,
`NOTICES.txt`, and a size report that fails when the wasm is over `package.web_max_wasm_mb`.
`xtask web --package <dir>` writes the release after the build, and `--serve` and `--smoke` then
play the release, so the browser smoke proves the hashed names are found.

**Read first.** `engine/xtask/src/web.rs` (`run`, `page`, `answer`, `smoke`, `missing_package`);
`euc_client/src/content.rs` (`content_source`) and `src/web.rs` (`with_content`,
`fetch_package`): how the page imports `game.js`, how wasm-bindgen's `game.js` finds
`game_bg.wasm` (`new URL('game_bg.wasm', import.meta.url)` when `init()` gets no path) and how
the client fetches `content.mpak` (a URL relative to the page); `euc_package`'s
`src/bin/euc-package.rs` (`package`, `server_image`, `notices`), `settings.rs`, `notices.rs`
(`cargo_metadata`, `crates_from_metadata`), `lib.rs` (`write_atomic`); this module spec's "Data
formats and schemas"; [web-play.md](../../web-play.md) "Packaging and hosting" and "Targets".

**Change.**
- `euc_package/src/web.rs` (new, under `tools`); `settings.rs` (`package.web_max_wasm_mb`);
  `bin/euc-package.rs` (`package --target web`); `Cargo.toml` (`brotli`, `miniz_oxide`).
- `engine/Cargo.toml`: `brotli` in `[workspace.dependencies]`, pinned to its minor line, the
  stdlib build only. gzip is written with `miniz_oxide`'s deflate, already a workspace
  dependency, with a header that holds no time or name; no `flate2` edge.
- `engine/deny.toml`: `brotli` with `euc_package` as its one wrapper, like `rustc-demangle`.
- `euc_client/src/content.rs` and `src/web.rs`: in a browser, the package URL is the one the
  page names in `<meta name="euc-content" content="...">`, else `content.mpak` beside the page.
- `engine/xtask/src/web.rs` and `main.rs`: `--package [dir]`; the loopback server sends a
  file's `.br` or `.gz` with `Content-Encoding` when the request accepts it; the smoke's
  page-without-its-package check copies whatever the folder holds except its package.
- `packaging-deployment.settings.ron`: `live: true` on `package.web_max_wasm_mb`.
- Docs: this module spec's Implementation status and "Data formats and schemas", io-streaming's
  IO-16 paragraph (the page may name the package), `progress.md` row 51.

**API.**

```rust
// euc_package::web (feature "tools")
pub const PAGE_FILE: &str = "index.html";          // never renamed: it is the entry point
pub const HEADERS_FILE: &str = "_headers";
pub const CONTENT_META: &str = "euc-content";      // <meta name="euc-content" content="<url>">
pub const WASM_OPT_FEATURES: &[&str];              // --enable-* flags for Rust's wasm32 output

pub enum WasmOpt { Auto, Skip }
pub enum WasmOptOutcome { Ran { version: String, before: u64, after: u64 }, NotInstalled, Skipped }

pub struct WebPackRequest {
    pub site: PathBuf,            // the folder `xtask web` wrote
    pub max_wasm_mb: u32,         // package.web_max_wasm_mb
    pub wasm_opt: WasmOpt,
    pub notices: Notices,
}
pub struct WebFile {
    pub path: String,             // in the release, `/`-separated
    pub from: String,             // in the site
    pub bytes: u64,
    pub brotli: Option<u64>,      // None: not smaller, so not written
    pub gzip: Option<u64>,
    pub immutable: bool,          // content-hashed: a host may cache it for a year
}
pub struct WebRelease { pub dir: PathBuf, pub files: Vec<WebFile>, pub wasm_opt: WasmOptOutcome, pub wasm_bytes: u64, pub max_wasm_bytes: u64 }

impl WebRelease { pub fn report(&self) -> String; }
pub fn pack_web(request: &WebPackRequest, out: &Path) -> Result<WebRelease, PackageError>;
pub fn hashed_name(name: &str, bytes: &[u8]) -> String;   // game.js -> game.<16 hex>.js
pub fn gzip(bytes: &[u8]) -> Vec<u8>;
pub fn brotli(bytes: &[u8]) -> Vec<u8>;
pub fn check_wasm_size(bytes: u64, max_mb: u32) -> Result<(), PackageError>;

// euc_package::settings
pub const WEB_MAX_WASM_KEY: &str = "package.web_max_wasm_mb";
pub struct PackageSettings { /* .. */ pub web_max_wasm_mb: u32 }
```

**Steps.**
1. Settings: `PackageSettings::web_max_wasm_mb`, default 16, read as a whole number 1 to 512.
   1 MB is 1,000,000 bytes. The setting gets `live: true`.
2. `pack_web` reads the site: `index.html`, `game.js` and `game_bg.wasm` are required,
   `content.mpak` and wasm-bindgen's `snippets/` folder are optional, and anything else is
   refused by name, so a wrong `--site` never ships stray files. `out` must not exist; the release
   is written into a sibling `.part` folder and renamed, so a failed pack leaves nothing.
3. `wasm-opt`: with `WasmOpt::Auto`, `wasm-opt --version` decides whether binaryen is installed;
   it runs `wasm-opt -Oz` with `WASM_OPT_FEATURES` (the features Rust 1.99 turns on for wasm32)
   on a copy in the system temp folder and keeps its output when it is a wasm module no larger
   than the input. Not installed is `NotInstalled`, which the report says with how to install it;
   a failed run fails the pack (use `--no-wasm-opt`). Nothing is downloaded.
4. Size: the wasm after step 3 over `max_wasm_mb` fails the pack before anything is written,
   naming both sizes and the setting.
5. Names: `hashed_name` puts the first 16 hex digits of the file's blake3 before its extension.
   The wasm is hashed first; `game.js`'s one `'game_bg.wasm'` (wasm-bindgen's default path)
   becomes the hashed name, then `game.js` is hashed; the package is hashed. `index.html`'s one
   `"./game.js"` becomes the hashed module, and with a package a
   `<meta name="euc-content" content="content.<hash>.mpak">` goes before `</head>`. A file with no
   such string, or more than one, fails the pack naming it: the page or the bindings changed
   shape and the rewrite must be looked at again. `snippets/`, `NOTICES.txt` and the page keep
   their names.
6. Compression: every file gets `<name>.br` (brotli quality 11, window 22) and `<name>.gz`
   (deflate level 10, a gzip header with no time, no name and OS 255), each only when smaller
   than the file. Both are deterministic, so the same site gives the same release bytes.
7. `_headers`: `index.html` and `/` `no-cache`; each hashed file `public, max-age=31536000,
   immutable`, the wasm `Content-Type: application/wasm`; other files `no-cache`. Its comment says
   which hosts read it, that paths assume the folder is the site's root, and that serving the
   `.br` and `.gz` files is the host's setting (nginx `gzip_static` and `brotli_static`, Caddy
   `precompressed`); a host that compresses for itself ignores them.
8. `NOTICES.txt`: the CLI makes the notices from `cargo metadata --filter-platform
   wasm32-unknown-unknown` of the game named by `--manifest-path` (its package is the one at that
   manifest), plus `--content-licences` rows, as the desktop pack does; a dependency with no
   licence text fails the pack.
9. CLI: `euc-package package --target web --site <dir> --out <dir> --manifest-path <game>/Cargo.toml
   [--product <name>] [--content-licences <file>] [--licence-texts <dir>] [--no-wasm-opt]`. The
   setting is read from the game's workspace root (`config/packaging-deployment.ron`). It prints
   the report: each file with its size, `.br` and `.gz` sizes, the wasm before and after
   `wasm-opt` (or that it is not installed), and the wasm against the limit.
10. Client: `content_source` on wasm32 reads the page's `euc-content` meta through `web.rs`;
    `page_package` (pure, tested natively) turns it into the URL, an empty or missing one giving
    `content.mpak`. `xtask web`'s own folder keeps working unchanged.
11. xtask: `web --package <dir>` runs `euc-package package --target web` on the built folder
    (as `xtask package` runs the packer, in release) and serves or smokes the release. A bare
    `--smoke --package` packs the fixture into `target/web-smoke/release`, which it replaces. The
    loopback server answers a request whose `Accept-Encoding` takes `br` or `gzip` with the
    file's `.br` or `.gz` when one is beside it (`Content-Encoding`, `Vary: Accept-Encoding`, the
    original `Content-Type`), so the smoke plays the precompressed files Chromium accepts over
    plain HTTP. The page-without-its-package check copies every file but the package and names
    the package the page fetches.

**Tests.**
- `web::tests` in `euc_package`:
  `a_hashed_name_puts_the_content_hash_before_the_extension`,
  `the_page_imports_the_hashed_module_and_names_the_hashed_package`,
  `the_bindings_load_the_hashed_wasm` (a `game.js` with wasm-bindgen's default path),
  `a_page_or_bindings_of_another_shape_are_refused`,
  `gzip_and_brotli_round_trip_and_gzip_has_no_time` (decoded by `miniz_oxide` and `brotli`'s
  decompressor; the gzip header's time is 0, its CRC and length match),
  `a_web_release_is_the_same_bytes_twice`,
  `a_wasm_over_the_limit_fails_before_anything_is_written`,
  `a_stray_file_in_the_site_is_refused`,
  `headers_cache_hashed_files_for_a_year_and_revalidate_the_page`,
  `without_wasm_opt_the_report_says_so` (`WasmOpt::Skip` and a `PATH` with no binaryen give
  the report's line; the release still packs).
- `settings::tests`: the setting's default, a saved value and a refused one.
- `euc_client` `content::tests::the_page_names_the_package_or_it_is_content_mpak`.
- `xtask` `web::tests`: `the_server_sends_a_precompressed_file_the_request_accepts`
  (loopback: `br`, `gzip`, none, and no `.gz` beside the file),
  `a_package_argument_parses`, and `a_missing_package_must_be_said_on_the_page_and_in_the_console`
  with a hashed package name.

**Settings.** `package.web_max_wasm_mb` gets `live: true`; its help is unchanged.

**Done when.** `cargo test -p euc_package --lib web`; `cargo test -p euc_package --lib settings`;
`cargo test -p euc_client --lib content`; `cargo test -p xtask web`; `cargo clippy -p
euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`; `cargo run -p
xtask -- web --smoke --package` plays the fixture's release folder (hashed names, the
precompressed `.gz` files served); `cargo run -p xtask -- check-settings`; `cargo run -p xtask --
ci`.

**Review.** Nothing is downloaded (wasm-opt is used only when installed); the release has no
time stamps and is the same bytes twice; the page's rewrite refuses a shape it does not know
rather than guessing; `brotli` is used only in `euc_package` under `tools`; the client's fallback
keeps `xtask web`'s unhashed folder working.

**Built (review).** As the Steps above, with these details:
- `euc_package::web` (`pack_web`, `hashed_name`, `gzip`, `brotli`, `check_wasm_size`,
  `WebRelease::report`); `EUC_WASM_OPT` names another `wasm-opt`. The module's rewrite matches
  `'game_bg.wasm'` with its quotes: wasm-bindgen 0.2.130's `game.js` also holds
  `"./game_bg.js"` as an import key. The report's download line counts what the page loads,
  not the notices.
- `euc-package package --target web` (and `xtask package` with the same arguments) reads the
  notices from the game's browser build and the setting from the game's repository: the
  nearest folder above its workspace holding `.git`, else the workspace.
- `xtask web --package [dir]`; a bare `--smoke --package` packs into
  `target/web-smoke/release`. The smoke also fails when a file the page loaded has a `.gz`
  beside it but came over the wire uncompressed (resource timing's encoded and decoded sizes),
  or when a release's wasm was not loaded at all.
- `brotli` 9.1 (BSD-3-Clause AND MIT) with `alloc-no-stdlib`, `alloc-stdlib` (BSD-3-Clause) and
  `brotli-decompressor` 6.4 (BSD-3-Clause OR MIT) are new in `Cargo.lock`; `deny.toml` names
  `euc_package` as `brotli`'s one wrapper.
- Tests: `euc_package` `web::tests` (the ten listed), `settings::tests::the_web_wasm_limit_is_read_and_checked`;
  `euc_client` `content::tests::the_page_names_the_package_or_it_is_content_mpak`; `xtask`
  `web::tests::the_server_sends_a_precompressed_file_the_request_accepts`,
  `a_file_with_a_precompressed_copy_must_arrive_compressed`, `a_package_argument_parses`, and
  `a_missing_package_must_be_said_on_the_page_and_in_the_console` with a hashed name.
- Run on Windows: `cargo test -p euc_package --lib -- web settings` (12 pass), `cargo test -p
  xtask web` (20 pass), `cargo test -p euc_client --no-default-features --lib content` (3 pass);
  clippy with `-D warnings` on `euc_package` and `xtask` (`--all-targets`), `euc_client
  --no-default-features --all-targets` and `euc_client --no-default-features --target
  wasm32-unknown-unknown`, clean but for the known Windows-only lints (`dead_code` and a
  `unused_mut` in `symbols.rs`, both older); `check-settings`, `check-plan`, `check-deps`,
  `check-server`, `check-lockfile`. `cargo run -p xtask -- web --smoke --package` passed in
  Playwright's headless Chromium: the fixture's 9.16 MB wasm (no `wasm-opt` here) packed to
  1.66 MB of brotli and 2.51 MB of gzip, the page found `game.<hash>.js`,
  `game_bg.<hash>.wasm` and `content.<hash>.mpak`, the module, wasm and package arrived as
  their `.gz`, the marker turned green from the package's texture, the page without its
  package named `content.<hash>.mpak` and the 404, and two runs wrote the same hashes. The
  plain `web --smoke` still passes.
- Not run here: `cargo run -p xtask -- ci` (Windows cannot run it) and `cargo deny` (not
  installed). `wasm-opt` is not installed here, so the `Ran` path is untested beyond its
  error and fallback handling. `agent_surface::tests::pack_then_verify_then_tamper` fails on
  Windows on `main` too (a `\` in the image path); this WP does not touch it.
- Provisional on: BUILD-30, IO-16 (and theirs: PLAT-24, VER-31).

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch32-ruling.md Q1: deny passes in b15a and the licences are accepted. `cargo deny check licenses bans` passes with `brotli` and its three crates
  (BSD-3-Clause AND MIT; BSD-3-Clause; BSD-3-Clause OR MIT), and the licences are accepted.
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch32-ruling.md Q3 (binaryen 123; 108 fails, filed as PKG-27, F2). With binaryen installed, `cargo run -p xtask -- web --smoke --package` reports
  `wasm-opt -Oz` with a smaller wasm and the smoke still passes (the `--enable-*` feature flags
  are Rust 1.99's wasm32 defaults).
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. Upload a release folder to a static host (GitHub Pages or itch.io) and play it
  in desktop Chrome; on a host that reads `_headers` (Netlify or Cloudflare Pages), the hashed
  files come back with `immutable`.
- Person check (carried from BUILD-30 and IO-16; delegated, Decision Maker, 2026-11-29: already on VER-23, reviews/done-sweep/batch32-ruling.md row 11): play the `2d_top_down` starter's web build in
  desktop Chrome.
- Person check (carried from VER-31; delegated, Decision Maker, 2026-11-29: VER-36, reviews/done-sweep/batch32-ruling.md row 11): approve the fixture's golden screenshot.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md); [web-play.md](../../web-play.md).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 11 and Q1, Q3: `reviews/done-sweep/retro-PKG-24.md` approve; the licences accepted; `wasm-opt -Oz` met with binaryen 123; filing: PKG-27, a minimum wasm-opt version (F2); carry: the static host to VER-23 (P1); record `reviews/done-sweep/PKG-24.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

**Later (APIPE-50b).** The web release also takes `content-etc2.mpak` (`xtask web --content-etc2`): hashed and shipped like `content.mpak`, refused without it, and listed with it in `<meta name="euc-content-variants">` for the page's choice (`content_variants`).

### PKG-25 Notices for code ported into first-party crates ship with the game

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | POST-06 | done |

**Goal.** Filed by the POST-06 done ruling (`reviews/done-sweep/batch27-ruling-B.md` P-POST-06b and C1; `reviews/done-sweep/retro-POST-06.md` S1). AMD's MIT
notice for FSR 1 is in `fsr.rs` and `engine/licence_texts/fidelityfx-fsr.txt`, but
`euc_package::notices::crates_from_metadata` gives first-party crates no text, and `licence_text`
reads `--licence-texts` only by a third-party crate's name, so the file is never read. `FSR_WGSL`
is compiled into every binary that links `euc_post`. Add a list of notices for code ported into
first-party crates (`engine/licence_texts/ported.ron`: crate, notice file and why), written into
the package's third-party notices whenever the game links that crate.

**Release gate.** This must land before any game that links `euc_post` ships a release build to
players, web builds included (`reviews/done-sweep/batch27-ruling-B.md` C1). Until it does, the client-ship pack check (the one PKG-23
extends) refuses a package that links `euc_post` without the FSR notice.

**Tests.** A package linking `euc_post` carries the FSR notice, and the client-ship pack check
refuses one that does not. A `check-licences` (or deny-step) line fails when a file under
`engine/licence_texts/` is neither a crate's override nor on the ported list.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (notices), POST-06.

**Built.** `engine/licence_texts/ported.ron` lists code ported into first-party crates
(`krate`, `notice`, `why`); its one entry is `euc_post` with `fidelityfx-fsr.txt`. `euc_package`
embeds the list and each notice at build time (`PORTED_RON`, `PORTED_TEXTS`,
`notices::ported_notices`), so a pack never depends on `--licence-texts` or on whether the engine
crates reach a game as path or git dependencies. `Notices::new` keeps the entries whose crate the
build links, writes each into `NOTICES.txt` under "Code ported into first-party crates" (with its
`why` and the full text) and lists it in `notices.json` (`ported`: crate, notice, text hash), and
refuses a build that links such a crate without its notice text. Every pack goes through
`Notices::new`, the desktop archive, the store builds and the web release, so the client-ship pack
is refused too. A build that does not link `euc_post` carries nothing new. Tests (`euc_package`
`src/notices.rs`): `a_package_linking_euc_post_carries_the_fsr_notice`,
`a_package_linking_ported_code_without_its_notice_is_refused` (`Notices::with_ported` with the
text taken away), and `every_licence_text_is_an_override_or_a_ported_notice`, which fails when a
file under `engine/licence_texts/` is neither a locked crate's override (`<crate>.txt` or
`<crate>-<version>.txt`) nor on `ported.ron`, or when the list and the embedded texts disagree.
It runs with the crate's tests in `xtask ci`, in place of a separate `check-licences` step.

The release gate (batch27-ruling-B C1) is met.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` PKG-25, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/PKG-25.md`.

### PKG-26 Publish and strip the shared libraries a pack ships

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PLAT-17 | done |

**Scope.** Since PLAT-17 a Linux crash report lists every loaded shared library with its GNU
build-id, so a frame in a game's plugin or an engine `.so` is rebased to that library. The packer
publishes symbols for and strips only the executable today (TELE-06 PR review): a runtime shared
library in a shipping pack (`pack`, `build_server_image`) ships with its symbols and has no table
in the store, so its frames are never named. Publish each shipped ELF shared library's table
(and debuginfo with `--debuginfo`) under its own build-id and strip it, with the same checks as
the executable (same id after the strip, no `.symtab` or `.debug_*`, no build-machine paths),
before hashing and signing. A library with no build-id is refused unless `--no-symbols`. Test: a
pack with a fixture `.so` publishes its table and ships it stripped, and a crash inside it is
named through `symbolicate_report`.

**Spec.** Module spec, symbols and crash reports; PLAT-17's Built paragraph in the platform build
spec.

**Built.** `pack` (`src/pack.rs`) takes each runtime file of a Linux pack whose name is a shared
library's (`*.so`, or `*.so.` and dot-separated numbers: `is_shared_library_name`) and whose bytes
start with the ELF magic through `symbols::prepare_executable`, the executable's one path: a
shipping pack refuses one that holds a build-machine folder (PKG-15, against the executable's
workspace); `--symbols` publishes its table, and with `--debuginfo` the unstripped file, under its
own GNU build-id, strips it with `llvm-objcopy` and refuses it if it kept a `.symtab` or a
`.debug_*` section or changed id; `--no-symbols` strips it; a dev pack with no choice copies it as
built. This happens as it is staged, before anything is hashed or signed. A library with no
build-id is refused when symbols are published, the error naming its path in the image, and is
stripped when they are declined. `builds/<build id>.json` lists each published library beside the
executable under its path in the image (`plugins/libgame.so`), so `symbolicate_report` names a
frame in it from its own table. Runtime files that are not ELF shared libraries are copied as
before. `build_server_image` ships only the server binary and its notices, so it has no shared
library to publish; a server assembled onto a base image is P3 work (module spec, Still to do).
Tests: `tests/symbols.rs` `a_shipped_shared_library_is_published_and_stripped` (a one-function
`cdylib` the test compiles with the toolchain, beside a text file: published and stripped with the
same id, signed as shipped, kept whole with `--debuginfo`, listed in the release after the
executable; a crash report whose frame is at the library's load address plus its function's
offset is named `fixture_lib_work+0x4`; declined, it ships stripped; a library linked with
`--build-id=none` is refused by path when publishing and ships stripped when declined) and
`pack::tests::shared_libraries_are_known_by_name`. The crash frame is a report the test writes,
not a live crash: a crash inside a loaded library is PLAT-17's `euc_platform` test, and loading
one here would need `unsafe`, which this crate forbids.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 9: MARK; built in #962 (`64c7ba2b7`); retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### PKG-27 A minimum wasm-opt version

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | PKG-24 | done |

**Goal.** Filed by the PKG-24 done ruling (`reviews/done-sweep/batch32-ruling.md` F2; `reviews/done-sweep/retro-PKG-24.md` S1).
`optimise_wasm` (`euc_package/src/web.rs`:469 to :523) keeps any output that starts with `\0asm`
and is no larger (:501); binaryen 108 wrote a wasm that fails in `__wbindgen_init_externref_table`,
and 123 works (`extra-b32-ruler.log` parts 2 and 3). Parse the version `wasm-opt --version`
already returns; below a tested minimum skip the step and say so in the report, as for
`NotInstalled`, naming the found and the required version. Record the lowest version that passes
the packaged smoke.

**Tests.** A fake `wasm-opt` printing "wasm-opt version 108" is skipped with the report's line, and
the release still packs.

**Built.** `euc_package::web::WASM_OPT_MIN_VERSION` is 110. `optimise_wasm` reads
binaryen's release number from `wasm-opt --version` ("wasm-opt version 123 (version_123)"); below
the minimum, or when no number can be read, it does not run the tool and returns
`WasmOptOutcome::TooOld { version }`, whose report line names the one found and binaryen 110 and
says how to install a newer one. The wasm then packs as wasm-bindgen wrote it. The lowest version
that passes the packaged smoke (`xtask web --smoke --package`, the 2D fixture in headless
Chromium, with the minimum set to 0 and each upstream release tarball named in `EUC_WASM_OPT`):
108 and 109 fail at load in `__wbindgen_init_externref_table`; 110, 111, 112, 116 and 123 pass
(`ci-logs/p4w/pkg27-wasm-opt-versions.log`). Tests: `the_wasm_opt_version_is_binaryens_release_number`
and `an_old_wasm_opt_is_not_run` (a fake `wasm-opt` printing "wasm-opt version 108" is never run on
the wasm, the report names 108 and 110, and the release packs). CONTRIBUTING.md names the minimum.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md), PKG-24.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch47-ruling-a.md` A2: MARK; record `reviews/done-sweep/PKG-27.md`, built in #877 (`ed0a1d05`), `reviews/p4w-pr877-review.md` (N1, N2 done in 6e1a15e8; N4 met: the versions log names its code and the 120 section is closed), on the full ci at 356e91b5. Every dependency is `done`.

### PKG-29 The packer checks its own build's features

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | BUILD-24 | done |

**Goal.** Filed by the BUILD-24 done ruling (`reviews/done-sweep/batch36-ruling-a.md`, § BUILD-24). `euc-package`'s `build_release` (`src/bin/euc-package.rs`) calls `euc_build::check_shipped_features` on the build it is about to make, so `euc-package package` run directly (not through `xtask package`) is checked too. `server_image` reads `euc_build::is_test_only_feature` instead of its own copy, and the copy and its pin test go. The `euc_package` → `euc_build` peers entry in `engine/layers.ron` gets its architect approval at this WP.

**Done when.** A fixture game with a test-only feature fails `euc-package package` naming the feature; `cargo run -p xtask -- ci` passes.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md), BUILD-24.

**Built.** `build_release` (`src/bin/euc-package.rs`) calls `check_ship_features` first, before the
binary-target check and the `cargo build`: `euc_build::check_shipped_features` over a `ShipTree`
of the game's workspace (`<engine>/Cargo.toml`, the game crate, the pack's target triple, the
`--features` as the packer passes them to cargo, and `--locked` when the workspace has a
`Cargo.lock`), running `cargo tree` in that workspace. A refusal names each feature and what turned
it on and ends the command before anything is built; a pass prints `ship features ok: <game> ...`.
A pack given `--binary` builds nothing and is not checked here (`xtask package` still checks it).
`server_image` imports `euc_build::is_test_only_feature`; its `TEST_FEATURE_PREFIX`,
`TEST_ONLY_FIXTURES` and `is_test_only_feature` copies are gone, and so is xtask's
`soak::tests::the_rule_matches_the_server_images`, which pinned them. `euc_package` gains
`euc_build` as an optional dependency under `tools`; `engine/layers.ron` lists
`("euc_package", "euc_build")` as an L5 peer edge, and both module specs name it
(packaging-deployment Depends on, build-system Used by). Tests: `tests/ship_features.rs`, which
writes a game workspace (an engine-like crate with `test-net` and `test-crash-gate`, and a game
with a binary) and runs the built `euc-package`: a game that turns `test-net` on is refused naming
`fixture_engine/test-net (turned on by fixture_game)` with no build run and no target folder made;
`--features fixture_engine/test-crash-gate` is refused naming `--features`; a clean game passes the
check and goes on to `cargo build`. The new edge widens `xtask`'s affected-crate selection: a
change to `euc_build` now reaches `euc_package` and, through the dev edges that reach it
(`euc_verify`, `euc_engine_mcp`), most of the workspace, which `euc_build`'s own manifest had
avoided by keeping its `euc_package` edge a dev-dependency; `affected::tests` asserts the new
reach.

Person check, met: the architect (delegated) approved the `("euc_package", "euc_build")` peers entry in `reviews/p4-batch957-965-architect.md` §2; its C1 (`euc_build` leaves `no_plugin_process`) is met.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 8: MARK; built in #962 (`64c7ba2b7`); the peer edge approved (architect, delegated) in `reviews/p4-batch957-965-architect.md` §2, its C1 met; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### PKG-30 The packer reads line tables

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | TELE-20, PKG-29 | done |

**Goal.** Filed by the TELE-20 done ruling (`reviews/done-sweep/batch44-ruling-a.md` TELE-20). TELE-20 gave symbolicated crashes a file and line at ingest, and named three packer hooks it left
unbuilt. After this WP:
- (1) `euc-package symbolicate` turns on `euc_diagnostics/debuginfo` and calls
  `symbolicate_located` with `LineTables::locate_return_addresses` over the store's `debuginfo`,
  so the command line shows lines as ingest does;
- (2) a shipping pack of an ELF target stores `debuginfo` by default, or publishes a compact line
  table beside the symbol table;
- (3) `build_release` builds through `euc_build::BuildProfile::plan`, so it gets the shipping
  profile, the line tables and PKG-15's remap. This shares `build_release` with PKG-29; build
  them together or in order.

**Read first.** TELE-20's Built paragraph and Still open; PKG-29; `euc_package` `symbols.rs`
and `build_release`; `euc_build::BuildProfile::plan`.

**Change.** `euc_package`: `src/symbols.rs`, new `src/release_build.rs`, `src/lib.rs`, `src/bin/euc-package.rs`, `Cargo.toml` (`tools` turns on `euc_diagnostics/debuginfo`), `tests/symbols.rs`, `tests/ship_features.rs`. `euc_build/src/profile.rs` (`BuildHost::detect`, `BuildPaths::detect`, `BuildProfile::get_or_engine`); `xtask/src/build.rs` uses them.

**API.** `symbols::MAX_DEBUGINFO_BYTES`; `SymbolsPolicy::publish(store, shipping, debuginfo, no_debuginfo)`; `release_build::{RELEASE_PROFILE, release_build_plan}`; `euc_build::BuildHost::detect`, `BuildPaths::detect`, `BuildProfile::get_or_engine`. The command gains `--no-debuginfo`.

**Tests.** `tests/symbols.rs` `symbolicate_shows_file_and_line_from_the_stored_debuginfo` (a fixture built with line tables: names only without debuginfo, `fixture.rs` and a line in `crash_here` with it) and `a_shipping_pack_stores_debuginfo_by_default`; `release_build` `the_pack_build_is_the_shipping_profile_with_line_tables_and_the_remap`; `ship_features` `a_clean_game_passes_the_check_and_is_built` now sees the profile's build line.

**Settings.** None.

**Done when.** `cargo test -p euc_package` with a test for each, and `cargo run -p xtask -- ci`.

**Review.** No shipping build links gimli (only the packer's `tools`); the server image keeps debuginfo by default as a shipped build; a game workspace with no `ci/profiles.ron` uses the engine's.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md),
[telemetry-liveops.md](../../modules/build-ops/telemetry-liveops.md) (crash symbolication).

**Built (review).** All three hooks. (1) `symbolicate_report` reads the store's debuginfo for file and line, as ingest does; the packer's `tools` turns on `euc_diagnostics/debuginfo`. (2) `--symbols` on a shipping pack and on every server image keeps the unstripped file by default; `--no-debuginfo` opts out. Chosen over a compact line table beside the symbol table: ingest and the command already read the file, and a new store format can come with TELE-11's production ingest. (3) A pack without `--binary` builds through `BuildProfile::plan` with `client-ship` (the workspace's profiles, else the engine's built in), so it gets line tables and PKG-15's remap; the machine detection moved from xtask into euc_build. `cargo test -p euc_package --features tools` and `-p euc_build` pass, and `xtask`'s build tests.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 13: MARK; built in #1071 (`35b42a676`). Retro read. The unstripped file in the symbol store, chosen over a compact line table, is confirmed; the shipped binary stays stripped and gimli comes in only through the packer's `tools`. `symbolicate_shows_file_and_line_from_the_stored_debuginfo`, `a_shipping_pack_stores_debuginfo_by_default`, `the_pack_build_is_the_shipping_profile_with_line_tables_and_the_remap` and `a_clean_game_passes_the_check_and_is_built` pass. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### PKG-31 A web release with a threaded variant, its headers and its loader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PKG-24, BUILD-43, KERN-33 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** With `package.web_threads` on, `euc-package package --target web` ships both variants and
a loader that picks one. With it off (the default), the release is byte-for-byte what it is today.
The ruling is `reviews/kern33-threads-ruling.md` (Q2, Q3).

- **Loader.**
  - The page lists its modules in `<meta name="euc-wasm-variants">`, threaded first.
  - Its loader takes the threaded one only if all three hold:
    - `self.crossOriginIsolated === true`;
    - `typeof SharedArrayBuffer === "function"`;
    - a shared `WebAssembly.Memory` can be made.
  - `?euc-threads=0` forces the single-threaded module.
- **Headers.** `_headers` gains isolation headers by `package.web_isolation`:
  - `coop-credentialless` (default): `Cross-Origin-Opener-Policy: same-origin` and
    `Cross-Origin-Embedder-Policy: credentialless`;
  - `coop-require-corp`: the same with `Cross-Origin-Embedder-Policy: require-corp`;
  - `document-isolation`: `Document-Isolation-Policy: isolate-and-credentialless`, for pages that
    must stay embeddable or open popups.
  Each hashed file is precompressed and cached as PKG-24 does.
- **Settings.** Declare in `packaging-deployment.settings.ron` (section "Web", scope Project,
  phase 5, not live until read):
  - `package.web_threads`: Bool, default false;
  - `package.web_isolation`: Enum (`coop-credentialless`, `coop-require-corp`,
    `document-isolation`), default `coop-credentialless`.
- **Docs.** `docs/games.md` "Browser builds" gains a hosting table:
  - Netlify and Cloudflare Pages read `_headers`;
  - GitHub Pages gets the single-threaded build only;
  - itch.io's opt-in "SharedArrayBuffer support" embed option;
  - portals that frame the game, and Document-Isolation-Policy for them;
  - the popup and third-party iframe costs from the ruling's Q2 table.

**Tests.**

- A release with `web_threads` off is identical to today's: an existing golden or a byte compare.
- With it on: both modules are present, the meta lists them in order, `_headers` holds the right
  lines for each mode, and the hashed files are cached for a year.
- The loader's choice is a pure function, tested under each combination of the three checks.

**Done when.** The settings are read (`live: true`), and the release and the docs are as above.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (web release);
[web-play.md](../../web-play.md) ("Packaging and hosting").

### PKG-32 A swap whose first rename failed is not reported as finished

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PKG-06 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-a1-ruling.md` row 12 (PKG-06), as PKG-31 there;
renumbered at marking, since `reviews/kern33-threads-ruling.md` took PKG-31. `apply` writes
the journal as `Swapping` before it renames the install to `old/`. If that rename fails (on
Windows, a file held open), the install is untouched, but the next `recover` or `Patcher::open`
sees the install present, reports `Recovery::Finished`, and deletes the verified staging and the
downloads, so a launcher believes the new build is installed.

**Read first.** PKG-06's Built paragraph; `euc_package/src/apply.rs` (`apply_until`, `recover`, `link_or_copy`, `set_executable`) and its tests `a_swap_cut_between_its_renames_is_finished_or_rolled_back` and `an_interrupted_download_and_apply_resume_where_they_stopped`; `PackageManifest::from_bytes`.

**Change.** `engine/crates/build-ops/euc_package/src/apply.rs` only.

**API.** None: `Recovery` keeps its variants; a swap that never moved the install is `Recovery::Nothing`.

**Steps.** `recover` reports `Finished` only when the install's manifest hash is the journal's
`to` (or `old/` holds the previous build); a swap that never moved the install resumes from
staging or reports that nothing changed, keeping the downloads. On a resumed apply, a staged
file that is a hard link into the install is not `chmod`ed (its mode is the old file's).

**Tests.** A swap whose first rename fails: the install is the old build, `recover` does not report `Finished`, and the next apply swaps without downloading again; a resumed apply leaves a linked file's mode.

**Settings.** None.

**Done when.** A test where the first rename fails: the install is the old build, `recover`
does not report `Finished`, and the next `apply` swaps without downloading again; the
hard-link mode test; `cargo test -p euc_package`; `cargo run -p xtask -- ci`.

**Review.** `recover` never deletes staging or downloads unless the install is the journal's build or the old build is aside; no `unsafe` (module rule 5).

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (patching).

**Built (review).** `recover` (`euc_package/src/apply.rs`) reports `Finished` for a present install only when its manifest reads with the journal's `to` hash or `old/` holds the previous build. Otherwise the first rename never moved the install: the journal goes back to `Staging`, the staging and downloads stay, and it reports `Nothing`; the next apply resumes from the staging. A resumed apply skips the `chmod` of a staged file that is the same file (device and inode, unix) as the install's, so a link keeps the old file's mode. Tests: `a_swap_whose_first_rename_failed_is_not_finished` (a test-only `StopAt::FirstRenameFails`; the install stays old, `recover` says `Nothing`, every planned chunk is still in the cache, and the next apply resumes the staged files, rebuilds none and installs the new build) and `a_resumed_apply_leaves_a_linked_files_mode` (unix: a linked file set to `0o600` keeps it). Both fail with the old code.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 16: MARK WITH CARRY (VER-23); built in #1078 (`29934cdd2`). Retro read. `a_swap_whose_first_rename_failed_is_not_finished` and `a_resumed_apply_leaves_a_linked_files_mode` pass. The case the WP was filed for, a first rename refused on Windows because a file is held open, is carried to VER-23: the test stops the rename by a test hook, and the mode test is unix-only. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### PKG-33 The patcher refuses a build older than the install

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | PKG-06, PKG-14 | todo |

**Goal.** Filed by the IO-24 ruling (`reviews/io24-ruling.md` §4, §6). A native install's real
rollback hole: `Patcher::apply` (`apply.rs`) accepts any validly signed manifest, so an older
signed release can be applied over a newer install. The signed manifest carries a release
sequence number, and `Patcher::apply` refuses a manifest whose sequence is not above the
installed one, unless a signed rollback marker allows it.

**Tests.** An older, validly signed manifest is refused before anything is written; a signed
rollback marker lets it through.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (patching).

### PKG-34 The release page pins its module and wasm

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PKG-24, IO-24 | todo |

**Goal.** Filed by the IO-24 ruling (`reviews/io24-ruling.md` §6). `pack_web` writes Subresource
Integrity (`integrity="sha384-..."`) on the hashed module script, and the page hands `init` a
`Request` for the wasm with its `integrity`. This matters once the module and wasm are served
from an origin other than the page's.

**Tests.** The page check sees the attributes, and a changed wasm fails to start in the smoke.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (web
release).

### PKG-35 A package records its engine commit

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PKG-07 | todo |

**Goal.** Filed by the PKG-07 ruling (`reviews/pkg07-ruling.md`). `cert report` takes the engine
commit from the caller, so nothing proves that the gate reports are of the engine in the package.
The manifest, the server descriptor and the web release's report gain the commit of the `euc_*`
crates the build used, from `cargo metadata` (a git dependency's revision, or a path dependency's
`HEAD`, with a dirty tree marked). It is left out when unknown, so older manifests hash as before.
`cert report` then takes the commit from the package and refuses a dirty one.

**Tests.** A package of a git dependency and of a path dependency records the right commit; a dirty
tree is marked and refused by the report; a manifest without the field reads and hashes as before.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (Server images
and certification).

### PKG-36 Release needs a ready report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | PKG-07, PKG-35, IO-37 | todo |

**Goal.** Filed by the PKG-07 ruling (`reviews/pkg07-ruling.md`); the spec's v2 line "Certification
report blocks release". `--upload` refuses a build without a `Ready` report for its build key.
`package_cert_report`, a read-only tool, lists a checklist's gaps. Rows for the compiled-in content
key (IO-37) are added, which needs a person.

**Tests.** An upload without a report, with a `Blocked` one and with another build's is refused; the
tool writes nothing and never signs off a row.

**Spec.** [packaging-deployment.md](../../modules/build-ops/packaging-deployment.md) (Server images
and certification; Agent surface).

## Module rules for implementers

1. Signing keys and store credentials are never read from, or written to, the repository.
2. Packs are deterministic: the same inputs give the same bytes.
3. `.mpak` bytes come only from io-streaming's `PackageFormat`.
4. A shipping manifest never contains dev-only assets.
5. `#![forbid(unsafe_code)]`.
