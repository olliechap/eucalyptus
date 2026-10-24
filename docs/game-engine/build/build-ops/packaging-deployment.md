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
- PKG-01 (review): manifest format 2 records each `.mpak`'s Merkle root and whether it is signed
  (`mpak_roots`); `verify_install` checks a `.mpak` through its root, blocks and signature instead
  of its whole-file hash, and format 1 manifests still verify. `euc_io` is no longer behind `tools`.
- PKG-02 (review): a pipeline's `Package([...])` step runs `xtask package` under
  `build.pre_merge_timeout_min` (`PipelineStep::time_limit`), and `xtask ci --pipeline <file>`
  runs a pipeline other than `pre-merge.ron`. The engine MCP server's `package` surface has
  `package_pack` (`asset.write`: a sideload image and zip for this machine, signed with a dev key
  the server makes in memory on its first pack) and `package_verify` (`asset.read`: an image or an
  archive against that key). Nothing reads a key from the repository or uploads.
- **Missing:** a warm-up that lasts past the first launch (needs the RHI's on-disk pipeline
  cache, RHI-05) and its loading-screen progress, real signing and store upload (need a person with
  certificates and accounts), the delta applicator and live patch, DLC, the mod packer, console
  targets, server images, certification reports. Settings: 4
  keys, 2 live.

## Work packages

### PKG-01 Record `.mpak` Merkle roots in the manifest

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | IO-03 | review |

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

### PKG-02 `CiStep::Package` and an agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-08 | review |

**Goal.** A pipeline can run a sideload pack of a game as a step, and agents can run a pack and
verify an archive through `package_pack` and `package_verify` tools (with a dev key generated per
run).

**Tests.** A fixture pipeline with a package step; contract tests for the two tools.

**Done when.** `cargo test -p euc_package -p euc_build -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** No tool uploads or uses a key from the repository; `package_pack` needs a write permission.

### PKG-03 Server container image

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | BUILD-07, KERN-10 | todo |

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

### PKG-04 Warm-up that lasts past the first launch

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | RHI-05 | todo |

**Goal.** The first-launch warm-up writes the RHI's on-disk pipeline cache, later launches reuse it,
and a loading screen shows warm-up progress through the existing progress callback.

**Read first.** `warmup.rs`, `prewarm.rs`; RHI-05; `prewarm::warm_install_with`.

**Tests.** `second_launch_skips_compiled_pipelines`, `driver_change_reruns_warmup`,
`progress_reports_monotonic`.

**Done when.** `cargo test -p euc_package -p euc_rhi`; `cargo run -p xtask -- ci`.

**Review.** The first-launch hitch gate on the reference GPU needs a person with that GPU; record it
as not run if none is available.

### PKG-05 Real signing and store upload runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | PKG-01 | blocked: needs a person with signing certificates and store accounts |

**Scope.** Run code signing, notarisation and a store upload end to end with real credentials held by
a person, and record what changed in the module spec. No code is expected unless the real tools
disagree with the stand-ins.

**Spec.** Module spec Implementation status, "Still to do".

### PKG-06 Delta patches and the patch phase

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PKG-01 | todo |

**Scope.** The delta applicator for `PatchPlan`, the `CurrentCell` patch phase, one-byte patch tests,
resume after an interrupted patch.

**Spec.** Task slicing step 4; module spec Patching.

### PKG-07 Certification checklist report

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BUILD-13 | todo |

**Scope.** A checklist report wired to gate ids, with clause ids and our own paraphrases (no vendor
document text); a missing gate fails the report.

**Spec.** Task slicing step 8; invariant 6.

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
entitlements.

**Spec.** Task slicing step 10; [Evolution path](../../modules/build-ops/packaging-deployment.md#evolution-path) v2.

### PKG-10 Console export

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | RHI-17, PKG-07 | blocked: decision (console SDK access) |

**Scope.** Console package targets behind the first console backend.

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
| P3a | S | — | review |

**Scope.** The `package_*` tools live in `euc_engine_mcp/src/package.rs` today. Move them into `euc_package`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

## Module rules for implementers

1. Signing keys and store credentials are never read from, or written to, the repository.
2. Packs are deterministic: the same inputs give the same bytes.
3. `.mpak` bytes come only from io-streaming's `PackageFormat`.
4. A shipping manifest never contains dev-only assets.
5. `#![forbid(unsafe_code)]`.
