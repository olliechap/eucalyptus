# Packaging and deployment (`euc_package`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | build-ops |
| Layer | L5 Product and services |
| Crate(s) | `euc_package` (manifests, chunk store, patch planner, platform targets, mod packages, certification data, image descriptors); `euc_keycopy` (the key copier a server pod's init step runs, PKG-16) |
| Depends on | [build-system](build-system.md) (`BuildProfile`, cooked build IDs; `euc_build`'s shipping feature rule under `tools`, a same-layer peer edge at L5, PKG-29), [io-streaming](../assets/io-streaming.md) (`PackageFormat`, `.mpak`), [asset-pipeline](../assets/asset-pipeline.md) (`CookedArtifact`, `CookTarget`), [asset-database](../assets/asset-database.md) (`ContentHash`, `AssetId`, `.mreg`, `Provenance`, the attribution list), [scripting](../gameplay/scripting.md) (`ModManifest`, `AotTarget`), [materials-shaders](../rendering/materials-shaders.md) (PSO manifest artefact, opaque; its `PsoPrewarmer` behind the `prewarm` feature), [rhi](../rendering/rhi.md) and [platform](../core/platform.md) (the device and cache folder of the first-launch warm-up, behind `prewarm`) |
| Used by | Players and live-ops. Lower layers read its outputs as files, with no crate edge: [platform](../core/platform.md) (store installs); scripting's mod loader reads `.mmod` and the installer runs the materials prewarm step (both are in Depends on). The game client (`euc_client`, owned by [runtime-kernel](../core/runtime-kernel.md#game-client)) calls `prewarm::warm_pipelines`, a same-layer edge at L5 that runs one way: this crate does not depend on the client. [online-services](../networking/online-services.md) takes the server image digest and UGC metadata as data |
| Phase first needed | P1 (desktop archive spike), v1 by P2, v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `euc_package` builds the P1 signed desktop archive and the P2 PC store pieces. `PackageManifest` is canonical RON in `manifest.mpman`: files sorted by path with size, blake3 hash, role and FastCDC chunks, the `.mpak` mounts, the `.mreg` hash, the PSO payload and the notices. `manifest_hash` is blake3 over the file with that field zeroed, so the same inputs give the same bytes. `manifest.sig` is a detached ed25519 signature. Key files must live outside the project, and a dev key cannot sign or pass verification for a shipping manifest. `Packager::pack` stages the per-OS image (a `.app` bundle on macOS), hashes and chunks files on the kernel job pool, and signs the manifest. `write_archive` writes the zip in path order with fixed timestamps and modes, so two packs match byte for byte. `verify_archive`, `extract_archive` and `verify_install` fail closed on a bad signature, a changed, missing or extra file, or a lost execute bit. Code signing runs `signtool`, or `codesign` with notarisation, only when its `EUC_*` variables are set, and otherwise says it skipped and what to set. `crates_from_metadata` lists linked crates from `cargo metadata` (no build, dev or proc-macro crates) with their licence texts, and content rows come from a RON or JSON list. A crate that publishes no licence file gets the standard text of each licence its SPDX expression needs (MIT, Apache-2.0, BSD-3-Clause, Zlib, OFL-1.1, Ubuntu-font-1.0; the first held choice of an `OR`), with its manifest authors as the copyright line. A crate with no licence text or a content row with no licence fails the pack, which writes `NOTICES.txt` and `notices.json`. Code ported into a first-party crate (FSR 1 in `euc_post`) is listed in `engine/licence_texts/ported.ron`, which `euc_package` embeds with each notice; a pack writes the notice of every listed crate the game links into `NOTICES.txt` and `notices.json`, and refuses one that links such a crate without it (PKG-25, done). `ChunkStore` stores FastCDC v2020 chunks at `chunks/aa/bb/<hex>`, and a golden test pins the cut points. `PatchPlan` lists missing chunks, boot files first. `StoreUploader` has `Sideload` (the zip), `SteamPipe` (a depot content folder and build scripts that never set a build live) and `FirstPartyDepot` (the chunk store and signed manifests, with `install_from_depot`). Upload stops before running any store tool unless `--upload` is given and `EUC_STEAMCMD` with `EUC_STEAM_LOGIN`, or `EUC_DEPOT_SYNC`, are set outside the repo. It then says what to set. `PsoWarmup` passes each `pso_manifest.ron` entry to a `PipelinePrewarm`, reports progress, resumes after a cancel, and records the payload and `DriverId` so it runs again only after a change. `euc-package` and `cargo run -p xtask -- package` build the game in release, or take `--binary`, and write the archive and notices or a store build. Given a content cook's output, `--content` ships its `content.mpak` and `notices/` (the content's licence texts, credits and source list) in the package's `content/` folder and leaves the cook's manifest and licence report behind (`COOK_REPORTS`). The report gives the content rows unless `--content-licences` names another list, and `NOTICES.txt` carries each licence text from `notices/` once (`Notices::with_content_texts`), which `notices.json` lists by hash. A game that ships its source content gives its folder instead, and its `.meta` files (the asset database's sidecars) are left out, since a package never holds the database. `package.jobs` and `package.chunk_avg_kib` are read from `config/packaging-deployment.ron`. The playtest workflow (`.github/workflows/playtest.yml`) packages any game in `engine/games/`. CI first runs a playtest cook of its content (`eucalyptus-cook cook --target pc-client --playtest`), which stops the build on a budget or provenance error, and packs the cook's output: `content.mpak` and its notices, with its licence report as the content notices. A game loads the package through the game client's `Content`, with the same calls that load `content/` from cargo ([asset pipeline](../assets/asset-pipeline.md)), so a game plays the same from its package as from cargo, with the same sounds and files (the P2 game, removed in October 2026, did; its screenshots differed only where the cook quantised its characters' meshes and clips). CI then writes the PSO payload with no GPU for every game (`euc-materials pso-payload`, through `euc_materials::PsoCook`, with the game's `content/materials/` when it has one), and packs it with `--pso`. With the `prewarm` feature any game runs the first-launch warm-up in one call, `prewarm::warm_pipelines(game, &device)`, and the engine's game client (`euc_client`, [runtime-kernel](../core/runtime-kernel.md#game-client)) makes that call when it opens a game's window, so a game on the client links it through the client. On first launch, and after a driver or payload change, it finds the package root from the executable, and `PsoWarmup::checked_install` reads the manifest only when its own hash matches and the payload only when every payload file's size and hash match. It then hands each entry to `PsoPrewarmer::prewarm_entry` through `PrewarmFn` on the game's device, before the material runtime asks for its pipelines, and keeps the record in the game's cache folder. A game's own materials are in the payload it was packed with, so the call is the same for every game. A game calls it on its window's device (the P2 game's four pipelines took about 0.1 s on the software Vulkan driver). Run from cargo, a game finds no package and skips the warm-up.

**Done (Merkle roots in the manifest, PKG-01).** Manifest format 2 adds `mpak_roots`: each `.mpak`'s blake3 Merkle root over its blocks, read from the header io-streaming wrote, and whether packaging signed it (`MpakRoot { path, root, signed }`), one per listed mpak in path order. `verify_install` checks a `.mpak` through that root rather than rehashing the file: its size, the header's root against the manifest's, every block against its hash and the root, and its signature with the key that signed the manifest. Nothing here writes `.mpak` bytes; the reading is `euc_io`'s `PackageReader`, which the game-side part of the crate now links (it is no longer behind `tools`). Format 1 manifests, which have no roots, still verify by whole-file hash. Tests: `manifest_records_mpak_root`, `tampered_mpak_block_fails_verify_install`, `old_manifest_still_verifies`.

**Done (CI step and agent surface, PKG-02).** A pipeline step `Package([...])` runs `xtask package` with those arguments, under `build.pre_merge_timeout_min` unless the step sets its own `timeout_min`, and only once the steps before it pass; `xtask ci --pipeline <file>` runs another pipeline file, given relative to `engine/` like the default `ci/pre-merge.ron`. The engine MCP server has a `package` surface: `package_pack` (needs `asset.write`) packs a built binary, with optional runtime files and cooked content, into a sideload image and zip for the host platform under `.eucalyptus/packages/<product>`; `package_verify` (`asset.read`) checks an image folder or an archive. Packs are signed with a dev key the server generates in memory on its first pack and trusts for its verifies; no tool reads a key from the repository, and nothing uploads. Paths must stay inside the project: a path argument is plain `/`-separated names, with no root, drive or UNC prefix, `..`, `\` or `:` on any OS, and it must resolve through links under the project root (PKG-20, done). A link inside a folder being packed, or read for notices, is followed only to a file inside that folder; one that points outside fails the pack, with nothing copied (PKG-21, done).

**Done (agent surface in this crate, PKG-12).** The `package_*` tools (`package_pack`, `package_verify`) live in `PackageSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a game built without `tools` links none of it.

**Done (a warm-up that lasts, PKG-04, done).** The first launch's blocking walk writes the RHI's on-disk pipeline cache (`rhi.pso_cache_path`, RHI-05) through `PipelineCache::save_to_disk` before it records the walk done. Every later launch starts a background boot walk instead (`prewarm::BootWarmup`): each payload entry is requested from the RHI's compile worker without waiting (`PsoPrewarmer::request_entry`), built from the on-disk cache and the driver's blob where the backend has one (Vulkan today), and a run-time request for the same pipeline shares its handle. A driver change, a payload change or an interrupted run brings the blocking walk back. `prewarm::launch_install` chooses, `warm_pipelines` calls it, and both walks report `WarmupProgress`: the blocking walk through its callback, the boot walk through `BootWarmup::progress`, which never goes down. Tests: `second_launch_skips_compiled_pipelines`, `driver_change_reruns_warmup`, `progress_reports_monotonic`.

**Done (the server image, PKG-03, done).** `euc-package package --target linux-server` (this machine's CPU; `linux-server-x86_64` and `linux-server-arm64` name one, all `PlatformTarget::DedicatedServer`) packs a `server-ship` binary given with `--binary` into an OCI image layout `<product>-server-linux-<arch>.oci`, under the plan review's rulings (Decision Maker, 2026-11-09, with the base-image and user person checks delegated). `server_image::build_server_image` writes `oci-layout`, `index.json` and `blobs/sha256/` holding one uncompressed tar layer (`/server/<bin>`, mode 555, and `/server/NOTICES.txt`), the config and the manifest, and `images/server.json`, the `ServerImage` descriptor. The same inputs give the same bytes: tar entries with mtime 0, uid and gid 0, explicit modes and sorted paths, JSON with sorted keys and no whitespace. The config runs as `65532:65532`, never root, with `Entrypoint ["/server/<bin>"]` and an empty `Cmd` for the allocator's arguments, exposes the transport port (`--port`) as `<port>/udp`, and names it in the `org.eucalyptus.health-port` label, since OCI has no health-check field. The proof: `server_image::build_closure` takes the workspace crates and resolved features of the game's build for the target from `cargo tree` over normal edges and their sides from `cargo metadata`; a `client` or `tool` crate, or an `editor` or `tools` feature, refuses the pack, and `FeatureProof { editor: false, tools: false }` is in the labels and the descriptor. With `package.server_base_image` empty (the default; live) the image is `FROM scratch`, so the binary must be a static ELF (no `PT_INTERP`, no `DT_NEEDED`) or the pack is refused; with or without a base, the binary must be an ELF executable (`e_type` 2 or 3) for the target's `e_machine` (62 x86_64, 183 aarch64) with "a dynamically linked server needs package.server_base_image and a base-assembly step". A scratch image has no system certificate store, and the engine's PEM roots (`webpki-root-certs`) are reached only through `rustls-platform-verifier` on wasm32 today, so a scratch server that makes TLS calls needs those roots linked for Linux too (Still to do). A named base (`name` or `name@sha256:<hex>`) is recorded in the `org.opencontainers.image.base.name` and `.digest` annotations and the descriptor says `needs_base: true`. Tests: `tests/server_image.rs` (`server_image_is_deterministic`, `server_image_has_no_client_crate`, the closure from `cargo tree` and metadata, `runs_as_non_root`, the entrypoint names the packed binary, a static fixture packs and dynamic ones are refused while the base is empty, the setting declared and read, the target names).

**Done (symbols are published before the binary is stripped, TELE-06, done).** `PackRequest::symbols` and the command's `--symbols <store>`, `--debuginfo` and `--no-symbols` say what a pack does about its executable's symbols. With a store, `pack` reads the binary's GNU build-id and function table from the unstripped build output, publishes them (`symbols::publish_symbols`, idempotent; other symbols for an id the store has are refused), strips with the toolchain's `llvm-objcopy --strip-all` (`llvm-tools` in `rust-toolchain.toml`; `EUC_OBJCOPY` overrides it), reads the stripped file back and refuses it if it still has a symbol table or a `.debug_*` section or if its id changed, and only then hashes and signs. A shipping Linux package with neither flag is refused, and so is a Linux package for any store but sideload, marked shipping or not; `--no-symbols` strips without publishing; Windows and macOS packages are not refused and record `Unsupported` until TELE-19, which means "not published": their shipping profile strips them at link time (build-system spec). The manifest's `symbols` field (absent from a dev pack, so its bytes are unchanged) records `Published { id }`, `Declined` or `Unsupported`, and `builds/<build id>.json` in the store lists the release's binaries. `euc-package package --target linux-server` takes the same step and needs one of the two flags. A binary the linker stripped has another id and no table, so it is refused: the shipping profiles no longer strip (build-system spec). `euc_package::elf` is the one ELF reader: `elf_info` (PKG-03) moved there, and `ElfFile` reads section headers, `.symtab` and the build-id note with every offset and count checked. `euc-package symbolicate --symbols <store> --report <report.json>` prints a report's frames by name. `package_pack` reports `executable_build_id`. Names are demangled with `rustc-demangle` (`=0.1.28`, MIT OR Apache-2.0, only here under `tools`).

**Resolution (delegated review, 2026-11-13).** A build has two ids with a fixed mapping, because no single id can do both jobs. Code identity is the binary's GNU build-id: symbols are keyed by it and by nothing else, and a crash report names it for each module. Release identity is packaging's `BuildId(u128)`: the manifest records its binary's GNU id, and the symbol store's `builds/<release id>.json` lists a release's binaries. `EUC_BUILD_ID` and telemetry's `BuildId(u64)` stay as they are, and symbolication does not depend on them. PKG-14 brings the run-time id to the release id (reviews/tele06-plan-review.md, R12). A person may revisit this.

**Done (folder links and notices reads, PKG-22, done).** A link to a folder inside a packed folder fails the pack by name, and dependency licence files are read only from inside the crate's own folder (a path crate may also use the workspace), at most 1 MiB each.

**Done (a static key copier for a server pod's init step, PKG-16, done).** `euc_keycopy`, a `server` crate on std and libc only, and its binary `euc-keycopy SRC DST [SRC DST ...]` copy each source to a new target with mode 0600 (set on the handle, whatever the umask), synced, and nothing else: no shell, no `PATH`, no user or group lookup, no options. The target is created with `O_CREAT | O_EXCL | O_NOFOLLOW`, so an existing file, folder or link there is refused and nothing is written through it. A Secret volume's files are links into its `..data` folder, so the source is resolved and refused if it leaves the folder it was named in; the resolved file is opened with `O_NOFOLLOW | O_NONBLOCK` and must be a regular file of at most 64 KiB on the opened handle. A copy that fails after creating its target removes it. Exit 0, 1 on a refusal (the message names the path, never the bytes), 2 on a malformed argument list. `euc-package package --target linux-server --game euc_keycopy` packs it like the server (FROM scratch, user 65532, its closure is `euc_keycopy` alone with no tools, editor or test-only feature), and online services' local cluster (`cluster/up.sh`) builds, packs and imports it by digest and runs it as the fleet's and the services' init steps in place of `alpine/kubectl`'s `sh -c cp`. Tests: `euc_keycopy/tests/copy.rs` (a Secret volume's key copied to 0600, a plain source, an existing target or folder refused and kept, a dangling or live link at the target refused and not written through, a source linked out of its folder or through `..` refused, a folder and a FIFO refused, a large source refused, pairs in order, the binary's exit codes) and `euc_package/tests/server_image.rs` `the_key_copier_s_closure_packs`.

**Done (the packer reads line tables, PKG-30, done).** `euc-package symbolicate` (`symbols::symbolicate_report`) gives each named frame its file and line from the store's `buildid/<id>/debuginfo` through `LineTables::locate_return_addresses` and `symbolicate_located`, as ingest does; a missing, oversized (over 2 GiB) or unreadable file gives names without lines. The packer's `tools` feature turns on `euc_diagnostics/debuginfo`. `--symbols` on a shipping pack (`--shipping`, and every server image) keeps the unstripped file in the store by default (`SymbolsPolicy::publish`); `--no-debuginfo` leaves it out, and a dev pack keeps it only with `--debuginfo`. A pack without `--binary` builds through `euc_build::BuildProfile::plan` with the `client-ship` profile (`release_build::release_build_plan`, the workspace's own `ci/profiles.ron` or else the engine's), so it gets line tables, PKG-15's folder remap and the profile's codegen options; `BuildHost::detect` and `BuildPaths::detect` moved from xtask into euc_build so both builds detect the machine the same way.

**Done (the server's release id, TELE-26, done).** The server image's config `Env` sets `EUC_RELEASE` (`server_image::RELEASE_ENV`, the same name as `euc_telemetry::RELEASE_ENV`, which a test pins) to the image's `build_id` in 32 hex digits, after `EUC_ACCEPTED_MANIFESTS` when that is set; the dedicated server host reads it for its telemetry, since a server image has no installed manifest for `installed_release`.

**Done (the server image refuses test-only features, PKG-18, done).** A server image's feature proof refuses every `test-*` feature and the ECS determinism fixtures on any crate, naming each one, and records `test_only: false`. `xtask check-test-hooks` applies the same rule to the session hosts.

**Done (no build-machine paths ship, PKG-15, done).** A shipping executable that holds this machine's home, rustup or Cargo folder, the workspace it was built in, or any machine's Cargo source folder is refused at pack time, naming the first one. Shipping build profiles remap those folders for rustc and for C and C++ build scripts (build-system spec); an MSVC target's C code is built with `clang-cl` for it (PKG-23, done). `euc_build`'s `tests/c_build_script.rs` builds a fixture crate whose build script compiles C with `cc` under a shipping plan's environment: it passes the pack check, and without the plan's C flags it is refused, naming the C file.

**Done (integrity manifests for anti-cheat, PKG-13, done).** `pack` writes `integrity.ron` at the package root after it seals and signs the manifest: the client's anti-cheat `BuildManifest`, derived from the signed `PackageManifest` by `integrity::build_manifest` (the executable, and every `Runtime` file that is a native object by its first bytes: ELF, PE, Mach-O or fat Mach-O, so `libfoo.so.1` counts; bundle files do not). It is unlisted, so the build id does not depend on it, and `verify_install`, the archive, the store layouts and `extract_archive` carry it. A server image accepts a client only from a signed package: `--accepted <image folder or .zip>` with `--trust <key.pub>` verifies it, derives the manifest again and refuses it unless the package's `integrity.ron` matches byte for byte; a loose manifest needs `--accepted-unsigned`, which the image's labels record. Each accepted manifest is placed at `/server/integrity/<id>.ron`, the config's `Env` sets `EUC_ACCEPTED_MANIFESTS` to that folder, and the sorted ids are in the `org.eucalyptus.accepted-manifests` label and in `images/server.json` (`accepted_manifests`, `accepted_unsigned`). The dedicated server reads them at launch through `euc_anticheat_server` ([anti-cheat](../networking/anti-cheat.md)).

**Done (the loading screen draws warm-up progress, PKG-19, done).** `WarmupBar` (`prewarm.rs`) draws the warm-up's progress with the RHI's sprite pipeline: a dark track across the lower middle of the target and a light fill as long as the share of pipelines done. `warm_pipelines_with` hands the first launch's walk's progress to a callback; `euc_client` now makes its swapchain before the warm-up and presents the bar on it between pipelines (at most one every 33 ms, and always the last), and on a later launch keeps `LaunchWarmup` and draws the boot walk's `BootWarmup::progress` over each frame until it finishes. `Client::warmup_progress` gives it to a game's menu; a device loss drops the warm-up with the old device. Test: `tests/prewarm.rs` `the_loading_screen_bar_reaches_total` on lavapipe (the drawn bar grows with each report and is full, 120 of 200 pixels, when progress reaches `total`; the next launch's boot progress drawn over a frame is full too).

**Done (the warm-up bar keeps its buffers, and a game can leave it off, PKG-28, done).** `WarmupBar` makes its atlas and vertex buffer once and writes the buffer only when the fill changes, drawing through `SpriteRenderer::record_kept`, so a boot walk of many frames creates no texture or buffer. `ClientDesc::warmup_overlay` (on by default) leaves the bar off a later launch's frames for a game that draws `Client::warmup_progress` itself; the first launch's loading screen keeps its bar. `LaunchWarmup::boot_bar` decides whether a later launch makes a bar and `LaunchWarmup::overlay` draws it while the boot walk runs. Tests: `tests/prewarm.rs` `the_boot_bar_keeps_its_buffers_and_can_be_left_off` on lavapipe, and the RHI CTS case `a_kept_buffer_rewritten_between_submits_draws_each_frames_quad`.

**Done (a web release for static hosts, PKG-24, done).** `euc-package package --target web --site <folder> --out <dir> --manifest-path <game>/Cargo.toml` (or `xtask package` with the same arguments, or `xtask web --package <dir>` after the build) turns the folder `xtask web` wrote into a folder any static host serves with no server code. `web::pack_web` takes only what `xtask web` writes (`index.html`, `game.js`, `game_bg.wasm`, an optional `content.mpak` and wasm-bindgen's `snippets/`; anything else or a link is refused by name) and writes into a `.part` folder it renames, refusing an `--out` that exists. binaryen's `wasm-opt -Oz` runs when it can be started (`wasm-opt` on `PATH`, or `EUC_WASM_OPT`) and its `--version` is binaryen `WASM_OPT_MIN_VERSION` (110) or newer, with the wasm features Rust turns on for wasm32, and its output is kept when no larger; when it is not installed the report says so and how to install it, and nothing is downloaded (`--no-wasm-opt` skips it). The wasm must then fit `package.web_max_wasm_mb` (1 MB is 1,000,000 bytes) or the pack fails before writing anything. The wasm, the module and the package are renamed `<stem>.<first 16 hex digits of their blake3>.<ext>`: the module's one `game_bg.wasm` (wasm-bindgen's default path) names the hashed wasm before the module is hashed, the page's one `"./game.js"` names the hashed module, and the page names the hashed package in `<meta name="euc-content" content="...">`, which the browser client fetches instead of `content.mpak`; a page or module of another shape fails the pack rather than being guessed at. Every file gets a `.br` (brotli quality 11, window 22) and a `.gz` (miniz_oxide deflate level 10 in a gzip frame with no time or name) beside it when smaller. `_headers` gives hosts that read one (Netlify, Cloudflare Pages) `no-cache` for the page, the notices and `/`, a year and `immutable` for each hashed file and `application/wasm` for the wasm. `NOTICES.txt` and `notices.json` come from the game's browser build (`cargo metadata --filter-platform wasm32-unknown-unknown`) and `--content-licences`. The same site gives the same release bytes. The setting is read from the game's repository (`config/packaging-deployment.ron`). `xtask web`'s loopback server sends a file's `.br` or `.gz` when the request accepts it, so `xtask web --smoke --package` plays the fixture's release with the precompressed files Chromium takes over plain HTTP, and `xtask ci` runs that as `browser smoke package` (VER-70, review). The smoke fails when a file with a precompressed copy is loaded whole and uncompressed; a range request is answered from the file itself (IO-17) and is not held to that. `brotli` (9.1, BSD-3-Clause AND MIT) is used only here under `tools`. An older `wasm-opt`, or one whose version cannot be read, is not run and the report names the one found and the one needed (`WasmOptOutcome::TooOld`), since binaryen 108 and 109 write a wasm that fails in `__wbindgen_init_externref_table` (PKG-27, done). The page pins each package it ships (IO-24, done): `pack_web` opens each package, refuses one that does not open, has no block hash table ("re-cook it for web-client") or fails `verify_all`, before anything is written, and writes `<meta name="euc-content-digests" content="<url> <64 hex>; ...">` (`web::CONTENT_DIGESTS_META`) with each package's digest (`euc_io::package::PackageDigest`) under the URL the page names, one entry a URL, replacing any digests meta the site's page had; the browser client refuses any other package on every route. `WebRelease::packages` holds each package's path, digest and build id, and the report prints them, so the release log records what it pins. `_headers` is unchanged: hashed files stay immutable and the page `no-cache`. Ruling: `reviews/io24-ruling.md`. The patcher refusing an older signed build is PKG-33; Subresource Integrity on the module and wasm is PKG-34.

**Done (the packer checks its own build's features, PKG-29, done).** `euc-package package` run directly checks the build it is about to make before it builds anything: `build_release` runs build-system's shipping rule, `euc_build::check_shipped_features`, over the game's workspace (its own `Cargo.lock` read with `--locked` when there is one) for the pack's target and `--features`, and refuses a dev-only or test-only feature of an engine or workspace crate by name and by what turned it on (the game, a game feature, or `--features`). The server image's feature proof reads `euc_build::is_test_only_feature`; its own copy of the rule and xtask's test that pinned the copy are gone. `euc_package` depends on `euc_build` only under `tools`, a same-layer edge at L5 in `engine/layers.ron`'s peers (build-system spec, Used by). Test: `tests/ship_features.rs`, on a game workspace the test writes.

**Done (shared libraries in a pack are published and stripped, PKG-26, done).** A Linux pack treats each runtime file named `*.so` or `*.so.<n>[.<n>...]` that is an ELF file as it treats the executable (`symbols::prepare_executable`): a shipping pack refuses one holding a build-machine folder; with `--symbols` its table (and with `--debuginfo` the unstripped file) is published under its own GNU build-id and it is stripped and checked to keep that id, with no `.symtab` or `.debug_*` left, before it is hashed and signed; `--no-symbols` strips it without publishing; a dev pack with no choice copies it as built. A library with no build-id is refused by its path when symbols are published. `builds/<build id>.json` lists each published library beside the executable, by its path in the image, so `symbolicate_report` names a crash frame inside it from its own table. Other runtime files are copied as before. A server image ships only its binary, so it has no library to publish. Test: `tests/symbols.rs` `a_shipped_shared_library_is_published_and_stripped` (a `cdylib` the test compiles; the crash frame is a report the test writes at the library's load address, not a live crash).

**Done (delta patches and the patch phase, PKG-06, done).** `PatchPlan` downloads in three phases: `Boot` (the files the game starts with, and each `.mpak`'s header and tables, which the manifest now records as the optional `MpakRoot::table_len`, left out when absent so older manifests read and hash as before), `CurrentCell` (every chunk overlapping a `PatchFocus` span, which a client adds by byte range or by `(AssetId, level)` over the new package's tables; packaging names no world-partition type, the client turns its cell's payloads into assets) and `Rest`. A chunk needed twice downloads once, in its earliest phase. `euc_io::PackageReader::from_tables` reads a package's tables alone. `apply::Patcher` works beside an install in `<install>.patch/`: `download` fetches one phase from a `ChunkSource` (a depot's `ChunkStore` is one; a network downloader is a launcher's), keeping chunks an earlier run fetched once they check; `package_tables` reads the new tables from the `Boot` chunks and the install's own; `apply` checks the new signed manifest, refuses before writing anything while a chunk is missing, rebuilds changed files from downloads and the old install's chunks (each hash-checked), links or copies unchanged files, keeps files an interrupted apply finished once they check, runs `verify_install` on the staged build, then swaps it in with a journal and two renames. `recover`, which every `Patcher::open` runs, finishes a swap cut between its renames or puts the old build back. A swap whose first rename failed is not reported finished: the install is checked against the journal's build, and the staging and downloads stay for the next apply; a resumed apply never changes the mode of a file linked from the install (PKG-32, done). The old build is not written before the swap. A one-byte change in one asset of a 9.6 MB package and one in the binary download under 3% of the image. The applicator is behind `tools`; the game is not running while it applies.

**Done (one release id at run time, PKG-14, done).** A running game's release id is its installed manifest's `build_id`: `installed_release(executable)` reads it from the manifest above the executable (hash checked, `None` outside an install), and the game client hands it to diagnostics (`set_release_id`), the crash hook and telemetry at start, so crash reports, telemetry events and the symbol store's `builds/<release id>.json` name a release the same way. The compile-time `EUC_BUILD_ID` stamp is retired; a run with no installed manifest reports `dev` and its binary's GNU build-id in the report's modules.

**Done (a build trusts only its own content, IO-37, review).** `euc-package package` builds the game with `EUC_CONTENT_KEY` set to the public half of `--key`, which `euc_client::content_key!()` compiles in, and the same key signs the manifest and every `.mpak`. A desktop pack reads the content key back from the staged executable (`find_content_keys`) and refuses one that trusts another key or two, one with a key and no `.mpak`, and, with `--shipping`, one with packages and no key; `PackedImage::content_key` and the command's report name the key. A web release does the same on the wasm it ships, after `wasm-opt`: when the wasm carries a key, each package must be signed with it or nothing is written, and the report has a `content signature:` line, which without a key says it is not checked (`WebRelease::content_key`). Two commands serve builds packaging does not make itself: `euc-package content-key --key <secret key or .pub>` prints the variable's value for a `--binary` build, and `euc-package sign-content --key <file> --project <dir> <package.mpak>...` signs cooked packages, refusing a key inside the project; `xtask web --key <file>` uses both, on its own copies of the packages. The secret key is read only by `euc-package` and never printed. Tests: `content_keys_are_found_whole_in_a_binary`, `the_pack_build_sets_the_content_key`, `signing_content_refuses_a_key_in_the_project`, `a_pack_refuses_a_binary_that_trusts_another_key`, `a_shipping_pack_with_packages_needs_a_content_key`, `a_keyed_binary_without_a_package_is_refused`, `a_web_release_ships_only_packages_its_wasm_trusts`. Ruling: `reviews/io37-ruling.md`.

**Built (the release checklist report, PKG-07, review).** `euc-package cert report` says whether one built package is ready to release, and `euc-package cert check` checks the checklists against the gate registry. The engine's own checklists are `cert/pc.ron`, `cert/dedicated-server.ron` and `cert/web.ron` (34 rows: 10 `Auto`, 24 `Manual`), protected for the qa-lead, in the engine's own ids and words; there is no console checklist and nothing from a platform holder. `euc_package::cert` (behind `tools`) reads verification's gate files and `report.json` as data, through structs of its own. An `Auto` row passes by its gate alone, from a report of the stated engine commit, a clean tree and the whole workspace, the worse of two results counting; a gate that is not in the registry fails the checklist, and one that was skipped or did not run fails its row and cannot be waived. A `Manual` row waits for a person's sign-off for that exact build key. The package is checked first (`verify_install` or `verify_archive` under the strict policy and a shipping manifest; the server image's blobs, descriptor and labels; the web page's pins and hashed files), and one that fails gives no report. A checklist from outside the project makes the report confidential, and it is not written inside the project. `cert-report.json` and `cert-report.md` hold no time, so the same inputs give the same bytes. EUC-PC-05 and EUC-SRV-04 are `Manual`, not `Auto` on `gate.fuzz` as ruled, because `gate.fuzz` fuzzes no networking crate's decoder (VER-71). The package does not record its engine commit, so the report says the caller stated it (PKG-35). Ruling: `reviews/pkg07-ruling.md`. Tests: `tests/cert.rs`, and `euc_verify`'s `tests/cert_report.rs`, which holds the two formats together.

**Built (a server that players host, ONLN-35, review).** `euc-package package --hosted-server` makes the sideload archive from a server crate for Windows or Linux: the `server-ship` profile, and the server image's proof that no client or tool crate and no tools feature is in it.

**Still to do.** The first-launch hitch gate on the reference GPU (not run: it needs a person with that GPU). The first-launch warm-up checks file hashes but not the signature, since a playtest build is signed with a key thrown away on the runner. Real code signing, notarisation and store upload have only run against stand-in tools; they need a person with the certificates and store accounts. The Epic adapter. Live patch apply with a mount swap at a cell boundary, and an applicator a game links without the packer (PKG-09); `bench_plan`, `bench_apply` and the golden `PatchPlan` corpus. DLC entitlements, the mod packer, console targets with their checklist (PKG-10), and streaming hosts. A release upload does not need a `Ready` report yet (PKG-36). For server images: assembling a dynamically linked server onto `package.server_base_image` (a registry fetch, or crane or buildah), deterministic layer compression, pushing to a registry, and building the binary from the `server-ship` profile inside the command rather than taking it with `--binary`; until then `FeatureProof` attests the cargo closure of `--game` with its features, not the bytes passed with `--binary`. TLS roots for a scratch server: link the PEM roots on Linux server builds, as the plan review rules, since `rustls-platform-verifier` finds no system store on an empty filesystem.

## Purpose and scope

Packaging turns a cooked, profile-built game into something a store, a console, a server fleet
or a player can install and update. It writes manifests and chunks, plans patches, wraps mods,
and describes dedicated-server images. Byte layout inside a package is the `.mpak` format from
io-streaming; this module decides which packages exist, how they are chunked for patching, and
which platform they target.

**In scope**

- `PlatformTarget`: PC stores, consoles, dedicated server, and (v3) cloud-streaming hosts.
- `PackageManifest`: the set of `.mpak` files, the runtime registry, PSO prewarm payloads and the build ID for one installable product.
- Content-defined chunking (`ChunkStore`) and `PatchPlan` deltas between two manifests.
- DLC and live content as extra mounts, ordered the way io-streaming already resolves them (patch, then DLC, then base).
- Install-time shader/PSO payload: copy the materials manifest into the install and record that the installer must run prewarm.
- `ModPackage`: WASM (and AOT artefacts), graph programs, assets, and the scripting `ModManifest`, signed per platform.
- Release checklists as data: the engine's own requirements, each judged by a verification gate or by a person. A platform holder's requirements, by id, text or paraphrase, stay outside the repository.
- Dedicated server container image descriptors (OCI), consumed by online-services allocations.
- UGC distribution metadata (identity, version, hash, capabilities) handed to online-services, which owns the UGC catalogue.
- A notices file in every package: code dependency licences from `cargo metadata` plus the asset attribution list from [asset-database](../assets/asset-database.md).

**Out of scope (owned elsewhere)**

- `.mpak` header, block codecs, signatures inside a package, VFS mount order: [io-streaming](../assets/io-streaming.md) (`PackageFormat`).
- Cooking meshes, textures, shaders and audio: [asset-pipeline](../assets/asset-pipeline.md).
- PSO enumeration and `PipelineCache::prewarm`: [materials-shaders](../rendering/materials-shaders.md) and [rhi](../rendering/rhi.md). This module ships the blob and the install step.
- WASM loading, capability checks and `ModManifest` schema: [scripting](../gameplay/scripting.md).
- Build profiles, CI and the compile: [build-system](build-system.md).
- Fleet scheduling, matchmaking, entitlements and the UGC catalogue (mod identity, versions, hashes, capabilities): [online-services](../networking/online-services.md) (`ServerAllocation`, store hooks).
- Live-config flags and crash upload: [telemetry-liveops](telemetry-liveops.md).

## What to build

1. **`PlatformTarget`**: enum plus a record (OS, arch, store channel, shader backend, feature profile name). Maps to a `BuildProfile` target triple and to scripting's `AotTarget`.
2. **Manifest builder**: reads cooked artefacts for one `CookTarget`, groups them into `.mpak` files with the pipeline's locality order, and writes a `PackageManifest`.
3. **`PackageFormat` driver**: calls io-streaming's writer (`PackageWriterDesc`) for each `.mpak`. Does not reimplement blocks or codecs.
4. **`ChunkStore`**: content-defined chunking of the install image (FastCDC) into a content-addressed store keyed by blake3. Chunks are the patch unit, not whole files.
5. **`PatchPlan`**: given a client's manifest hash and the target manifest, the set of chunks to download, their sizes, and the order that lets the game mount a consistent VFS before the download finishes (base gameplay first, then high mip levels).
6. **Delta applicator**: reconstructs files from reused chunks plus downloaded chunks, verifies the manifest merkle root, then atomically swaps the mount.
7. **DLC and live packages**: extra manifests with a mount priority and an entitlement ID (opaque string owned by online-services). Disabling an entitlement unmounts that package.
8. **PSO install payload**: stores the materials PSO manifest and compiled blobs beside the game and emits an installer step `prewarm_pso` with a progress callback. Hitch-free first launch is the acceptance test, not a goal written only here.
9. **`ModPackage` packer**: directory or archive containing `manifest.ron` (scripting's `ModManifest`), WASM bytes, optional `.mwasm-<platform>` AOT artefacts, cooked mod assets, and a platform signature. Rejects a mod whose API version is outside the game's supported range.
10. **Signature and trust**: package and mod signatures use the key io-streaming already verifies (`SigningKeyRef`). Platform stores may wrap that with their own ticket; both must pass.
11. **Certification checklist**: a RON file per platform of rows `{id, text, kind: Auto(gate) | Manual, owner, evidence, waivable, clause}`. An `Auto` row names a verification gate and says in `evidence` what that gate checks for it. A `Manual` row needs a person's sign-off for the exact build. `cert/` holds the engine's own ids and words only: the repository is public, so `clause`, a platform holder's id, is accepted only in a file outside the project.
12. **Server image descriptor**: OCI image built from the `server-ship` profile output, non-root user, health check on the transport port, digest published for `ServerAllocation`. No editor, no tools.
13. **Store upload adapters**: thin trait per PC store (Steam-class, Epic-class, first-party) that takes a manifest and a patch plan. Console submission stays a checklist plus an exported package, because the vendor tools are external.
14. **Cloud-streaming target (v3)**: a `PlatformTarget::StreamingHost` image that runs the client-ship binary headless-of-display plus a capture sink. Pixel transport is not this crate.
15. **Agent surface**: build a manifest, diff two manifests, explain a patch plan, pack a mod, list checklist gaps.
16. **Notices file**: every package, server image and mod package carries `NOTICES.txt`: the licence and copyright of each code dependency linked into that build (from `cargo metadata` for the build's profile and features) plus the asset attribution list from asset-database's licence report. A dependency with no licence text, or an attribution row with no licence, fails the pack.

## How it works

### Install image and patches

```mermaid
flowchart LR
    COOK[CookedArtifact set<br/>one CookTarget] --> GRP[Group into .mpak<br/>locality order]
    GRP --> MPAK[PackageFormat writer<br/>euc_io]
    MPAK --> MAN[PackageManifest<br/>file list + hashes]
    MAN --> CDC[FastCDC chunking<br/>ChunkStore]
    OLD[Client manifest] --> PLAN[PatchPlan<br/>chunk set difference]
    CDC --> PLAN
    PLAN --> DL[Download missing chunks]
    DL --> APPLY[Rebuild files, verify merkle, atomic mount]
```

FastCDC (Xia et al., USENIX ATC 2016) cuts the concatenated install image with a gear-hash
content boundary. Defaults: minimum 32 KiB, average 128 KiB, maximum 512 KiB. Each chunk is
stored once under `ContentHash` (blake3). A `PackageManifest` records the chunk list per file,
the `.mpak` merkle root from io-streaming, the build ID and the `PlatformTarget`.

A patch is not a binary diff. It is the chunk hashes in the new manifest that the client does
not already have. Unchanged chunks are reused even when they moved inside a file, which is the
point of content-defined boundaries. The planner sorts downloads so that chunks needed by the
boot `.mpak` and the player's current cell finish before cosmetic high-mip chunks.

### Mount order

Io-streaming already defines resolution: patch overlay, then DLC, then base, then dev mounts.
This module assigns priorities when it writes manifests (`MountPriority` values it passes
through, not a second resolver). A live content drop is a new patch manifest. The running game
mounts it at a cell boundary, never mid-tick. If the drop includes simulation changes, the
server build ID must match; mixed build IDs are refused.

### Mods

```text
ModPackage
  manifest.ron          ModManifest from euc_script (id, api, capabilities, side, depends)
  module.wasm           untrusted bytecode
  module.mwasm-<target> optional AOT, header magic "MWAOT", signed
  assets/...            cooked mod assets as .mpak or loose, still AssetIds
  signature             platform key
```

The packer checks the manifest against the schema scripting exports, requires AOT artefacts for
console targets (JIT is not available there), and records `Provenance` via the asset database
for any asset the mod ships. The mod loader in scripting verifies the signature again at load.
UGC distribution uploads the package hash, manifest ID and capability list; online-services
stores the catalogue and entitlement. This crate does not run a public HTTP API.

### Server images and certification

The release pipeline (build-system) produces `server-ship` binaries. `euc_package` writes an
OCI descriptor: base image digest, binary layer, `build_id`, exposed port, health command, and
the feature flag proof (`editor` and `tools` off). Online-services' `ServerAllocation` is
expected to carry that image digest; this module does not define `ServerAllocation`.

A node requirement for every host that runs a server image, not part of the image (an OCI
config carries no sysctls, and Kubernetes does not treat these two as pod-settable):
`net.core.rmem_max` and `net.core.wmem_max` of at least `net.socket_buffer_kb` × 1024 bytes,
4 MiB (4,194,304 bytes) at the default, per socket (TRAN-27, D2). Below that the kernel grants smaller socket buffers, the server warns at bind, and
`SocketInfo::os_dropped` counts the datagrams it costs.

Certification export is a report on one built package (PKG-07, `reviews/pkg07-ruling.md`): each
checklist row is `Pass`, `Fail`, `ManualPending`, `SignedOff` or `Waived`, and the verdict is
`Ready` only while no row is `Fail` or `ManualPending`.

- **Gates.** A row's gate id matches one in `verify/gates/*.ron` exactly, or the checklist is
  invalid. Results come from `euc-verify` reports of the stated engine commit, a clean tree and
  the whole workspace. The worse of two results counts. A gate that was skipped or did not run is
  a `Fail` nobody can waive: a result can be waived, the absence of one cannot.
- **Sign-offs and waivers.** A person writes them, in a file given with `--signoffs`; no tool, no
  agent and no delegated ruling does. Each is for one row and one exact build key and never
  carries over. A waiver needs its reason and a row that allows one. Once `agents/people.ron`
  gives a role to people, only they sign its rows. The engine repository holds no such file.
- **Build key.** A PC package's or server image's `build_id`; for a web release, the first 32 hex
  digits of a blake3 over the path and blake3 of every file in it, in path order, so a changed
  snippet or notice is another build. `.br` and `.gz` copies are held to their originals instead.
- **Outside checklists.** `--checklist` adds rows and never replaces one. A report that used a
  file from outside the project is confidential and is written outside it.

### Threading

Packing and chunking run as tools processes, parallel across files with a process pool sized
by `package.jobs` (default: cores minus 1). They do not run on the game tick. `#![forbid(unsafe_code)]`.
Chunk hashing uses the blake3 crate's safe API.


## Public API sketch

Library only. Games link nothing from this crate except, on consoles that demand it, a small
install helper behind the `tools` feature. `#![forbid(unsafe_code)]`.

```rust
/// Where a build is allowed to run. Triples come from BuildProfile; AOT targets are scripting's.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum PlatformTarget {
    Pc { os: PcOs, arch: Arch, store: PcStore },
    Console { vendor: ConsoleVendor, devkit: bool },
    DedicatedServer { arch: Arch },
    /// v3. Capture and encode stay outside this crate.
    StreamingHost { arch: Arch },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum PcOs { Windows, Linux, Macos }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum Arch { X86_64, Aarch64 }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum PcStore { Sideload, Steam, Epic, FirstParty }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
pub enum ConsoleVendor { Station, Box, Hybrid } // names are internal; vendor SDKs are not imported here

impl PlatformTarget {
    /// rustc triple for the matching BuildProfile. Packaging does not define BuildProfile.
    pub fn triple(&self) -> &'static str;
    /// Key scripting uses as AotTarget. The AotTarget type stays in euc_script.
    pub fn aot_key(&self) -> &'static str;
}

#[derive(Clone, Debug, Reflect)]
pub struct PackageManifest {
    pub product: String,
    pub version: Version,
    pub build_id: u128,
    pub target: PlatformTarget,
    pub files: Vec<PackagedFile>,         // path, length, chunk hashes, merkle
    pub mpaks: Vec<MpakEntry>,            // path, PackageFormat merkle root, mount priority
    pub pso_payload: Option<ContentHash>, // materials PSO manifest blob, opaque here
    pub registry: ContentHash,            // cooked runtime asset registry (.mreg)
    pub manifest_hash: ContentHash,
}

#[derive(Clone, Debug, Reflect)]
pub struct MpakEntry {
    pub path: String,
    pub merkle_root: [u8; 32],
    pub mount_priority: i32,              // higher wins; must match VFS order patch > dlc > base
    pub entitlement: Option<String>,      // opaque; online-services interprets it
}

pub struct ChunkStore { /* content-addressed directory or object store */ }

impl ChunkStore {
    pub fn open(root: &Path) -> Result<ChunkStore, PackageError>;
    /// FastCDC + blake3. Reuses chunks already stored.
    pub fn ingest_file(&self, path: &Path) -> Result<Vec<ContentHash>, PackageError>;
    pub fn has(&self, hash: &ContentHash) -> bool;
    pub fn read(&self, hash: &ContentHash) -> Result<Vec<u8>, PackageError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct PatchPlan {
    pub from: ContentHash,                // client manifest hash; zero hash = full install
    pub to: ContentHash,
    pub download: Vec<ChunkRef>,          // hash, size, destination file
    pub download_bytes: u64,
    pub reusable_bytes: u64,
    pub phases: Vec<PatchPhase>,          // Boot, CurrentCell, Rest
}

impl PatchPlan {
    pub fn plan(store: &ChunkStore, from: &PackageManifest, to: &PackageManifest) -> Result<PatchPlan, PackageError>;
}

pub struct Packager { /* cook index, store, keys */ }

impl Packager {
    pub fn build_manifest(&self, req: PackRequest) -> Result<PackageManifest, PackageError>;
    /// Writes .mpak files via euc_io::PackageFormat::writer. feature = "tools".
    pub fn write_mpaks(&self, manifest: &PackageManifest, desc: MpakWrite) -> Result<(), PackageError>;
    pub fn apply(&self, plan: &PatchPlan, dest: &Path) -> Result<ApplyReport, PackageError>;
}

/// Bytes on disk match scripting's ModManifest plus AOT artefacts.
#[derive(Clone, Debug, Reflect)]
pub struct ModPackage {
    pub manifest_path: PathBuf,           // manifest.ron, schema owned by euc_script
    pub wasm: PathBuf,
    pub aot: Vec<(String, PathBuf)>,      // aot_key -> .mwasm-<platform>
    pub assets_mpak: Option<PathBuf>,
    pub signature: SignatureBytes,
}

impl ModPackage {
    pub fn pack(src: &ModSource, target: &PlatformTarget, key: &SigningKeyRef) -> Result<ModPackage, PackageError>;
    pub fn verify(&self, key: &SigningKeyRef) -> Result<ModInfo, PackageError>;
}

pub enum CertKind { Auto { gate: String }, Manual } // an exact verification gate id

pub struct CertItem {                     // euc_package::cert
    pub id: String,
    pub text: String,                     // what must be true, in our words
    pub kind: CertKind,
    pub owner: String,                    // a role, or a person's name
    pub evidence: Option<String>,         // what the gate checks for this row; required when Auto
    pub waivable: bool,                   // default true
    pub clause: Option<String>,           // a platform holder's id; only in a file outside the project
}

pub struct Checklist { pub platform: CertPlatform, pub items: Vec<CertItem> }

/// Pure: no files, no clock.
impl CertReport {
    pub fn evaluate(build: CertBuild, checklists: &[Checklist], confidential: bool,
        gates: &BTreeSet<String>, evidence: &[GateEvidence], signoffs: &[SignOff],
        people: &BTreeMap<String, Vec<String>>) -> Result<Self, PackageError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct ServerImage {
    pub digest: ContentHash,              // blake3 of the OCI manifest bytes
    pub oci_digest: String,               // "sha256:<hex>" of the same bytes, for registries
    pub build_id: u128,
    pub arch: Arch,
    pub health_port: u16,
    pub features_proof: FeatureProof,     // editor: false, tools: false, test_only: false
}

#[derive(thiserror::Error, Debug)]
pub enum PackageError {
    #[error("manifest hash mismatch")]
    HashMismatch,
    #[error("signature verification failed for {0}")]
    BadSignature(String),
    #[error("mod API {found} outside supported {supported}")]
    ModApi { found: String, supported: String },
    #[error("console target missing AOT artefact for {0}")]
    MissingAot(String),
    #[error("certification incomplete: {0} open items")]
    CertBlocked(u32),
    #[error("mixed build id {client} vs {server}")]
    BuildSkew { client: u128, server: u128 },
}
```

`SigningKeyRef`, `ContentHash` and `PackageFormat` are not redefined here. `ContentHash` is
`euc_asset_db`. `SigningKeyRef` and `PackageFormat` are `euc_io`.

## Data formats and schemas

- **`PackageManifest`** (`manifest.mpman`, RON and JSON): the struct above. `manifest_hash` is blake3 over the canonical RON with that field zeroed.
- **Chunk store layout**: `chunks/aa/bb/<hex-hash>` files, or the same keys in an object store. Average chunk 128 KiB (FastCDC min 32 KiB, max 512 KiB), tunable by `package.chunk_avg_kib`.
- **Patch index** (`patch.plan`): `PatchPlan` JSON, cached per `(from_hash, to_hash)`.
- **`.mpak`**: written only through `PackageFormat`. This module stores the merkle root the writer returns.
- **PSO payload**: opaque directory referenced by hash. File names come from the materials cook artefact. This module does not parse `PipelineDesc`.
- **`ModPackage` archive** (`.mmod`, zip): the tree in "Mods". `manifest.ron` must match scripting's `ModManifest` schema. AOT header magic `"MWAOT"` is checked, not rewritten.
- **Notices** (`NOTICES.txt` at the package root, plus `notices.json` with `{crate, version, licence, text_hash}` and `{asset, licence, attribution}` rows): generated, never hand-edited.
- **Checklist** (`cert/pc.ron`, `cert/dedicated-server.ron`, `cert/web.ron`): a platform and its `CertItem` rows, in the engine's own ids (`EUC-PC-01`) and words. A platform holder's documents, ids and paraphrases stay outside the repo.
- **Certification report** (`cert-report.json`, schema `euc_package.cert_report.v1`, and `cert-report.md`): the build key, the stated engine commit, each gate report's name, `run_id` and blake3, and every row with its status. Written by `euc-package cert report`.
- **OCI descriptor** (`images/server.json`): `ServerImage` plus a lock to the base image digest.
  Resolution (delegated review, 2026-11-09): `ServerImage` keeps `digest` as the blake3 `ContentHash` of the manifest bytes, the engine's own content address, and adds `oci_digest: "sha256:<hex>"` of the same bytes, the digest registries and runtimes use. The base is `base: Option<BaseImage>` with `needs_base`, and the descriptor also records `user` and `entrypoint`.
- **Web release** (PKG-24): a folder for a static host. `index.html` keeps its name; `game.<hash>.js`, `game_bg.<hash>.wasm` and `content.<hash>.mpak` carry the first 16 hex digits of their blake3, and the page names the package in `<meta name="euc-content">` and pins it by its digest in `<meta name="euc-content-digests">` (IO-24); `<file>.br` and `<file>.gz` beside each file; `_headers`; `NOTICES.txt` and `notices.json`.
- **Settings**: `package.web_max_wasm_mb` (16 MB, PKG-24), `package.server_base_image` (empty: `FROM scratch`, PKG-03), `package.chunk_avg_kib` (128), `package.jobs` (cores − 1), `package.require_aot_on_console` (true), `package.allow_jit_mods_on_pc` (true in dev, false in shipping if the store policy says so).

## Integration points

| Module | Packaging consumes | Packaging provides |
|---|---|---|
| [io-streaming](../assets/io-streaming.md) | `PackageFormat` writer, `SigningKeyRef`, block codecs, VFS priority rule | `.mpak` files, mount priorities, patch overlays as packages |
| [asset-pipeline](../assets/asset-pipeline.md) | `CookedArtifact`, `CookTarget`, cook report | Nothing the pipeline links; ship manifests are an output |
| [asset-database](../assets/asset-database.md) | `ContentHash`, `AssetId`, runtime registry blob, `Provenance` for mod assets, licence report and attribution list (for the notices file) | Manifest hashes recorded as cooked outputs |
| [build-system](build-system.md) | `BuildProfile` name and triple, release `CiReport`, `build_id`, `cargo metadata` for the profile (for the notices file) | Release pipeline's package step (exec `euc_package`, same pattern as cooks) |
| [materials-shaders](../rendering/materials-shaders.md) | PSO manifest artefact and compiled blobs (opaque) | Install-time `prewarm_pso` step and the shipped payload |
| [scripting](../gameplay/scripting.md) | `ModManifest` schema, AOT artefact layout (`MWAOT`), `AotTarget` key strings | `ModPackage` on disk, platform signatures |
| [online-services](../networking/online-services.md) | Entitlement ID strings, `ServerAllocation` image field | `ServerImage` digest, UGC metadata `{mod_id, version, hash, capabilities}` for its UGC catalogue |
| [verification](../ai-tooling/verification.md) | Gate ids and `report.json`, read as data for each `Auto` checklist row | Patch and install fixtures, certification report input |
| [platform](../core/platform.md) | Store installer hooks where the OS provides them | Sideload archives and store payloads |

**Interface requests**

- [io-streaming](../assets/io-streaming.md): `PackageFormat::writer` and `SigningKeyRef` as already sketched there. Confirm mount priority is an `i32` the VFS sorts descending, with the documented order patch > DLC > base.
- [materials-shaders](../rendering/materials-shaders.md): publish the PSO manifest as a single cook artefact with a stable relative path and a `ContentHash`. Packaging will not parse `PipelineDesc`.
- [scripting](../gameplay/scripting.md): keep `ModManifest` and the `.mwasm-<platform>` header stable. Their request is accepted: `ModPackage` carries that manifest, per-platform AOT artefacts, and a platform-specific signature.
- [online-services](../networking/online-services.md): `ServerAllocation` should include an image digest field this module fills. UGC catalogue should accept `{mod_id, version, content_hash, capabilities}` without this crate depending on the service protos at runtime (data contract only).
- [build-system](build-system.md): a release `CiStep` that execs this crate the way `Cook` execs the pipeline. Not a new dependency edge beyond the one already declared (packaging depends on build-system). Accepted there as `CiStep::Package`.


## Performance budgets

Developer machine for pack tooling; console-baseline disk for install and patch apply. Patch
sizes are relative to a changed-content drop, not a full game.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| FastCDC + hash, 10 GB install image, warm disk | ≤ 40 s | 90 s | `bench_chunk_10gb` |
| Patch plan, two manifests, 1M chunk refs | ≤ 2 s | 5 s | `bench_plan` |
| Patch download size, 1% of source bytes changed, localised edits | ≤ 3% of image | 8% of image | fixture corpus |
| Apply 2 GB of new chunks and swap mount | ≤ 20 s | 45 s | `bench_apply` |
| Full install, 80 GB flagship image, NVMe ≥ 2 GB/s (P7) | ≤ 90 s apply after download | 3 min | release soak |
| Install-time PSO prewarm (payload ready; GPU work is the RHI cache) | completes before first gameplay frame | no PSO compile hitch > 2× frame budget in the first 60 s | first-launch scenario |
| Mod pack + sign, 50 MB mod | ≤ 1 s | 3 s | `bench_mod_pack` |
| Server image build from an existing `server-ship` dir | ≤ 3 min | 8 min | CI release step |
| Boot `.mpak` available from a patch before high mips | boot set is phase `Boot` | a boot chunk listed under `Rest` fails the planner test | planner unit test |

P1 only checks the sideload archive round-trip, not the 80 GB row. That row is v3.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `fastcdc` | 2.x or 3.x (verify at implementation time) | 0 | Content-defined chunking | Fixed gear table; we pin the table so chunks stay stable across versions | Keep. Pin the algorithm version in the manifest (`cdc: "fastcdc-v2020"`) so a crate upgrade cannot silently reshape every chunk |
| `blake3` | 1.x | 0 | Chunk and manifest hashes | None at this size | Keep. Same hash family as `ContentHash` |
| `zip` | latest stable | 0 | `.mmod` container | Not used for the game image | Keep for mods only |
| `oci-spec` | latest stable | 1 | Write the server image manifest and layers | No registry client | Wrap it. Pushing the image uses the registry HTTP API in a small adapter, not a general Docker library |
| Steamworks / EOS / console SDKs | vendor current | 0, process-isolated for upload and import; run-time store calls are in-process, through a library the game supplies (PLAT-46) | Store upload and console package import; achievements, cloud files and scores while the game runs | Proprietary, licence forbids casual redistribution, APIs churn | Adapters behind `StoreUploader`. They are not workspace dependencies of runtime crates. Human approval before each SDK bump |
| `zstd` | matching io-streaming | 0 | Optional compression of the patch plan and of loose sideload archives | Game bytes are already compressed inside `.mpak` | Do not compress chunk payloads again |

GPL store tools and console SDKs stay outside the Cargo graph (invoked as external programs).
Nothing in this table is AGPL. FastCDC's common Rust crates are MIT or Apache-2.0; confirm the
crate licence at implementation time before adding it to `deny.toml`.

## Everything needed to be fully operational

- **Cooked artefacts** for the target and a `CookTarget` key from the asset pipeline.
- **Signing keys** per platform, in a secret store. Dev keys are clearly marked and refused by shipping manifests.
- **Chunk store** bucket (object store in CI and production, directory in dev).
- **PSO manifest** produced by a materials cook, even if P2's list is small.
- **Installer UI** progress for download, apply and PSO prewarm (ui-runtime or the store's own installer). This module exposes byte counts and phase, not widgets.
- **Checklist files** for each platform being shipped, with owners named.
- **OCI base image** digest pinned for servers, rebuilt only by humans when the base changes.
- **Registry credentials** for the server image and for UGC blobs.
- **Verification gates** named by every `Auto` certification row (patch apply, signature, first-launch hitch, server feature proof).
- **Docs**: `AGENT.md` with the invariants below; a one-page "how a patch is cut" for live-ops.

### Definition of done

Spike (P1): a desktop archive (zip or a single `.mpak`) of the P1 game, signature checked, with a notices file, round-trips through `PackageFormat`.

v1 (P2)

- [ ] PC store manifest for the P2 game: `.mpak` files, registry, PSO payload, sideload plus one store adapter.
- [ ] Install-time prewarm step runs and the first-launch hitch gate passes on the reference GPU.
- [ ] Manifest hash mismatch and bad signature fail closed.

P3: `ServerImage` builds from `server-ship` and a local runtime starts it with the health check.

P4: FastCDC `PatchPlan` between two cooks of the P4 game; download size within the hard limit on the fixture corpus.

P5: a checklist report for PC, dedicated server and web packages (PKG-07). Console `PlatformTarget` exports a package and a checklist report (PKG-10); console mods have AOT artefacts or the pack fails.

v2 (P6)

- [ ] Live patch applies at a cell boundary without a process restart; mixed build IDs are refused.
- [ ] DLC manifest mounts above base and unmounts when the entitlement string is absent.
- [ ] Certification report blocks release while any row is open.
- [ ] 150-participant server image is the one the soak uses.

v3 (P7): flagship 80 GB install budget, streaming-host target, UGC catalogue metadata on the data contract.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | FastCDC boundaries stable for a fixed gear table and version pin | Byte-identical chunk lists across two crate builds |
| Unit | Patch planner: unchanged file yields zero downloads; a one-byte change inside a 10 MB file stays within max chunk size | Exact for the zero case; ≤ one max-sized chunk of extra for the one-byte case, plus neighbours the gear hash splits |
| Unit | Mount priorities: patch > DLC > base when hashes differ | Resolver fixture (uses io-streaming's order) |
| Unit | Mod pack rejects missing AOT on console, accepts JIT-less WASM on PC dev | Exact |
| Integration | Round-trip: cook fixture → manifest → chunks → apply to an empty dir → `PackageFormat::open` reads every asset | Byte-identical payloads |
| Integration | Signature flip on one chunk | `BadSignature` or io `Corrupt`; no partial mount |
| Golden | `PatchPlan` JSON for the fixture corpus | Human approval on diffs |
| Perf | Chunk and plan benches | Hard limits block the release pipeline |
| Soak | Apply a P6-sized patch while a headless server is on the previous build ID | Server refuses the mismatched client; after both move, health check passes |
| Cert | Every `Auto` row's gate id exists in the verify registry | An unknown gate fails the checklist; one that did not run fails the report |


## Implementing with AI

### Task slicing (in order)

1. **Types**: `PlatformTarget`, `PackageManifest`, `PatchPlan`, `ModPackage`, errors. Compile-only. Context: this doc and the io-streaming `PackageFormat` sketch.
2. **Sideload writer (P1)**: one archive using `PackageFormat::writer` on a fixture cook, with its notices file. Gate: round-trip test; a fixture dependency without licence text fails the pack.
3. **Manifest hash and signature check.** Gate: tamper tests.
4. **FastCDC store and planner (P4)**: pin the gear table. Gate: stability and one-byte patch tests.
5. **PSO payload copy and install step record (P2).** Does not call the GPU. Gate: payload hash recorded on the manifest.
6. **Mod packer** against scripting's schema. Gate: console-without-AOT fails.
7. **Server image descriptor (P3).** Human reviews the base image and the non-root user.
8. **Checklist report** wired to gate IDs. Gate: missing gate fails.
9. **Store adapter** for one PC store, process-isolated. Human reviews SDK use.
10. **Live patch apply at a cell boundary (P6)** together with a world-partition test hook.

### Context to give agents

This doc, io-streaming's package format section, scripting's `ModManifest` schema, and the
fixture cooks. Do not give agents proprietary SDK headers or a platform holder's requirement
documents.

### Invariants to put in every prompt

1. `.mpak` bytes are produced only by `PackageFormat`. This crate does not write a second container for game content.
2. Chunk identity is blake3 of the chunk bytes. The FastCDC version string is part of the manifest.
3. A shipping manifest never contains dev-only assets (pipeline validation ship-blockers are fatal).
4. Console mods without an AOT artefact do not pack.
5. Server images are built from `server-ship` and record `editor` and `tools` as off.
6. Certification files in this repository hold the engine's own ids and words. A vendor's clause ids, text or paraphrases live outside it.
7. `#![forbid(unsafe_code)]`.
8. Signing keys and store credentials are not read from the repo.

### Known traps for agents

- Re-compressing already-cooked `.mpak` payloads and breaking content-defined reuse.
- Changing the FastCDC gear table or average size inside a "cleanup" change, which invalidates every shipping chunk.
- Treating DLC as a file overwrite instead of a higher-priority mount.
- Copying console SDK samples that use `unsafe` or a banned licence into the crate.
- Marking a checklist row `Auto` without a real gate ID, or with `evidence` the gate does not run.

### Human review required

Signing-key handling, store SDK adapters, OCI base-image bumps, certification checklists,
chunk-size changes, and any patch apply that runs while a server is live.

## Agent surface

Registered under `package.` with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md). Reads need
`asset.read`. `package.write` and `package.pack_mod` need `asset.write`, write only into the workspace
(engine-mcp invariant 8) and are audited. Shipping a package stays human-gated (README §4.3). Agents
do not receive signing-key material; the server-side tool attaches the key.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `package.targets` | — | `[PlatformTarget]` | None |
| `package.manifest` | `{build_id}` | `PackageManifest` | None |
| `package.plan` | `{from_hash, to_hash}` | `PatchPlan` | None |
| `package.explain_plan` | `{plan}` | `{download_bytes, reusable_bytes, phases, largest_files}` | None |
| `package.write` | `{cook_target, platform}` | `{manifest_hash}` | Writes packages into the chunk store |
| `package.pack_mod` | `{src_dir, platform}` | `{mod_hash, warnings}` | Writes a `.mmod` |
| `package.cert_report` | `{platform, build_id}` | `CertReport` | None |
| `package.image` | `{build_id}` | `ServerImage` | None |

Invariants exposed as `surface.invariants {namespace: "package"}`: the eight items above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| Spike | P1 | Signed desktop archive of the P1 game | P2 needs a store install and PSO prewarm |
| v1 | P2–P5 | PC store manifest, install-time PSO payload, server images (P3), FastCDC patches (P4), console export and checklists (P5), mod packer | Live season patches that must land without a client restart, or DLC |
| v2 | P6 | Live patch at a cell boundary, DLC mounts, certification gate on release, server image used by the 150-participant soak | Flagship install size, UGC at catalogue scale, or a streaming-host target |
| v3 | P7 | 80 GB install budget, `StreamingHost` image, UGC metadata on the online-services contract, multi-store patch automation | — (10-year target) |

Roadmap alignment: spike at P1, v1 at P2, patching deepens through P4, consoles at P5, v2 at P6, v3 at P7.

## Risks and open questions

- **Store and console SDKs are proprietary.** Mitigation: process isolation, no Cargo dependency from runtime crates, human approval on bumps. A banned-licence SDK never enters `deny.toml` as an exception inside the workspace; it stays an external tool.
- **Chunk-size changes shatter patch reuse.** Mitigation: version pin, golden plans, human review.
- **PSO payloads are GPU-vendor specific.** A blob cooked on one GPU family will not prewarm another. Mitigation: `gpu_class` on the payload hash, matching verification's golden key. Interface request stands if materials does not already key artefacts that way.
- **Live patch vs deterministic simulation.** Mounting new content under a player mid-match desyncs the server. Mitigation: apply at a cell boundary and refuse build-id skew. The exact boundary API is world-partition's `CellState`; we do not add a new one.
- **Proposed: no new module.** Cloud pixel transport, if it grows past an image descriptor, belongs with online-services or a future streaming doc, not a second packager.
- **Open question**: should the patch applicator live in `euc_io` (it already has the VFS) rather than here? Lean: io owns reading and mounting; this crate owns planning and the installer process. Apply calls io to swap mounts.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| PKG-D1 | Content-defined chunks (FastCDC), not file-level or bsdiff patches | Cooked files are huge and shift internally when one asset changes; CDC reuses the unchanged bytes | Whole-file replacement; binary diffs that break when a compressor changes |
| PKG-D2 | `.mpak` layout stays in `euc_io` | One container for dev and ship, already specified | A second ship-only archive format |
| PKG-D3 | DLC and patches are mounts with priority, not overwrites | Matches the VFS rule and unmounts cleanly when an entitlement ends | Copying DLC bytes over the base package |
| PKG-D4 | Mods are scripting's manifest plus a signature, not a new mod format | One loader, one capability model | A parallel plugin system |
| PKG-D5 | Certification data is clause IDs plus gates. 2026-12-23: in this public repository, the engine's own ids plus gates; a vendor's clause ids stay outside it too (`reviews/pkg07-ruling.md`, point 3) | A platform holder's requirement text is confidential and not ours to republish | Checking the vendor's document into the repo |
| PKG-D6 | Server images carry a feature proof | Shipping a tools-enabled server is a common agent mistake | Trusting the CI profile name alone |
| PKG-D7 | `#![forbid(unsafe_code)]` | Not on the unsafe allow-list | Vendor SDK bindings compiled into this crate |

