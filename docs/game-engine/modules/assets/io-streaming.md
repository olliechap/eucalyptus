# IO and streaming (`euc_io`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | assets |
| Layer | L1 Data |
| Crate(s) | `euc_io` (scheduler, VFS, packages, residency, and the backend adapters over platform `PlatformFs` async submission; OS paths such as io_uring, IOCP, dispatch IO and console SDKs live in [platform](../core/platform.md)); `euc_compress` (L0, codecs: zstd for `.mpak` blocks, and later snapshots, saves and telemetry batches) |
| Depends on | [memory](../core/memory.md), [platform](../core/platform.md), [runtime-kernel](../core/runtime-kernel.md), [math](../core/math.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md), [asset-database](asset-database.md) (IDs, runtime registry) |
| Used by | [world-partition](../world/world-partition.md), [renderer](../rendering/renderer.md) (also the screenshots write mount), [geometry](../rendering/geometry.md), [audio-engine](../audio/audio-engine.md), [animation](../simulation/animation.md), [terrain-foliage](../world/terrain-foliage.md), [asset-pipeline](asset-pipeline.md) (dev mounts), [packaging-deployment](../build-ops/packaging-deployment.md) (package format), [scripting](../gameplay/scripting.md) (mod mount, P7), every module that loads assets |
| Phase first needed | P1 (stub: sync loads), P2 (v1: loose files + simple packages), v2 by P4 (streaming open world), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `Io` runs reads on worker threads with five priority classes, deadlines (earliest first, promoted when near), aging, a reserve for critical reads, cancellation, reprioritising and stats. `.mpak` v1 packages have 4 KiB aligned blocks, a sorted table of contents, an optional path table, xxh3 block hashes checked on first read or every read (`io.verify_blocks`) and a blake3 Merkle root; hostile headers error before anything is allocated. The `Vfs` mount stack orders package, loose, memory and mod mounts by priority, caches resolutions and forgets them on `invalidate`. `ResidencyManager` keeps per-category budgets from the settings, evicts least recently used levels finest first, honours pins and reacts to memory pressure. A game's content loads through it at run time: the [asset pipeline](asset-pipeline.md)'s `Content` mounts the cook's `content.mpak` (or, from cargo, the `content/` folder) in a `Vfs` and reads each asset as a `Critical` request in its streaming category on an `Io` of its own, sending a scene's parts, or a batch of sounds, before it waits for the first. The game client opens it for every game, and a game's package ships the `.mpak` and plays from it.

**Done (device simulator, IO-01).** `Io` reads through a `ReadBackend`: `VfsBackend` by default, or another set with `Io::with_backend`. `SimulatedBackend` reads the same bytes and charges each read to a `SimulatedDevice` (`latency_us`, `mb_per_s`, `queue_depth`) on a logical `SimClock`: a read waits for a free channel, then takes its latency plus its size at the channel's rate, and nothing sleeps. `SimulatedDevice::preset` gives the `io.simulate_device` profiles (`console_baseline`, `pc_min`, `sata_ssd`, `hdd`, `network_devkit`) and `model` the finish times the backend follows. `io.simulate_device` is a session setting, so it cannot be marked live; a test or a session picks a preset by its value.

**Done (package signing, IO-03).** `sign_package` signs a `.mpak` in place with ed25519: it checks every block and the Merkle root first, then writes the signature and `FLAG_SIGNED` into the header. The signed message is a domain tag, the blake3 hash of everything before the data blocks (the header with the signature zeroed, the tables and the path table) and the Merkle root, so a change to any field, table or block breaks it. `Vfs::mount_package_verified` mounts a package at the base priority only when it is signed, the signature checks with the trusted `VerifyingKey`, and every block matches; otherwise nothing is mounted (since IO-25 the blocks are checked as they are read, not at mount). The key stays with packaging: `euc_package`'s `SigningKey` implements `PackageSigner`, and the packer signs each staged `.mpak` with the same key as the manifest (at pack time rather than cook time, since only packaging holds keys), leaving the cook's own output unsigned. `Content` still mounts packages without a key; a game that ships a public key and calls `mount_package_verified` is still to do.

**Done (coalescing and prefetch limit, IO-02).** Byte-range reads of one file (a path range or an asset range) whose gaps are at most `io.coalesce_gap_kb` are served by one device read and split again, so a package's neighbouring blocks cost one seek. A `Critical` read takes only other `Critical` reads with it, so it never waits on bytes it did not ask for, and whole-file reads stay alone. While a read above `Prefetch` is in flight, `Prefetch` and `Background` reads run one at a time and only while they have had at most `io.prefetch_bandwidth_pct` of the bytes read beside urgent reads recently (measured over about 32 MiB); with the device to themselves they run freely. `IoStats` counts device reads, coalesced requests and the prefetch share. Tests: `adjacent_reads_coalesce`, `gap_over_limit_does_not_coalesce`, `critical_read_is_not_widened_by_lower_reads`, `prefetch_capped_under_contention`.

**Done (agent surface and overlay data, IO-04).** The engine MCP server's read-only `io_*` tools read an IO service: `io_stats` (counters, queue, coalescing, the prefetch share and deadline misses by priority), `io_residency` (each category's budget and use and the largest resident assets with level, bytes, eviction score and pin, from `ResidencyManager::residents`), `io_misses` (the last `RECENT_MISSES` late requests from `Io::recent_misses`, with source, priority, category, tag and lateness), `io_mounts` and `io_overlay`. The server's own service mounts the project's `content/` folder with the project's `io.*` settings on first use. `IoOverlay::from_io` is the diagnostics overlay's streaming page as data (every category's use, budget and fill, the queue, the prefetch share, misses by priority and the newest misses) with `lines()` for a text overlay. `io.overlay` turns the page on; it is a session setting, which the settings check never lets be live, so it stays without `live: true`. Tests: `overlay_model_lists_categories`, the surface tests in `euc_io/src/agent_surface.rs` (moved there by IO-11) and `every_tool_keeps_its_contract`.

**Done (agent surface in this crate, IO-11).** The `io_*` tools (`io_stats`, `io_residency`, `io_misses`, `io_mounts`, `io_overlay`) live in `IoSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Built (session services and the streaming page, IO-13, done).** Every `io_*` tool takes an optional `session`: with it, the tool reads that headless session's `SessionIo` part, the service the session streams through, which `world_setup` with `disk: "io"`, `install_partition_with_io` or a host's `attach_session_io` attaches; a session with none is an error, and a read never starts a service. `euc_engine_mcp` registers `IoSurface::with_sessions` over its sessions. The client's diagnostics overlay has a streaming page (`diag.overlay = "streaming"`): while it shows, `euc_client` publishes its content's IO service as the `euc.io.*` gauges (`IO_METRICS`), each category's resident bytes, the categories over budget, the queue, reads in flight, the prefetch share and the deadline misses. Until assets stream in and out by distance, `Content`'s whole-asset reads leave residency empty, so the page's category rows show what a streamer holds and its queue, reads and misses show the loads. Tests: `euc_engine_mcp/tests/io.rs`, `overlay_draws_the_streaming_page_categories`.

**Done (block compression, IO-05).** `.mpak` v2 compresses blocks with zstd through `euc_compress`, a new L0 crate that is the only one depending on the `zstd` crate (libzstd 1.5.7, BSD-3-Clause, exact pins) and exposes no zstd type. A block is one frame at the cook's `io.zstd_level` (default 9), stored raw unless that saves a 4 KiB unit, and decoded into exactly its stated size with a 128 KiB window limit; skippable, trailing and legacy frames are refused. Each asset type may have a dictionary (`PackageWriter::set_dictionary`); dictionaries sit before the data, so the signature covers them, and are prepared once at mount. Hashes and the Merkle root cover the stored bytes, so `verify_all` and signing never decompress. Hostile tables (oversize blocks, sizes that do not fit the codec, unknown codecs, codec flags or required header flags, out-of-range or oversize dictionaries) are refused at open, and a bad frame is `IoError::Corrupt`. `PackageReader::read_level_on`, and a `PackageMount` built `with_jobs`, decode a level's blocks as kernel jobs, reusing pooled decoder contexts; without a job system the reading IO thread decodes. The writer compresses on jobs with the same bytes for any worker count. The cook's build id also hashes the format version, the codec fingerprint and the level. v1 packages still mount, tested against a fixture the v1 writer made. `zstd_frame_content_size` reads one frame's stated size from its header, so a caller can refuse an oversize frame before allocating (added for telemetry's batches, TELE-09). `bench_zstd_parallel` decodes level-9 mesh vertices on 4 job workers, through `Io` since IO-12; the IO-12 paragraph gives its numbers (target 2 GB/s, hard limit 1.5 GB/s on PC min).

**Done (decode stage, IO-12).** IO threads only read and check hashes. A mount answers a read before decoding (`MountSource::read_stored`): a package returns its stored, hash-checked blocks (`StoredRead::Blocks`), or the assembled bytes when every block is raw. With a job system (`Io::with_jobs`, `Content::open_with_jobs`) that has workers and runs in the normal mode (not shuffle or deterministic), the IO thread puts the read in the stage's queue for its class (`High` for `Critical` and `Visible` reads, `Background` for the rest), by priority then admission order, and goes back to reading. Each class runs at most the pool's workers in `euc.io.decode` jobs; each decodes one read and hands its place to a successor while reads wait, so a backlog never nests on one worker's stack and a `Visible` read is not held behind `Background` ones; a job decodes a multi-block level one block a job into one buffer. Without one, the IO thread decodes and `IoStats::io_thread_decodes` counts it. A coalesced group decodes once and each request takes its part. `io.max_in_flight_mb` counts stored bytes awaiting decode and decoded bytes awaiting their requester together: a request is admitted when its sizes from the TOC (`MountSource::stored_sizes`) fit with both, or when both are 0, so a request larger than the limit runs alone; `Critical` reads pass both. Admission and its charge happen under one lock, and a coalesced group is admitted as one read. A cancel during decode stops before the next block and releases both charges, and dropping `Io` cancels requests in the stage without waiting for its jobs, which stop before their next block; a job holding the last reference to the pool drops it safely. A failing level reports its lowest-numbered failing block. The client builds one pool from `kernel.workers` (`Client::jobs`) and opens its content on it; a windowed game with an `App` runs two pools until KERN-15. `bench_zstd_parallel` reads through `Io` on 4 workers at 1.8 to 2.6 GB/s on 4-vCPU VMs; `bench_zstd_io_thread`, the IO-thread fallback, at 0.6 to 0.75 GB/s.

**Done (streamed bytes charged to `Streaming`, IO-38, done).** The decode jobs (`euc.io.decode` and the per-block `euc.io.decode_blocks`) run under `MemTag::Streaming` (KERN-37), and each IO thread runs its loop under `euc_memory::with_tag(MemTag::Streaming, ..)` and flushes its allocation counters when it exits, as the kernel's workers do, so a decoded level is charged to `Streaming` whether a job or an IO thread decodes it. A level of 64 KiB or more is exact under `Streaming` wherever it is freed (its block carries the tag); a smaller one is charged at its free to the freeing thread's tag until MEM-24. Packing (`euc.io.compress_blocks`, run by `PackageWriter::finish_on` when a package is written) stays `Untagged`, and an inline service (IO-16) decodes under its caller's tag. The test binary `tests/streaming_tag.rs` installs `EucAllocator`.

**Review (world budget, IO-39, review).** `io.budget_world_mb` sets the `World` category's residency budget as the other `io.budget_*_mb` settings set theirs; 0, the default, keeps its 5% share of `io.streaming_pool_mb`. `IoSettings::budget_key` now gives a key for every category.

**Built (bounded loose reads, APIPE-36, done).** A path request with a length reads only that range of a loose file (`DirMount::read_stored` seeks and reads `len` bytes), where it read the whole file and cut it before; `Vfs::read_prefix(path, max)` reads at most `max` bytes from the start. A package already read only the blocks of a range.

**Built (links out of a loose mount, IO-14, done).** `euc_io::file_under(root, path)` resolves a loose path with every link followed and refuses it (`EscapesMount`) when the path, or a link along it, leads outside the root; a path that does not resolve for any other reason (missing, a file where a folder should be, a link loop) is `None`, as before, so a read falls through to the mount below. A root that does not resolve (missing, or on a file system that cannot name its final path) is a broken mount, and a read through it is an error, not a fall-through (IO-15, done). The asset pipeline's source generation reads only through `file_under` too, and writes a generated file only where its folder resolves inside the content folder and the file is not a link (IO-15). `euc_asset_db::write_atomic` creates its temporary file new under an unpredictable name, never through a link planted beside the target. A missing mount root reads as not found. `DirMount::read` and `read_stored` (and so `Vfs::read_prefix`) read only through it, and the [asset pipeline](asset-pipeline.md)'s cook reads, checks and copies its sources through it too, as do `Content::exists` on a folder and `eucalyptus-cook provenance agent`. A link to a file inside the root still reads. The file is opened by the resolved path, so a folder swapped for a link between the check and the open is not caught.

**Built (content over HTTP for a browser build, IO-16, done).** A browser build has no threads and no files. `Io::inline` is an IO service with no IO threads: a read is served on the thread that submits it, or that waits for or resumes it, through the same admission, priorities, coalescing and checks, and decoded there; a wait on a read that cannot start (paused, or held by `io.max_in_flight_mb`) is an error, never a wait nothing would end. `Io::new` is inline on wasm32. `PackageReader::from_shared` reads a package held in memory without copying it, and `Vfs::mount_package_bytes_verified` gives such a package the same signature, block and Merkle root checks as `mount_package_verified`. The [asset pipeline](asset-pipeline.md)'s `ContentSource::Memory` is the cook's package in memory, which `Content` reads as it reads the file (`io.verify_blocks`, no placeholders, no registry beside it). In a browser, `euc_client::content_source` names `content.mpak` beside the page, or the package the page names in `<meta name="euc-content">`, which a web release writes for its content-hashed package (PKG-24, done), and `euc_client::run` fetches it whole (`fetch`, its body streamed into one buffer, the progress on the page's loading line) before it makes the game; a missing or broken package is an error on the page's line and in the console. `xtask web --smoke` serves the fixture a generated package and reads its texture from it, and checks a page without its package says so. Like a package file, `Content` checks no signature: it still has no trusted key.

**Done (range chunks for HTTP reads, APIPE-38).** A package may be laid out in range chunks (`PackageWriter::set_range_chunk`, a multiple of 4 KiB from 64 KiB to 64 MiB): chunks count from `data_off`, and the writer pads so that no block crosses a chunk's end. The header records the size (`range_chunk`, after the path table's length, so a signature covers it) under the informational flag `FLAG_RANGE_CHUNKS`, so the format stays v2 and a build without APIPE-38 reads the package unverified as before; it refuses a signed range-chunked package at verified mount, because the signature covers the re-serialised header, so a package needs an engine build that matches it. The header and every table already come before the data, so a reader over HTTP fetches `0..data_off` (`PackageHeader::table_len`), then the chunks a read needs (`PackageReader::level_chunks`, `PackageHeader::chunks_for`, `chunk_range`). A package that claims chunks its blocks do not keep does not mount. The `web-client` cook target writes it; IO-17's HTTP backend reads it.

**Done (streamed reads over HTTP, IO-17).** A browser build reads a package in range chunks over HTTP instead of fetching it whole. `ranged::RangedBytes` holds the package's tables (`0..data_off`) and the range chunks fetched so far, which a `RangeFetcher` delivers on later frames; `PackageReader::from_ranged` checks every block's hash whatever `io.verify_blocks` says, and a block that fails drops its chunks so the next read fetches them again. That hash is a 32-bit xxh3, which catches a broken fetch, not a forged block, so a package over HTTP without IO-22's block hash table mounts only unverified (`Vfs::mount_package_ranged`). The length the server gives is bounded by the tables: a length below the last block's end, or past that end's chunk, is refused. A read whose chunks are not in fails with `IoError::Pending`, from `Content`'s synchronous calls too (the caller retries on a later frame): the scheduler parks it, releasing its admission charge, and `Io::pump`, which the client calls each frame, retries it once its chunks are in. A failed fetch fails the read once, with why; the next read asks again. `IoStats` and the IO overlay show bytes in flight, bytes held and reads waiting. The `web-client` cook writes a dependency index into the package (`euc/dependencies`): each content path with every asset its hard dependency closure cooked to. The [asset pipeline](asset-pipeline.md)'s `ContentSource::Ranged` and `Content::fetch_start` bring in a start set from it, `ClientDesc::start_content` with everything it needs, or the whole package when that is empty, and a named path the package lacks stops the start with its name. In a browser the client asks for the package's first 4 KiB with a `Range` header, and checks each 206's `Content-Range` is the range it asked for; a server that answers 206 for a range-chunked package gets the tables, then the start set, with progress on the loading line; anything else is fetched whole as in IO-16. `xtask web`'s dev server answers byte ranges, and its smoke plays the fixture's package both ways. Fetched chunks stay for the session unless IO-21 drops them; the cook's start set is IO-20. `PackageReader::from_tables` reads only a package's tables (lookups and `level_span`; a data read fails), so a patcher can find where a new package keeps an asset before its data arrives (PKG-06); a package with a block hash table has it checked against the root there as in any other open (IO-22).

**Done (fetched chunks under a budget, IO-21).** A package read over HTTP holds its chunks within a budget (`RangedLimits`, from `io.web_chunk_budget_mb`, default 768 MB, live; `IoSettings::ranged_limits`, which a browser client reads from the game's saved values). Past it, the chunks no waiting read needs are dropped, least recently used first, when a chunk arrives and at the end of each frame (`Io::pump` ends it through `Vfs::end_fetch_frame`); a read of a dropped chunk fetches it again and checks its blocks again. A read that waits for chunks keeps them, past the budget if it must, so a read larger than the budget still completes. The hold is registered under the same lock as its fetches, before any starts. It ends when the read copies them, when a fetch it needed fails, or after `WAIT_HOLD_FRAMES` frames without asking again (a cancelled read). A read copies all of its blocks' span under one lock once every chunk is in, then checks each block, so nothing is dropped between the check and the copy on any thread. That holds for a level and for an asset range alike. Eviction walks the least recently used chunks only as far as it must, and skips the held ones by a per-chunk count. A start set (`Content::fetch_start`) is fetched with `RangedBytes::prefetch`, which holds nothing. With no start content it is as much of the package as the budget holds, from the start of its data. A named start set larger than the budget fails, naming `io.web_chunk_budget_mb` (the IO-21 post-merge review's F1). At most `io.web_fetches_in_flight` range fetches (default 8, live) are outstanding; the rest are asked for as earlier ones finish. `IoStats` and the IO overlay show the bytes held against the budget and the chunks dropped ("x / y MB held, n dropped", "OVER" past it).

**Done (a start set from the cook, IO-20).** `PackageAsset::locality` had been written as 0 by every writer. The `web-client` cooks now set it from `cook.start_content` (comma-separated content paths, live, the [asset pipeline](asset-pipeline.md)'s setting): every asset in the hard dependency closure of those paths, and the dependency index, get locality 0 and everything else 1, so the start set is one run at the start of the data. The dependency index names that set (`DependencyIndex::start`), in a trailer after its paths written only when the set is not empty, so an index without one keeps its bytes; a client from before IO-20 refuses an index with one, which is accepted because a client ships with its package. A start path the cook does not have fails the cook. Only targets with range chunks apply it: other packages, and a web cook without the setting, keep their bytes and build ids; with it, the build id gains the sorted roots. `Content::fetch_start` reads the index first, then takes named start content (`ClientDesc::start_content`) when there is any, else the index's start set, else the whole package cut to `io.web_chunk_budget_mb` as before; a named or cooked set larger than the budget fails, naming the setting. `xtask web`'s smoke plays the fixture's package three ways: named start content, the cook's start set, and neither.

**Done (signed per-block hashes over HTTP, IO-22).** A package may carry a block hash table: each block's blake3 over its stored bytes (the Merkle leaves), right after the block table, under the informational flag `FLAG_BLOCK_LEAVES` (bit 3), so the signature covers it and no header field is added. Every reader of a package with the flag checks at open that the leaves make the header's Merkle root, and checks each block against its leaf on every read, after its xxh3 and before anything decodes it; `verify_all` compares the leaves too. `Vfs::mount_package_ranged_verified` mounts a signed package with leaves over HTTP: it checks the signature from the tables already held, before any block is fetched, and refuses a package that is unsigned or has no leaves (re-cook it for `web-client`), so stripping the flag fails closed. Only the `web-client` cook writes leaves (`PackageWriter::set_block_leaves`); every other package keeps its bytes and build id. `Content` has no trusted key yet, so a browser still mounts its package unverified. Ruling: `reviews/io22-plan-ruling.md`.

**Done (the signature covers every header byte, IO-23).** The header's bytes past its last known field (`HEADER_FIELDS_END`, 198, to 4096) are reserved: written as zero, kept as read (`PackageHeader::reserved`), so a header re-serialises to the bytes it was parsed from, and covered by the signature, which hashes the header the reader parsed with only the flag set and the signature zeroed. Every honest package hashes the same message as before, so existing signatures stay valid (golden signatures recorded before the change pin it). `sign_package` writes the header back as read, keeping reserved bytes and flags this build does not know. A changed reserved byte refuses a verified mount, on disk, in memory and over HTTP. Parse does not refuse non-zero reserved bytes, so a later informational field there does not break older builds.

**Done (block leaves in every signed package, lazy verified mounts, IO-25).** Every release cook writes the block hash table (`block_leaves` on every target; package bytes and build ids of desktop and server cooks changed once), and `sign_package` refuses a package without it ("re-cook it with block leaves"), so every signed package carries its leaves. `Vfs::mount_package_verified` and `mount_package_bytes_verified` refuse a package without leaves ("re-cook it"), check the signature and mount without hashing any block: the leaves were checked against the signed root at open, and every read checks each block's blake3 against its leaf before decoding, whatever `io.verify_blocks` says, so a block changed on disk after mount, even after its first read, fails its read with `IoError::Corrupt`. The reader takes the hash the signature covers at open, from the very header and table bytes it parses (`PackageReader::signed_prefix`, the padding between tables read in 1 MiB pieces), and the signature check never reads the file again, so a file swapped between open and the check cannot pass one set of tables to the parser and another to the check. Rule for later sources: a source that maps memory or reads through DirectStorage must check the bytes it decodes after copying them, never bytes a writer can still change. Packaging's install check (`verify_install`) still hashes every block. Measured on a 4-core container (with another build running): a 64 MiB zstd-3 level read again from memory under `FirstRead` decodes at about 640 MB/s with leaves against 975 MB/s without, on one thread; the module's sustained need is 50 to 90 MB/s a source. Patch deltas (IO-35) and DirectStorage (IO-36) do not use the leaves yet.

**Done (pinned packages over HTTP, IO-24, review).** A web release's page pins each package it names: `<meta name="euc-content-digests" content="<url> <64 hex>; ...">`, one entry per package URL, written by packaging's `pack_web`. The pin is the package digest (`PackageDigest`, `PackageReader::digest`), not `build_id`, which anyone who writes a package can set, and not the bare root, which leaves out the tables: `blake3(field("euc.mpak digest v1") || signed prefix || merkle root)`, built at open from the bytes the reader parsed (the IO-25 rule), so it covers every header byte, every table, the leaves, the paths, the dictionaries and the root, and leaves out only the signature and the signed flag (a package has the same digest before and after `sign_package`). The signed prefix is now taken for every package with leaves, not only signed ones, and `digest()` refuses a package without leaves ("re-cook it"), whose blocks a pin would not pin. `PackageReader::check_pin` fails with `IoError::WrongPackage`, naming both digests and the build id. `RangedBytes::with_pin` pins a package read over HTTP: `PackageReader::from_ranged` checks it after the leaves and before it returns, from the tables held, so no chunk past them is fetched first and every reader of those bytes (the client's start-set reader, the game's `Content`, a verified mount) is pinned. The browser client reads the meta, takes the pin for the URL it chose, and checks it on every route: ranged (`with_pin`), whole fetch after a 200, and whole fetch of a package without range chunks (`euc_client::pinned_memory`, on the same immutable bytes `Content` mounts). A mismatch, a pinned package without leaves, a malformed meta, or a meta without the chosen URL stops loading with the error on the loading line and in the console; nothing falls back to another URL, variant, route or an unpinned mount. A page without the meta loads unpinned with one console warning; every engine-written release page pins. Every 206 after the first must give the same total length in `Content-Range` (`check_range_answer`), or the fetch fails with "changed under its URL". Mixed builds are caught at four layers: immutable hashed URLs (PKG-24), the pin at open, the length, and the per-read leaves (a chunk from another build fails `Corrupt` and is fetched again). `xtask web` pins its dev page's `content.mpak` and `content-etc2.mpak` when they have leaves, so the smoke plays the pinned path, and its smoke checks a wrong pin stops both routes with the `WrongPackage` text; `check_page` checks a game's own page's pins when it has them. Native installs, the studio, the editor and dedicated servers are unchanged and unpinned (a native install is placed from a signed manifest and checked by `verify_install`). No setting. Tests: `every_header_and_table_byte_changes_the_digest`, `the_digest_is_the_same_before_and_after_signing`, `a_package_without_leaves_cannot_be_pinned` (and `_over_http`), `a_pinned_page_refuses_an_older_signed_release_on_every_route`, `chunks_from_another_build_fail_at_every_read`, the client's digest, pin, memory and range-answer tests. Ruling: `reviews/io24-ruling.md`.

**Done (content signed with the build's key, IO-37, review).** A game build can carry a content key, the ed25519 public key its content package must be signed with, and `Content` then mounts nothing else. The key is compiled in from the build variable `EUC_CONTENT_KEY` (`euc-content-key:` and 64 hex digits) by `euc_client::content_key!()`, which the game puts in `ClientDesc::content_key`; `euc-package package` and `xtask web --key` set the variable to the public half of the key they sign with, so no key is written in a game's source. A malformed value fails the build, one that is no valid key stops the game from starting, and nothing read at run time turns the check off. `Content::open_trusted` mounts through `Vfs::mount_verified` on every route (a file, the whole package in memory, ranged HTTP) and refuses a content folder; the browser client also checks before it fetches a start set (`ranged_package`) or hands a whole package on (`pinned_memory`), after the page's pin, so another package is reported as the wrong package and the pinned one with a bad signature as untrusted. The check uses the header and tables the reader holds, before any block is read and before any chunk past the tables is fetched. A refusal is `IoError::Untrusted { package, key, why }`, on the loading line and in the console in a browser, and nothing falls back to another route, a folder or an unverified mount. `Vfs` records which mounts were verified and lets no unverified mount shadow one (VFS mount stack below); `io_mounts` (version 2) lists `verified`. A build with no key loads as before and a browser says so in the console. No package byte, signed message or page meta changed, and there is no setting. Tests: `euc_io/tests/trust.rs`, `euc_asset_pipeline/tests/trusted.rs`, `pinned_memory_wants_the_pin_and_the_signature`, `a_client_with_a_key_refuses_unsigned_content`, and the browser smoke, which plays a signed package and must be stopped by an unsigned one and by one signed with another key, whole and over HTTP. The `.mreg` beside a package is not signed yet (IO-40). Ruling: `reviews/io37-ruling.md`.

**Built (native read backends, IO-07, done).** A package file is read through platform's read queue (`euc_platform::ReadQueue`: `submit_reads`, `poll_completions`, `wait_completions`, `cancel`), not a `Mutex<File>` with a shared seek position. `FileReads` keeps idle queues; an IO thread takes one, submits every stored block of its read at once, waits for them and puts the queue back, so threads never share a ring. `io.backend` (`auto`, `portable`, `native`; live) picks the backend: io_uring on Linux (x86_64 and aarch64, raw `libc` syscalls, `IORING_OP_READV`, no `SQPOLL`, no thread started) or positional reads (`pread`, `seek_read`) on the reading thread. `auto` probes io_uring once (setup plus a no-op through `io_uring_enter`, so a seccomp filter that refuses either is found) and falls back with one stderr line; `native` where it is refused is an error. The queue's contract is the same on both: short device reads are continued to the length or the end of the file, errors are the OS error number, waiting reads cancel and reads on the device finish, and dropping a queue waits for the device. `Content` mounts its package with the setting's pool; `PackageReader::open` (tools, signing, package checks) stays portable. Parity tests: `euc_platform/tests/read_queue.rs` and `euc_io/tests/native_reads.rs`. IOCP is IO-18; loose `DirMount` reads still use `std::fs`. A partial submit is kept count of (IO-19, done): a waiting reap subtracts what `io_uring_enter` consumed instead of clearing the count, and a submit the kernel takes none of is an `EAGAIN` error rather than a spin.

**Done (mip and LOD streaming by distance, IO-06).** `euc_io::LevelStreamer` streams the finer levels of assets stored in several package levels. Each `StreamedAsset` has a bounding sphere and a detail per level (the world size of a texel, or a LOD's geometric error, in metres); at distance `d` from the nearest `StreamSource` one metre covers `height_px / (2 tan(fov_y / 2) d)` pixels, and the asset needs the coarsest level whose detail covers at most `io.stream_detail_pct` of a pixel, the same rule as geometry's `select_lod`. Sources also stand where their velocity takes them in `io.stream_lookahead_ms`, and the renderer's `report_feedback` (the level a draw wanted) holds for `io.stream_feedback_frames` ticks: feedback loads at `Visible`, distance at `Near`, lookahead at `Prefetch`, at most `io.stream_max_requests` reads at once, nearest first. Levels hand over coarse first and in order (`LevelEvent::Ready`), so a consumer holds levels `0..n`; a level goes (`LevelEvent::Dropped`) once it is not needed with `io.stream_hysteresis_pct` of slack, or when its category's budget is full and a nearer asset needs the room, the farthest asset's finest level first. A level that fails stops its asset there. `ResidencyManager` now scores the spec's distance term between priority and recency (`set_distance`), keeps a per-asset floor so an asset's level 0 survives budget enforcement and memory pressure (`set_floor`), forgets dropped levels (`remove_level`) and hands each owner its own evictions (`take_evictions_of`); `Vfs::asset_levels` gives each level's size from the package's tables. The [asset pipeline](asset-pipeline.md)'s release cook splits a texture with mips above `cook.stream_tail_px` (default 128) into its mip tail, an ordinary `MTEX` record, and one `MTXL` record a larger mip (`euc_asset_format::split_texture_levels`; any run from level 0 assembles with `CookedTexture::from_stream_levels`); `Content` reads such a texture whole as before, or only its tail with `Content::streamed_texture`, whose `asset` is the streamer's input. The `.mpak` format is unchanged. Tests: `euc_io/tests/streaming.rs`, `large_textures_cook_into_mip_levels_that_stream`. Not built: the client and renderer using the streamer (IO-27), screen coverage beyond level reports, and the streamer in the `io_*` tools and overlay.

**Done (mesh LODs cooked into package levels, IO-26, done).** A mesh source's `.meta` importer settings `lods` (a whole number 0 to 6, default 0) and `lod_ratio` (0.1 to 0.9, default 0.5) cook that many coarser copies of each of its meshes with the asset pipeline's `simplify_mesh`, LOD k keeping `lod_ratio`^k of the triangles; a LOD the simplifier cannot make smaller is left out. The cook's mesh artifact is then an `MLDS` record (every LOD with its geometric error in metres in the mesh's space, coarsest first, the finest last with error 0), and a release package splits it into one `MLOD` package level a LOD, each holding its index, every level's error and a whole cooked mesh with meshlets of its own, so level 0 alone gives a streamer each level's detail. The collider is cooked from the finest mesh only. Every cooked mesh reader (`decode_cooked_mesh` and the cooks that call it) reads the mesh inside either record; `Content::scene` reads a split mesh's finest level, and `Content::streamed_scene_meshes` gives each mesh's id, its coarsest LOD and the errors, whose `StreamedMesh::asset` feeds a `LevelStreamer`. A package with no LODs keeps its bytes and build id. Test: `meshes_with_lods_cook_into_levels_that_stream`.

**Done (the client streams textures, IO-27, done).** `Content::scene` now reads a cooked scene's split embedded textures whole (before, a large embedded texture came back as only its mip tail), and `Content::streamed_scene` reads the scene with each split texture as its tail and its `StreamedTexture` beside it. `euc_client`'s texture streaming (`texture_stream.rs`) keeps one `LevelStreamer` over the content's IO service with the `io.stream_*` defaults. `Client::spawn_scene` loads a scene's split textures (embedded, or external through `Content::streamed_texture`) at their tail, and each spawn registers, for each such texture, the bounding sphere of every node whose materials sample it; the texture streams over the union of those spheres, laid across the largest one's diameter, and moving or despawning the scene updates or releases them. `Client::render` steps the streamer from the camera (its position, and its velocity since the last frame) before it draws, and uploads a texture again under the same material name from `CookedTexture::from_stream_levels` whenever the levels it holds change, so materials never rebind; a texture no spawn draws leaves the streamer and goes back to its tail. `Client::texture_streaming` and `Client::streamed_texture_level` report it. A folder's scene and one-level textures load whole as before. Tests: `a_scene_reads_its_split_textures_whole_or_streamed`; `euc_client` `texture_streaming.rs` (far holds the tail and uploads nothing, 1.2 m brings the 256 mip in with one upload, far again drops it, a despawn removes it, a folder scene streams nothing) and the sphere unit tests. Filed (`reviews/p4-other-ai-prs-ruling.md` §5): the renderer's report of the mip each draw sampled (IO-28), textures leaving with world-partition cells (IO-29), mesh LODs drawn through the streamer (IO-30), the client building `io.stream_*` from the game's saved settings (IO-31), the drive soak on the simulator (IO-32), and a level uploaded alone within a per-frame budget (IO-33). The three choices (the streamer in the client, the union sphere and its world size, and the upload again under the same material name) are decided by delegated review as interim choices (`reviews/p4-other-ai-prs-ruling.md` §5). Their known weaknesses: a texture shared by many instances spread over a level gets a union sphere the level's size with the camera inside it, so it stays fully resident until the renderer reports what each draw sampled (IO-28); and every change rebuilds and uploads the whole held chain on the render thread (IO-33).

**Still to do.** One job pool per process (KERN-15). The client builds `IoSettings` from the game's saved `io.*` settings; today its content opens with the defaults, except that a browser client reads `io.web_*` from them for a package over HTTP (IO-21); IO-31 builds them. Dictionary training in the cook, LZ4, GDeflate, GPU decompression, the DirectStorage backend and IOCP (IO-18), a signed registry beside a package (IO-40), and patch and DLC packages. Locality is the cook's start set or not (IO-20); locality from the world-partition cell that first references an asset needs the world cook to write cells into the package (IO-34). The spec's write tools (`io.load`, `io.hint`, `io.set_budget`, `io.pressure`), `io.resolve`, traces and `io.verify_package` are not built. The simulator is a model of the device alone: nothing yet records or replays IO traces through it. The DirectStorage SDK is not a dependency; its licence is not chosen. The client streams only a spawned scene's textures, by distance (IO-27): the renderer reports no feedback (IO-28), cells do not take their assets with them (IO-29), and no client draws mesh LODs through the streamer yet (IO-30). Everything else `Content` reads whole while a game loads and hands its bytes to the game, so residency stops counting it.

## Purpose and scope

`euc_io` gets bytes from storage into memory before they are needed, without ever stalling a
frame. It is the reason Eucalyptus has no loading screens: every asset type is loaded through it
asynchronously, with a priority and a deadline, into a memory budget it enforces. At 300 km/h a
car crosses a 128 m cell every 1.5 s; at 500 km/h a jet crosses one every 0.9 s. The module must
sustain gigabytes per second from NVMe, decompress on CPU or GPU, keep the most important
requests on time when the device is saturated, and evict the least valuable data when memory
runs short.

**In scope**

- Async IO scheduler over platform `PlatformFs::submit_reads` / `poll_completions` (platform owns io_uring, IOCP, dispatch IO and console SDK paths; README §9 platform abstraction, PLAT-D8), plus GPU decompression through platform's optional `gpu_direct_io` capability on Windows, with the portable GDeflate compute path as the default.
- Request model: `IoRequest` with `IoPriority`, `Deadline`, byte range or asset sub-resource, destination (CPU memory or GPU upload), cancellation and re-prioritisation.
- Package/container format `.mpak` with random access, block compression, sub-resource tables, integrity hashes and locality-ordered layout.
- Compression codecs: zstd (default, with dictionaries for small assets), LZ4 (fast path for latency-critical data), GDeflate (GPU-decompressible), and a pluggable slot for an Oodle-class commercial codec.
- Virtual file system (`Vfs`): mount stack of loose dev files, cooked-on-demand dev data, shipped packages, DLC and patch overlays, and a read-only mod mount (P7); write mounts for screenshots and caches.
- Residency manager (`ResidencyManager`): per-category memory budgets, reference-counted `StreamHandle<T>`, partial residency levels (mips, LODs, audio chunks), priority-scored eviction, response to `MemoryPressure`.
- Prefetch: `PrefetchHint` intake from world-partition, camera prediction and gameplay (e.g. a mission about to start), converted into low-priority requests that are promoted as deadlines approach.
- Decode stage: type-specific decoders registered by consumer modules, run on kernel jobs after bytes arrive.
- Streaming telemetry: bandwidth, queue depth, deadline misses, residency per category, hitch attribution.

**Out of scope (owned elsewhere)**

- Deciding which cells, LODs or regions to load: [world-partition](../world/world-partition.md) (it sends requests and hints).
- GPU page tables for virtual textures and geometry pages: [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md) (they request byte ranges and own GPU residency).
- GPU memory heaps and upload queues: [rhi](../rendering/rhi.md) (it implements this module's GPU upload trait).
- Asset identity and redirects: [asset-database](asset-database.md).
- Producing packages for shipping and patches (content-defined chunking, manifests): [packaging-deployment](../build-ops/packaging-deployment.md) (it writes `.mpak` using `PackageFormat`).
- Cooking: [asset-pipeline](asset-pipeline.md).
- Save-game IO: [gameplay-framework](../gameplay/gameplay-framework.md) owns the format; writes go through platform `PlatformFs::write_atomic`, which owns save storage, console containers and cloud sync. `Vfs` has no save path.
- OS IO calls (io_uring, IOCP, dispatch IO, console SDKs, DirectStorage-class queues): [platform](../core/platform.md).

## What to build

1. **Backend adapters** (in `euc_io`): an internal `IoBackend` trait with batched submit/complete over platform's `PlatformFs::submit_reads` / `poll_completions` (which use io_uring with registered buffers, IOCP with unbuffered overlapped reads, dispatch IO, or a console SDK), the optional GPU-direct path over platform's `gpu_direct_io` handle, and a portable thread-pool fallback for tests. This crate makes no OS calls.
2. **IO threads**: one submission/completion thread per physical device (allowed thread exception per README §8.2), created with platform `spawn_thread` and pinned via its affinity, doing no decoding.
3. **Request queue and scheduler**: multi-level queue by `IoPriority`, earliest-deadline-first within a level, aging to prevent starvation, per-device queue-depth targets, adjacent-range coalescing, cancellation, and live re-prioritisation.
4. **`StreamHandle<T>`**: typed, reference-counted handle with state (`Pending`, `Partial(level)`, `Resident`, `Failed`) readable without locks from any job; dropping the last handle makes data evictable.
5. **Decode pipeline**: `AssetDecoder` trait registered per asset type; after bytes land, the decoder runs as a kernel job at `TaskPriority` mapped from the request's priority, producing the runtime representation in the destination allocator.
6. **CPU decompression**: zstd and LZ4 block decoders run as kernel jobs in parallel per 64 KiB block; zero-copy into the destination where the codec allows.
7. **GPU decompression path**: GDeflate blocks submitted through a `GpuUploadSink` trait (implemented by the RHI) so compressed bytes go straight from disk to a GPU staging buffer and are decompressed by a compute pass.
8. **`.mpak` reader**: memory-mapped header and table of contents, block table, sub-resource lookup by `AssetId` + level, integrity check per block (xxh3 for speed) and per package (blake3 Merkle root, signed).
9. **`PackageFormat` writer library**: the layout and writer API used by the pipeline (dev packages) and packaging (ship packages): locality ordering, alignment, block compression, dictionary training.
10. **`Vfs` and mounts**: mount stack with priorities (patch > DLC > mod > base > dev loose > cook-on-demand); resolution by `AssetId` (via `RuntimeRegistry`) or path. A read-only mod mount (P7 private servers) serves only the overrides its `ModManifest.overrides` lists: scripting's mod loader passes that allow-set as plain `AssetId` data, so `euc_io` does not depend on scripting, and any other lookup falls through. Write mounts for screenshots (renderer, photo mode) and caches. Saves do not use `Vfs`; they go through platform `write_atomic`.
11. **`MountSource` trait**: lets other crates provide mounts (the pipeline's derived-data cache mount, network mount for consoles and remote devkits, in-memory mount for tests).
12. **Residency manager**: per-category budgets mapped to `MemTag`s, priority scoring, LRU-K eviction within score bands, partial-level eviction (drop top mips before whole textures), pinning for gameplay-critical data, memory-pressure response.
13. **Prefetch intake**: `PrefetchHint` queue with confidence and expected-need time; converts to `Prefetch` requests and promotes them to `Near`/`Visible` as time-to-need shrinks.
14. **Hitch guards**: blocking waits are disallowed on the main thread outside an explicit `LoadingScope`; diagnostics flags any wait > 0.5 ms in a frame with the requesting system's span.
15. **Bandwidth governor**: caps background and prefetch bandwidth so `Critical` and `Visible` requests always have device headroom; adapts to measured device throughput (handheld vs console vs HDD-class PC).
16. **Streaming telemetry and overlay**: per-category residency, bandwidth by priority, deadline-miss counter and list, queue depth, decompression throughput, heatmap export to [telemetry-liveops](../build-ops/telemetry-liveops.md).
17. **IO recorder and replayer**: record every request (time, priority, range, deadline) during a run; replay against a device model to tune package layout and scheduler parameters offline.
18. **Device simulator**: configurable latency/throughput model (NVMe 10 GB/s, SATA SSD, HDD, network devkit) for tests and agents.
19. **Agent surface**: query residency, inject hints, simulate devices, record/replay IO traces (see Agent surface).
20. **Benchmark and stress suites**: drive at 300 km/h and fly at 500 km/h over the P4/P7 synthetic worlds with recorded traces.

## How it works

### Request lifecycle

```mermaid
flowchart LR
    C[Consumer<br/>world-partition, renderer, audio] -->|IoRequest / PrefetchHint| Q[Scheduler queues<br/>priority levels, EDF]
    Q --> R[Resolve<br/>Vfs mount stack + RuntimeRegistry]
    R --> S[Coalesce + submit<br/>IO thread per device]
    S --> B[Backend<br/>io_uring / IOCP / DS-class / dispatch]
    B -->|CPU-compressed blocks| D1[Decompress jobs<br/>zstd / LZ4]
    B -->|GDeflate blocks| G[GpuUploadSink<br/>RHI staging + compute decompress]
    D1 --> DEC[AssetDecoder job<br/>build runtime form]
    G --> DEC
    DEC --> H[StreamHandle state = Resident / Partial]
    H --> RM[ResidencyManager<br/>budgets, scores, eviction]
    RM -->|evict| X[Free memory, handle -> Partial or evicted]
```

1. A consumer calls `Io::request` (or `load::<T>` for typed assets). The call is lock-free: the
   request goes into a per-thread submission ring and returns a `StreamHandle<T>` immediately.
2. The scheduler (running on the IO threads) drains rings, resolves the `AssetId` and level to
   `(mount, file, offset, length, block range)` using the mount stack and the package TOC.
3. It merges requests whose byte ranges are within `io.coalesce_gap_kb` (default 256 KiB) in the
   same file, then issues reads in priority order up to the device's target queue depth.
4. On completion, CPU-compressed blocks are decompressed by kernel jobs (one job per block,
   64 KiB), GPU-compressed blocks go to the RHI through `GpuUploadSink`.
5. The registered `AssetDecoder` for the asset type turns bytes into the runtime form (e.g. a
   `Texture` description plus GPU upload, a decoded audio chunk, an animation clip).
6. The handle's state flips to `Resident` (or `Partial(level)` for a partial load) with a release
   store; readers see it on their next poll. Completion callbacks are optional and run as jobs.

### Priorities and deadlines

| `IoPriority` | Use | Scheduling rule |
|---|---|---|
| `Critical` | Data the simulation cannot proceed without (collision for the cell the player is entering, a weapon the player just equipped) | Strict priority; preempts queue depth reserved for it (≥ 25% of slots) |
| `Visible` | Needed for the current or next frame to avoid visible pop (missing mip in view, near LOD) | EDF; ≥ 50% of remaining bandwidth |
| `Near` | Will be needed within ~2 s (next cells along predicted path) | EDF |
| `Prefetch` | Speculative, from hints | EDF, bandwidth-capped by the governor |
| `Background` | Caches, telemetry, shader caches, non-urgent tools work | Fills idle capacity only |

- A `Deadline` is either `Asap`, `By(Instant)` or `None`. Within a priority level, requests are
  served earliest-deadline-first. A request whose deadline is within `io.promote_ms` (default
  250 ms) and still unsatisfied is promoted one level, once.
- **Aging**: any request waiting longer than `io.max_wait_ms` (default 2,000 ms) is promoted, so
  `Background` work cannot starve indefinitely.
- **Deadline misses** are counted per priority and attributed to the requesting span; a
  `Visible` miss is a streaming hitch in the soak gates.

### Bandwidth model

Back-of-envelope numbers for sizing (P7 target, console baseline):

```text
Drive 300 km/h  = 83 m/s   -> new 128 m cell row every ~1.5 s
Fly   500 km/h  = 139 m/s  -> every ~0.9 s, but lower LODs (altitude) dominate
Near-ring cell payload (virtualised geometry pages + VT pages + collision + audio), compressed:
  ~40-80 MB per cell row at street level after page-level streaming
Sustained need: ~50-90 MB/s compressed per streaming source, peaks 1-2 GB/s on teleports/cuts
Device: NVMe 10+ GB/s with hardware decompression -> sustained headroom is large;
the hard part is latency under contention, not raw throughput
```

The governor targets ≤ 70% device utilisation in steady state so bursts (respawn, cinematic cut,
fast travel) can be absorbed. On PC min spec (≈ 3 GB/s NVMe, no hardware decompression) GPU
GDeflate or CPU zstd on 2–4 worker cores must sustain ≥ 1.5 GB/s decompressed.

### Package layout (`.mpak`)

```text
┌──────────────────────────────────────────────┐ 0
│ Header (4 KiB): magic, version, flags,       │
│ counts, offsets, Merkle root, signature      │
├──────────────────────────────────────────────┤
│ TOC: sorted by AssetId                       │  binary search / Eytzinger (v2)
│   entry: id, type, first_sub, sub_count      │
├──────────────────────────────────────────────┤
│ Sub-resource table                           │  (asset, level) -> block range
│   level 0 = coarsest (mip tail, LOD n, head) │
├──────────────────────────────────────────────┤
│ Block table: offset, csize, usize, codec,    │
│   dict id, xxh3                              │
├──────────────────────────────────────────────┤
│ Dictionaries (zstd)                          │
├──────────────────────────────────────────────┤
│ Data blocks, 4 KiB aligned, 64 KiB max       │  ordered: cell → asset type → level
└──────────────────────────────────────────────┘
```

- **Coarse first**: level 0 of every asset in a cell sits contiguously at the start of the cell
  range, so one large sequential read brings in a usable low-detail version of the whole cell;
  finer levels follow and are fetched on demand.
- **Locality ordering** comes from the cook: the pipeline orders assets by the world-partition
  cell that first hard-references them (from [asset-database](asset-database.md) closures), then
  by type and level. Built so far (IO-20): the closure of the cook's start content
  (`cook.start_content`) first, then everything else; cells are IO-34. Shared assets used by many cells go into "common" packages that stay resident.
- **Alignment**: 4 KiB alignment enables unbuffered/direct IO and registered-buffer reads.
- **Integrity**: xxh3 per block checked in debug and on first read of patched packages; blake3
  Merkle root over blocks signed with ed25519 by the build. Every signed package carries each
  block's blake3 (the Merkle leaves, IO-22, IO-25): a verified mount checks the signature over the
  tables and root at mount, and each block against its leaf on every read, before it is decoded.

### VFS mount stack

```text
priority  mount                               present in
  100     patch overlay (.mpak)                 shipping
   90     DLC / live content (.mpak)            shipping
   70     mod packages (.mmod, read-only)       shipping, P7; only allowed overrides
   50     base packages (.mpak)                 shipping
   20     loose cooked files (DDC mount)        dev (MountSource from asset-pipeline)
   10     cook-on-demand (DDC miss → cook)      dev editor only
    0     in-memory / test mounts               tests
```

Resolution walks mounts from high to low priority and returns the first hit, caching the
result per `AssetId` in a lock-free map that is invalidated per mount change. Patch overlays
therefore replace assets without rewriting base packages. A mod mount answers only for asset ids in
the allow-set its loader passed, so a mod cannot override anything its capabilities do not grant.

An unverified mount never shadows a verified package (IO-37), whatever the priorities: for every
asset and path a package mounted with `Vfs::mount_verified` (or a `mount_package_*verified` call)
holds, only a verified mount answers. The one exception is `mount_mod`, for the asset ids in its
allow-set and never by path. By id, when the first mount that has an asset is unverified and a
verified mount holds it too, the first verified or mod mount answers instead; by path, the
verified mounts answer first. `Vfs` records the trust from the call that made the mount, so a
`MountSource` cannot claim it. An unverified mount may still add assets no verified mount holds, a
verified patch shadows a verified base by priority, and with no verified mount the order is the
priorities alone.

Write mounts (`screenshots/`, `cache/`) sit outside the read stack. They map to platform known
directories and are never resolved for reads. Saves are not a mount: they go through platform
`write_atomic`.

### Residency

Each loaded sub-resource has a **score** recomputed in a background job every 100 ms:

```text
score = w_p * priority_class
      + w_d * 1 / (1 + distance_to_nearest_source_m / 64)
      + w_s * projected_screen_coverage        (from renderer feedback, optional)
      + w_r * recency (LRU-K, K = 2)
      + pin bonus (gameplay-critical, never evicted while pinned)
```

When a category exceeds its budget, or on a `MemoryPressure` event, the manager evicts the
lowest-scoring unreferenced or partially-needed resources first, preferring to drop the top
level of a multi-level resource (finest mip/LOD) over evicting it entirely. Budgets are per
category (`textures`, `geometry`, `audio`, `animation`, `collision`, `world`, `misc`), each set
by its `io.budget_*_mb`, and default to a split of the platform's streaming pool (console
baseline: 10 GB streaming pool out of the 24 GB game budget).

### Threading

- **IO threads**: one per physical device (usually one), plus one completion thread on Windows
  IOCP; they only submit, complete and copy small metadata.
- **Decompression and decode**: kernel jobs with `TaskPriority` derived from `IoPriority`
  (`Critical`/`Visible` → high, `Near`/`Prefetch` → streaming, `Background` → background).
- **Submission**: per-thread SPSC rings into the scheduler; no locks on the caller side.
- **State reads**: `StreamHandle::state()` is one atomic load; payload access is through an
  epoch-protected pointer so eviction cannot free memory a reader holds within a tick.

### Frame timeline

```text
Frame N main thread:  PreTick | Tick(s) | PostTick | Extract | Frame
                         ▲                                     │
       handle state polls (atomic) ─┘          world-partition / renderer issue requests
IO threads:  ── submit / complete continuously (never wait on main thread) ──────────►
Kernel jobs: ── decompress + decode at streaming priority, preempted by critical jobs ─►
Residency:   ── score update every 100 ms, eviction in background job ───────────────►
```

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine.

```rust
// ---------- Entry point ----------
/// Engine-wide IO service, stored as an ECS resource and reachable from any job.
pub struct Io { /* scheduler, vfs, residency, backends */ }

impl Io {
    pub fn new(desc: IoDesc, platform: &Platform, jobs: &JobSystem) -> Result<Io, IoError>;
    pub fn vfs(&self) -> &Vfs;
    pub fn residency(&self) -> &ResidencyManager;

    /// Typed asset load. Never blocks. Returns immediately with a handle.
    pub fn load<T: StreamAsset>(&self, id: AssetId, opts: LoadOpts) -> StreamHandle<T>;
    /// Raw byte-range read (virtual texture pages, geometry pages, audio chunks).
    pub fn request(&self, req: IoRequest) -> RequestHandle;
    pub fn hint(&self, hints: &[PrefetchHint]);
    pub fn register_decoder<T: StreamAsset>(&self, decoder: Box<dyn AssetDecoder<Output = T>>);
    pub fn stats(&self) -> IoStats;
}

pub struct IoDesc {
    pub streaming_pool_bytes: u64,
    pub category_budgets: Vec<(StreamCategory, u64)>,
    pub max_in_flight_bytes: u64,        // read buffers not yet decoded
    pub device_profile: Option<DeviceProfile>, // None = auto-measure at boot
}

pub struct LoadOpts {
    pub priority: IoPriority,
    pub deadline: Deadline,
    pub min_level: u8,                   // coarsest level that counts as usable
    pub target_level: u8,                // finest level wanted now
    pub pin: bool,                       // gameplay-critical; never evicted while pinned
}

// ---------- Requests ----------
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Reflect)]
pub enum IoPriority { Background, Prefetch, Near, Visible, Critical }

#[derive(Clone, Copy, Debug, Reflect)]
pub enum Deadline { Asap, By(Instant), None }

pub struct IoRequest {
    pub source: IoSource,
    pub priority: IoPriority,
    pub deadline: Deadline,
    pub dest: IoDestination,
    pub category: StreamCategory,
    pub tag: RequestTag,                 // for tracing and attribution
}

pub enum IoSource {
    /// Sub-resource of a packaged asset (resolved through Vfs + RuntimeRegistry).
    Asset { id: AssetId, level: u8 },
    /// Explicit range of an asset's payload (VT page, geometry page).
    AssetRange { id: AssetId, offset: u64, len: u32 },
    /// Path in the Vfs (dev tools, config). Saves use platform write_atomic.
    Path { path: VfsPath, offset: u64, len: Option<u64> },
}

pub enum IoDestination {
    /// CPU memory owned by the IO system, handed to the decoder or the caller.
    Cpu,
    /// Caller-provided buffer; must stay alive until completion (enforced by the handle).
    CpuInto(PinnedBuf),
    /// GPU staging through the RHI-implemented sink; decompression on GPU if codec allows.
    Gpu(GpuUploadTarget),
}

pub struct RequestHandle { /* id + completion cell */ }

impl RequestHandle {
    pub fn status(&self) -> RequestStatus;     // Queued, InFlight, Done, Failed(IoError), Cancelled
    pub fn reprioritise(&self, p: IoPriority, d: Deadline);
    pub fn cancel(&self);
    pub fn take_bytes(&self) -> Option<IoBytes>;
}

// ---------- Typed handles ----------
/// Reference-counted, typed streaming handle. Clone is cheap (atomic increment).
pub struct StreamHandle<T: StreamAsset> { /* slot index, generation, phantom */ }

impl<T: StreamAsset> StreamHandle<T> {
    pub fn id(&self) -> AssetId;
    pub fn state(&self) -> StreamState;       // one atomic load
    /// Borrow the resident payload for the current tick/frame, or None if not usable yet.
    pub fn get<'g>(&self, guard: &'g EpochGuard) -> Option<&'g T>;
    pub fn resident_level(&self) -> Option<u8>;
    pub fn set_target_level(&self, level: u8, priority: IoPriority);
    /// Only allowed inside a LoadingScope or in tools; diagnostics flags misuse.
    pub fn wait(&self, scope: &LoadingScope) -> Result<&T, IoError>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Reflect)]
pub enum StreamState { Pending, Partial(u8), Resident, Failed }

/// Implemented by runtime asset types that can be streamed.
pub trait StreamAsset: AssetType + Send + Sync + 'static {
    const CATEGORY: StreamCategory;
    /// Number of independently loadable levels (mips, LODs, chunks). 1 = all-or-nothing.
    fn level_count(header: &AssetHeader) -> u8;
}

/// Turns raw (decompressed) bytes into the runtime form. Runs on kernel jobs.
pub trait AssetDecoder: Send + Sync + 'static {
    type Output: StreamAsset;
    fn decode(&self, ctx: &mut DecodeCtx<'_>, level: u8, bytes: IoBytes) -> Result<DecodeResult<Self::Output>, IoError>;
    /// Merge a finer level into an already resident payload (mip append, LOD add).
    fn upgrade(&self, ctx: &mut DecodeCtx<'_>, current: &mut Self::Output, level: u8, bytes: IoBytes) -> Result<(), IoError>;
    /// Drop finer levels down to `level` to free memory under pressure.
    fn downgrade(&self, current: &mut Self::Output, level: u8) -> u64; // bytes freed
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum StreamCategory { Textures, Geometry, Audio, Animation, Collision, World, Misc }

// ---------- Prefetch ----------
#[derive(Clone, Debug, Reflect)]
pub struct PrefetchHint {
    pub assets: HintTarget,              // explicit IDs or a cell manifest ID
    pub expected_in: Duration,           // predicted time until needed
    pub confidence: f32,                 // 0..1
    pub level: u8,
    pub source: HintSource,              // StreamingSource, Camera, Gameplay, Cinematic
}

pub enum HintTarget { Assets(SmallVec<[AssetId; 8]>), Manifest(AssetId) }

// ---------- VFS ----------
pub struct Vfs { /* mount stack */ }

impl Vfs {
    pub fn mount(&self, mount: Box<dyn MountSource>, priority: i32) -> MountId;
    pub fn unmount(&self, id: MountId);
    pub fn resolve(&self, id: AssetId, level: u8) -> Option<ResolvedRange>;
    pub fn resolve_path(&self, path: &VfsPath) -> Option<ResolvedRange>;
    /// Drop cached resolutions for these assets (hot reload, patch applied).
    pub fn invalidate(&self, ids: &[AssetId]);
    /// Write mounts only (screenshots, caches). Saves use platform PlatformFs::write_atomic.
    pub fn open_write(&self, path: &VfsPath) -> Result<VfsWriter, IoError>;
    /// A package signed with `key`, checked before it mounts. No unverified mount shadows it (IO-37).
    pub fn mount_verified(&self, mount: PackageMount, key: &VerifyingKey, priority: i32)
        -> Result<MountId, IoError>;
    /// Read-only mod mount. `allowed` is the ids in the mod's ModManifest.overrides that the game
    /// also permits, never the mod's list alone: those may stand in front of a verified package.
    pub fn mount_mod(&self, mount: Box<dyn MountSource>, allowed: &[AssetId]) -> MountId;
}

/// Implemented by packages (built in), loose dev files (built in), the asset-pipeline DDC
/// mount, network/devkit mounts and test mounts.
pub trait MountSource: Send + Sync + 'static {
    fn name(&self) -> &str;
    fn lookup(&self, id: AssetId, level: u8) -> Option<ResolvedRange>;
    fn lookup_path(&self, path: &VfsPath) -> Option<ResolvedRange>;
    /// Optional: produce data on miss (cook-on-demand). Async; returns a handle the scheduler polls.
    fn produce(&self, _id: AssetId) -> Option<ProduceHandle> { None }
}

// ---------- Packages ----------
/// Layout constants and reader/writer for .mpak. Writers live behind feature "tools".
pub struct PackageFormat;

impl PackageFormat {
    pub const MAGIC: [u8; 4] = *b"MPAK";
    pub const VERSION: u16 = 1;
    pub const BLOCK_ALIGN: u32 = 4096;
    pub const MAX_BLOCK: u32 = 64 * 1024;
    pub fn open(fs: &PlatformFs, path: &str, verify: VerifyMode) -> Result<PackageReader, IoError>;
    #[cfg(feature = "tools")]
    pub fn writer(desc: PackageWriterDesc) -> PackageWriter;
}

#[cfg(feature = "tools")]
pub struct PackageWriterDesc {
    pub order: Vec<(AssetId, LocalityKey)>,   // cell, type, level ordering from the cook
    pub codec_policy: CodecPolicy,            // per category: Zstd{level, dict}, Lz4, GDeflate, Raw
    pub sign_key: Option<SigningKeyRef>,
}

// ---------- Residency ----------
pub struct ResidencyManager { /* budgets, scores, LRU-K */ }

impl ResidencyManager {
    pub fn set_budget(&self, cat: StreamCategory, bytes: u64);
    pub fn usage(&self) -> Vec<CategoryUsage>;
    pub fn on_memory_pressure(&self, level: MemoryPressure);
    pub fn set_sources(&self, sources: &[ResidencySource]); // positions from world-partition
    pub fn report_coverage(&self, items: &[(AssetId, f32)]); // optional renderer feedback
}

// ---------- GPU path (implemented by euc_rhi) ----------
pub trait GpuUploadSink: Send + Sync + 'static {
    fn supports(&self, codec: Codec) -> bool;
    fn begin(&self, target: &GpuUploadTarget, bytes: u64) -> Result<StagingSlice, IoError>;
    fn submit(&self, slice: StagingSlice, codec: Codec, blocks: &[BlockDesc]) -> GpuUploadTicket;
    fn poll(&self, ticket: GpuUploadTicket) -> bool;
}

// ---------- Loading scopes (the only place blocking waits are allowed) ----------
pub struct LoadingScope { /* marks frame as loading; disables hitch gate */ }

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum IoError {
    #[error("asset {0:?} not found in any mount")]
    NotFound(AssetId),
    #[error("integrity check failed for block {block} of {package}")]
    Corrupt { package: String, block: u32 },
    #[error("`{package}` is not signed with this game's content key {key}: {why}")]
    Untrusted { package: String, key: String, why: SignatureFault },
    #[error("decoder for {type_name} failed: {reason}")]
    Decode { type_name: &'static str, reason: String },
    #[error("device error: {0}")]
    Device(String),
    #[error("cancelled")]
    Cancelled,
    #[error("blocking wait outside LoadingScope")]
    IllegalWait,
}
```

Example: a consumer-side system (it would live in an L3 crate such as `euc_renderer`) upgrading
texture levels as objects approach the camera. `TextureSet` is illustrative.

```rust
fn update_texture_levels(
    views: Query<&View>,
    q: Query<(&WorldPos, &TextureSet), Changed<WorldPos>>,
) {
    let Ok(view) = views.single() else { return };
    for (pos, set) in q.iter() {
        let level = level_for_distance(view.distance_to(*pos));
        set.albedo.set_target_level(level, IoPriority::Visible);
    }
}
```

## Data formats and schemas

- **`.mpak` header (4 KiB, little-endian)**: `{magic "MPAK", version u16, flags u16,
  asset_count u32, sub_count u32, block_count u32, dict_count u16, toc_off u64, sub_off u64,
  block_off u64, dict_off u64, data_off u64, merkle_root [u8;32], signature [u8;64],
  build_id u128, platform u32, names_off u64, names_len u64, range_chunk u32}`; the known fields
  end at byte 198. Bytes 198 to 4096 are reserved: written as zero and covered by the signature
  (IO-23). A new informational field may go there without a version bump; a field a reader must
  understand also sets a required flag bit (8 to 15).
- **TOC entry (32 B)**: `{asset_id u128, type_id u32, first_sub u32, sub_count u16, flags u16, pad u32}`.
- **Sub-resource entry (24 B)**: `{first_block u32, block_count u32, uncompressed_size u64,
  level u8, codec u8, dest_kind u8 (Cpu/Gpu), pad [u8;5]}`.
- **Block entry (24 B)**: `{offset u64, csize u32, usize u32, dict u16, codec u8, codec_flags u8,
  xxh3_32 u32}`. v1 named `codec_flags` `pad`; it must be 0 for every codec defined so far.
- **Dictionary entry (24 B)**, `dict_count` of them at `dict_off`, after the path table:
  `{offset u64, size u32, zstd_dict_id u32 (0 for raw content), codec u8, pad [u8;3], xxh3_32 u32}`.
  The decision record listed a further `pad u32`, which would make 28 B; the 24 B size is kept
  and that pad dropped. The dictionaries' bytes follow the table, before `data_off`, so the
  signature covers them. At most 1,024 dictionaries of at most 1 MiB each. A block's `dict` is
  1-based (0 is none) and must be 0 for `Raw` blocks.
- **Version 2 (IO-05).** Writers write 2; readers take 1 and 2, and a v1 package's blocks are all
  `Raw`. The codec in each block is authoritative; a level's `codec` is the one codec its blocks
  may use besides `Raw`. A block is stored `Raw` unless compressing it saves at least one 4 KiB
  unit. A `Zstd` block is exactly one frame with its content size, no checksum or dictionary id,
  decoded with a 128 KiB window limit into exactly `usize` bytes, and `0 < csize < usize`. Block
  hashes and the Merkle root cover the stored bytes and are checked before anything is
  decompressed. Header flag bits 0–7 are informational (bit 0 a path table, bit 1 signed,
  bit 2 range chunks, bit 3 a block hash table); bits 8–15 name required features, and a
  reader that does not know one refuses the package. A block codec this build cannot decode makes
  the mount fail; nothing falls back silently. Alignment is writer policy: readers do not require
  it. Decision record: `reviews/io05-zstd-decision.md` (project files).
- **Merkle root**: `blake3(field("euc.mpak merkle v1") || leaf 0 || ... || leaf n-1)`, where
  `field` is the content hasher's length-prefixed field, n is `block_count`, and leaf i is the
  32-byte blake3 of block i's stored bytes. A flat hash, not a tree; a tree needs a new tag and a
  ruling (IO-22 C4).
- **Block hash table (IO-22)**: with flag bit 3, `block_count` leaves of 32 B, in block order,
  starting exactly at `block_off + 24 × block_count`; the path table starts right after it. The
  flag needs version 2, and the table must end at or before `names_off`. A reader checks at open
  that the leaves make the header's root, and checks every block it reads against its leaf. For
  an unsigned package that proves only that the table and the root agree, not who made them.
- **Package digest (IO-24)**: `blake3(field("euc.mpak digest v1") || signed prefix || merkle
  root)`, where the signed prefix is the blake3 the signature covers besides the root (the
  header with the signed flag set and the signature zeroed, then `HEADER_SIZE..data_off`). It
  covers every header byte, table, leaf, path and dictionary and the root, and leaves out only
  the signature and the signed flag, so signing does not change it. Only a package with the
  block hash table has one. A web release's page names it per package URL in
  `<meta name="euc-content-digests" content="<url> <64 lowercase hex>; ...">`.
- **Threat model (IO-22, IO-24, IO-37).** A signed package read over HTTP is protected against a server, proxy
  or CDN that changes any byte: a block that does not match its signed leaf is refused and
  fetched again, and the worst a hostile server can do is make reads fail. Rollback of a package
  under a pinned page (an older, validly signed or self-consistent package served at the page's
  URL) and chunks mixed from two builds are in scope and met (IO-24): the page's digest is
  checked from the tables before any block is read or any chunk past them fetched, every later
  answer must keep the package's length, and a chunk of another build fails its leaf. A package
  signed with another key, or not signed, is in scope and met for a build that carries a content
  key (IO-37): it is refused on every route before any block is read, and no unverified mount
  shadows the verified one. A build without a key does not check signatures. Out of
  scope: a player who changes the game's own files on their disk, the program that holds the key
  among them; the `.mreg` beside a package, trusted by its build id (IO-40); rollback of a whole release by the origin that serves the page (an old page, wasm and
  package together), trust in the wasm and the page that carry the pin and the key (the page's
  own origin and its integrity), and key management (packaging).
- **Codecs**: `0 Raw`, `1 Lz4`, `2 Zstd`, `3 GDeflate`, `4 Reserved (Oodle-class plugin)`, `5–127`
  reserved for engine codecs, `128–255` for platform and vendor codecs.
  Defaults by category: textures and geometry pages GDeflate (GPU path) with Zstd fallback;
  audio Raw (already Opus/ADPCM encoded); animation and collision Zstd level 9 with per-type
  dictionary; small metadata LZ4.
- **Cell manifests**: produced by the cook as small assets (`euc.cell_manifest`) listing the
  hard-dependency closure of a cell with levels, so `HintTarget::Manifest` expands without
  touching the asset database at runtime.
- **IO trace (`.miotrace`)**: binary log of `{t_ns, request_id, source, priority, deadline_ns,
  bytes, resolved (mount, file, offset), complete_ns, status}`, zstd-compressed; replayable.
- **Device profile (RON)**: measured or declared `{seq_read_gbps, rand_4k_iops, latency_us_p50,
  latency_us_p99, gpu_decompress: bool}`.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `io.coalesce_gap_kb` | 256 | Merge reads whose gap is below this |
| `io.queue_depth` | auto (NVMe 64, SATA 16, HDD 2) | Target outstanding reads per device |
| `io.critical_reserve_pct` | 25 | Queue slots reserved for `Critical` |
| `io.promote_ms` | 250 | Promote a request one level when its deadline is this close |
| `io.max_wait_ms` | 2000 | Aging threshold |
| `io.prefetch_bandwidth_pct` | 30 | Max share of measured bandwidth for `Prefetch` |
| `io.max_in_flight_mb` | 512 (console), 256 (PC min) | Memory for data read from disk and waiting to be decoded, and for decoded data waiting for its consumer, counted together. A read starts when its sizes fit (IO-12) |
| `io.residency_tick_ms` | 100 | Score update period |
| `io.verify_blocks` | `FirstRead` (shipping), `Always` (debug) | Block hash checking |
| `io.zstd_level` | 9 | zstd level for package blocks in the cook (0 to 19; 0 stores them raw) |
| `io.gpu_decompress` | auto | Use GPU decompression when the RHI sink supports it |

## Integration points

| Module | IO consumes | IO provides |
|---|---|---|
| [platform](../core/platform.md) | `PlatformFs` (open, direct IO flags, file handles, `submit_reads`, `poll_completions`, `known_dir`), `gpu_direct_io` cap, `spawn_thread` and affinity | — |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority`, `JobHandle` | — |
| [memory](../core/memory.md) | `MemTag`, `MemoryBudget`, `MemoryPressure` events, `Pool<T>` for request slots | Residency usage in `BudgetReport` |
| [asset-database](asset-database.md) | `AssetId`, `ContentHash`, `RuntimeRegistry` (redirects, types, package hints), `AssetType` | — |
| [reflection](../core/reflection.md) | `Reflect`, `CVar<T>` | — |
| [diagnostics](../core/diagnostics.md) | `tracing`, `Metrics`, `BudgetMonitor` | `euc.io.*` spans; deadline-miss and hitch attribution |
| [asset-pipeline](asset-pipeline.md) | `MountSource` implementation (DDC mount, cook-on-demand) | `PackageFormat` writer for dev packages; `Vfs::invalidate` for hot reload |
| [world-partition](../world/world-partition.md) | — | `Io::load`, `PrefetchHint`, `StreamHandle<T>`, `ResidencyManager::set_sources`, cell manifests |
| [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md) | Coverage feedback (`report_coverage`) | `IoRequest` with `AssetRange` for VT and geometry pages, `IoDestination::Gpu`; the screenshots write mount (renderer) |
| [rhi](../rendering/rhi.md) | `GpuUploadSink` implementation | GDeflate blocks and staging requests |
| [audio-engine](../audio/audio-engine.md) | — | Chunked streaming of music/dialogue (`Audio` category); audio thread reads through lock-free handles only |
| [animation](../simulation/animation.md), [physics](../simulation/physics.md) (collision data) | `AssetDecoder` impls | Typed loads |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — | `PackageFormat` writer, signing, mount priorities for patches and DLC |
| [gameplay-framework](../gameplay/gameplay-framework.md) | — | Nothing for saves: they go through platform `write_atomic` |
| [scripting](../gameplay/scripting.md) | Mod override allow-set (plain `AssetId`s) from its mod loader | `Vfs::mount_mod` for `.mmod` packages (P7) |
| [telemetry-liveops](../build-ops/telemetry-liveops.md) | — | Streaming stats and hitch heatmaps |
| [engine-mcp](../ai-tooling/engine-mcp.md), [verification](../ai-tooling/verification.md) | `AgentSurface` | `io.*` commands, IO traces, device simulator |

**Interface requests**

- **Peer edge (README §7.1)**: [asset-pipeline](asset-pipeline.md) depends on `euc_io` (both L1)
  to implement `MountSource` for its derived-data cache and to write dev `.mpak` packages. The
  edge is one-directional (pipeline → io); `euc_io` never depends on the pipeline. Both specs list
  it, so it is accepted.
- **platform**: OS async reads live in `euc_io` over `PlatformFs` (PLAT-D8); there is no separate backends crate. Platform
  provides `submit_reads`, `poll_completions`, direct-IO flags, the `gpu_direct_io` handle and a
  `Screenshots` known directory.
- **rhi**: implement `GpuUploadSink` (defined here so L1 does not depend on L2). Needs a copy
  queue, a staging ring and a GDeflate compute decompressor.
- **memory**: add `MemTag::Io` (in-flight buffers) and per-`StreamCategory` sub-tags; deliver
  `MemoryPressure` to IO at high priority.
- **world-partition**: expose streaming source positions and velocities each tick for
  `ResidencyManager::set_sources`, and emit `PrefetchHint` with `HintTarget::Manifest`.
- **runtime-kernel**: a `TaskPriority` level for streaming work between normal and background
  (assumed named `Streaming`).

## Performance budgets

Measured on the console-baseline reference (README §2.1, NVMe 10 GB/s with hardware
decompression) unless stated; "PC min" rows use a 3 GB/s NVMe and no hardware decompression.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Submit cost per request (caller side) | ≤ 150 ns | 500 ns | `bench_submit` |
| Scheduler overhead per request | ≤ 2 µs | 5 µs | `bench_schedule_100k` |
| Requests in flight supported | 100k queued, 256 outstanding at device | — | stress test |
| `Critical` 1 MiB load latency under full prefetch load, p99 | ≤ 8 ms | 16 ms | `stress_critical_latency` |
| `Visible` deadline misses during 300 km/h drive soak | 0 per hour | ≤ 3 per hour, none > 1 frame | `soak_drive_300` |
| Sustained read throughput (sequential cell ranges) | ≥ 80% of device rated | 60% | `bench_seq_throughput` |
| CPU zstd decompression, PC min, 4 workers | ≥ 2 GB/s decompressed | 1.5 GB/s | `bench_zstd_parallel` |
| GPU GDeflate decompression | ≥ 10 GB/s decompressed | 5 GB/s | `bench_gpu_decompress` (with RHI) |
| Main-thread blocking on IO | 0 µs per frame outside `LoadingScope` | 0 | hitch gate |
| `StreamHandle::state()` | ≤ 5 ns | 20 ns | `bench_handle_state` |
| Residency score update, 1M resident sub-resources | ≤ 2 ms per 100 ms tick (background) | 5 ms | `bench_residency_1m` |
| Eviction response to `MemoryPressure::Critical` | free 512 MB in ≤ 50 ms | 100 ms | `stress_pressure` |
| Mount resolution (cached) | ≤ 50 ns | 200 ns | `bench_resolve` |
| Package TOC memory per asset | ≤ 64 B | 96 B | file size / assets |
| Boot to first interactive frame (P7, NVMe) | ≤ 10 s | 20 s | boot benchmark |
| Fast-travel to a cold region (P7) | ≤ 2 s to playable at level 0, ≤ 5 s to full detail | 4 s / 10 s | `stress_teleport` |

Engine-level context: README §2.2 requires driving at 300 km/h and flying at 500 km/h with no
visible pop-in or hitches; the hitch gate (no frame > 2× budget) treats any `Visible` deadline
miss that caused a missing LOD as a failure.

## Open-source starting points

Verify current versions and licences at implementation time.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `io-uring` (MIT/Apache-2.0) | latest stable 0.x | Not a dependency here | Linux submission, wrapped once in platform's Linux backend (README §7.2: one wrapper per crate) | Low-level; no scheduler; kernel-version feature differences | We own batching and ordering above `submit_reads`. Why: our scheduler, not a generic runtime, must decide ordering |
| `tokio` / `glommio` | latest stable | Reference only | Design reference for async runtimes and thread-per-core IO | General-purpose executors conflict with kernel jobs and priorities | Not used at runtime; IO threads are ours (README §8.2 exception). Why: one scheduler for priorities and deadlines |
| DirectStorage SDK (Microsoft, proprietary redistributable) | latest | 0 (Windows only, flag licence) | GPU decompression and batched NVMe reads on Windows | Windows-only; licence needs human approval; vendor-controlled | Wrapped in platform's Windows backend behind a feature (`gpu_direct_io`); own GDeflate compute path (via RHI) as the portable fallback. Why: same `.mpak` must run everywhere |
| GDeflate reference codec (open source in the DirectStorage repo, permissive; verify) | latest | 1 | CPU encoder for the cook and CPU fallback decoder | Encoder speed; reference quality | Port encoder hot loops to SIMD Rust in v2; GPU decoder shader lives with the RHI. Why: cook time and portability |
| `zstd` =0.14.3 over libzstd 1.5.7 (BSD-3-Clause, decided 2026-10-25), wrapped by `euc_compress` | =0.14.3 | 0 → 1 | Default CPU codec, dictionary training | FFI; one context per thread required | Pool decoder contexts per worker; in v2 evaluate a pure-Rust decoder for Miri-testable paths. Why: per-block parallel decode with zero allocation |
| `lz4_flex` (MIT) | latest stable | 0 | Low-latency codec for small and critical data | Lower ratio | Keep |
| Oodle-class commercial codec | — | Optional plugin | Higher ratio at similar speed | Commercial licence | Codec slot `4` reserved; human licence decision required. Why: smaller downloads and faster loads on some platforms |
| `memmap2` (MIT/Apache-2.0) | latest stable | 0 | Memory-mapping package headers and TOCs | Page-fault latency on cold maps | Pre-touch TOCs at mount on a background job |
| `crossbeam` (MIT/Apache-2.0) | latest stable | 0 → 2 | SPSC/MPSC rings for submission and completion | Generic; extra fences | Replace hot rings with in-house fixed-capacity rings in `euc_memory`-backed storage in v2 (Miri/loom tested). Why: 100k requests/s with nanosecond submit |
| `xxhash-rust` (BSL-1.0, on the README §7.2 allow-list), `blake3` (CC0/Apache-2.0), `ed25519-dalek` (BSD-3-Clause) | latest stable | 0 | Block hashes, Merkle roots, package signatures | None significant | Keep; signing keys handled by [packaging-deployment](../build-ops/packaging-deployment.md) |
| `bevy_asset`, Unreal IoStore / Zen loader (study) | — | Reference | Design references for handles, loaders, container formats | Not designed for our priority/deadline model | Borrow ideas only |

Nothing open source provides deadline-aware game streaming with partial residency at this
scale; the scheduler, residency manager and `.mpak` are in-house from v1.

## Everything needed to be fully operational

- **Platform async submission** (`submit_reads`) on Linux, Windows and macOS in v1; console paths
  in platform's private backend crates (NDA repos) by P6.
- **Decoders** registered by consumers: textures (renderer), geometry pages (geometry), audio
  chunks (audio-engine), animation clips (animation), collision (physics), cell data (world-partition).
- **RHI work**: `GpuUploadSink` implementation with a dedicated copy queue and GDeflate compute shader.
- **Cook integration**: locality ordering inputs from world-partition and the asset database;
  dictionary training per asset type in the pipeline.
- **Dev mounts**: DDC mount and cook-on-demand from [asset-pipeline](asset-pipeline.md); network
  mount for consoles and remote devkits.
- **Editor UI**: streaming overlay (bandwidth by priority, queue depth, misses), residency
  browser (per category, top consumers), IO trace viewer (timeline with request lanes), and a
  "streaming heatmap" view in the world editor fed by recorded traces.
- **Test data**: synthetic open-world package sets at P4 (16 km²) and P7 (200 km²) scales;
  recorded drive/fly traces; corrupt-package fixtures.
- **Device simulator** profiles: console baseline, PC min, SATA SSD, HDD, network devkit.
- **Docs**: rustdoc with examples; `AGENT.md` with invariants.
- **CI gates**: unit, property, loom, Miri, fuzz, perf benches, streaming soak.

### Definition of done (v1, P2; v2, P4)

- [ ] v1: all "What to build" items 1–12, 14, 16, 19 exist behind this API (over platform's Linux, Windows, macOS submission; CPU codecs; loose and `.mpak` mounts; residency with budgets).
- [ ] v1: the P2 game loads entirely through `euc_io` with zero main-thread blocking outside `LoadingScope`.
- [ ] v1: fuzzing of `.mpak` reader clean; Miri/loom clean on rings and handle epochs.
- [ ] v2: GPU decompression path, prefetch intake, bandwidth governor, IO recorder/replayer and device simulator (items 7, 13, 15, 17, 18, 20).
- [ ] v2: the P4 world frame passes the 300 km/h 1-hour soak with zero `Visible` deadline misses.
- [ ] All hard-limit budgets met; targets tracked.
- [ ] Agent surface registered with contract tests.

v3 (P7) adds: console backends, flight at 500 km/h soak, fast-travel budget, per-title tuned
layouts from recorded traces.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Priority ordering, EDF within level, promotion and aging, coalescing, cancellation, mount resolution order, redirect handling | 100% of listed behaviours; line coverage ≥ 90% for scheduler and residency |
| Property (`proptest`) | Random request streams against a reference scheduler model; every request completes or is cancelled; ordering constraints hold | 10k cases per CI run, 1M nightly; zero violations |
| Property | Residency: usage never exceeds budget + one in-flight block per category; pinned data never evicted | Zero violations |
| Concurrency | `loom` models of submission rings, handle state transitions and epoch reclamation | All interleavings pass |
| UB | Miri on ring buffers, pinned buffers, handle epochs | Clean |
| Integration | Backend parity: same trace through io_uring, IOCP and fallback backends produces identical bytes and completion sets | 100% |
| Golden | `.mpak` writer output for a fixture set | Byte-identical across runs and machines |
| Fuzz | `cargo fuzz` on `.mpak` header/TOC/block tables, corrupted blocks, truncated files | 2 CPU-hours nightly; zero crashes; corruption always reported as `IoError::Corrupt` |
| Perf | Bench suite above | Hard limits block merge; > 5% regression needs approval |
| Soak | Drive 300 km/h (P4 map, 1 h), fly 500 km/h (P7 map, 1 h), random teleports every 30 s (P7, 1 h) on console-baseline and PC-min device profiles | Budget table thresholds; no memory growth > 1% after warm-up |
| Fault injection | Device errors, slow device (10× latency), full memory pressure | No panic; graceful degradation to lower levels; misses reported |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: public types from this doc as stubs, compile-only. Context: API sketch, workspace conventions.
2. **Portable fallback backend + device simulator**: thread-pool reads with a latency/throughput model. Gate: unit tests; makes every later task testable without real devices.
3. **Scheduler**: priority levels, EDF, promotion, aging, coalescing, cancellation. Gate: property tests vs reference model; `bench_schedule_100k`.
4. **Submission rings and `StreamHandle` state machine** with epoch reclamation. Gate: loom + Miri; `bench_submit`, `bench_handle_state`.
5. **`.mpak` reader and writer**. Gate: golden writer output, fuzz reader.
6. **VFS and mounts** (loose, package, in-memory). Gate: mount-order unit tests, resolve bench.
7. **CPU codecs and decode pipeline** (`AssetDecoder`, parallel block decode). Gate: throughput benches.
8. **Residency manager**: budgets, scoring, eviction, levels, pressure. Gate: residency property tests, pressure stress test.
9. **Native backend adapters** over platform `submit_reads` (io_uring, IOCP and dispatch IO are platform's task 8). Gate: backend parity test, throughput bench on reference hardware.
10. **GPU path** with the RHI team's `GpuUploadSink`. Gate: GPU decompress bench, parity with CPU decode.
11. **Prefetch intake and bandwidth governor**. Gate: drive/fly soak on simulator, then on hardware.
12. **IO recorder/replayer, telemetry, overlay data, agent surface**. Gate: contract tests; replay determinism (same trace → same schedule on simulator).

### Context to give agents

- This doc; `PlatformFs`, `JobSystem`/`TaskPriority`, `MemoryPressure` and `RuntimeRegistry` API sections; the crate's `AGENT.md`.
- For scheduler tasks: "Priorities and deadlines" verbatim and the reference scheduler model.
- For backend tasks: the backend trait, the parity test, and the platform's IO documentation.

### Invariants to put in every prompt

1. Nothing on the main thread blocks on IO outside a `LoadingScope`.
2. Callers never take locks to submit a request or read a handle state.
3. Memory for a payload is never freed while any reader holds an epoch guard covering it.
4. Residency never exceeds a category budget by more than one in-flight block.
5. `Critical` requests always have reserved queue capacity; prefetch never consumes it.
6. Content from packages is untrusted until its block hash (and, for downloaded content, package signature) verifies.
7. Only `euc_io` IO threads and kernel jobs touch files on hot paths; no ad-hoc threads.
8. Every `unsafe` block has a `// SAFETY:` comment and a Miri or loom test.

### Known traps for agents

- Adding a `Mutex` around the request queue "temporarily"; it destroys tail latency under load.
- Calling `wait()` in gameplay code to fix a race; the hitch gate will catch it, but agents tend to wrap it in a fake `LoadingScope`. Reviewers must reject that.
- Tuning the scheduler against one recorded trace (overfitting); gates use randomised and multiple recorded traces.
- Ignoring partial levels and loading whole assets, which passes small tests and blows budgets at P4.
- Treating the device simulator as ground truth; hardware runs are required before closing perf tasks.
- Using `std::fs` directly instead of `PlatformFs`.

### Human review required

- All `unsafe` code, `.mpak` format changes, integrity/signature verification, backend changes
  for consoles, new codec dependencies and licences (DirectStorage, Oodle-class), and budget changes.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `io.` namespace.
Reads need `world.read`. `io.load`, `io.hint`, `io.set_budget` and `io.pressure` need
`world.write`; `io.device_profile` and `io.trace_replay` need `session.manage`; trace start and
stop need `capture`. Mutating commands are audit-logged; none are available in shipping builds.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `io.stats` | `{window_ms?}` | `IoStats` JSON: bandwidth by priority, queue depth, misses, in-flight bytes | None |
| `io.residency` | `{category?, top?: n}` | `[{id, category, level, bytes, score, pinned}]` | None |
| `io.mounts` | — | `[{id, name, priority, kind, verified}]` | None |
| `io.resolve` | `{id, level}` | `{mount, file, offset, len, codec}` | None |
| `io.load` | `{id, priority, level}` | `{state, ms_to_resident}` | Loads asset (headless/editor) |
| `io.hint` | `PrefetchHint` JSON | `{ok}` | Queues prefetch |
| `io.set_budget` | `{category, bytes}` | `{ok}` | Changes budget for this session |
| `io.pressure` | `{level}` | `{bytes_freed, ms}` | Simulates `MemoryPressure` |
| `io.device_profile` | `{profile}` | `{ok}` | Switches device simulator profile |
| `io.trace_start` / `io.trace_stop` | `{}` | `{trace_id}` / `{path, requests}` | Records an IO trace |
| `io.trace_replay` | `{trace_id, profile, scheduler_overrides?}` | `{misses, p99_latency_ms, utilisation}` | Offline replay on simulator |
| `io.verify_package` | `{path}` | `{ok, bad_blocks: []}` | None |

Invariants exposed to agents (`io.invariants`): the eight invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Fallback plus adapters over platform io_uring, IOCP and dispatch submission, scheduler, `.mpak` v1, CPU codecs, residency with budgets, loose/DDC/package mounts | P4 open world: any `Visible` miss in drive soak, or CPU decode > 15% of a core at 300 km/h |
| v2 | P4–P5 | GPU decompression, prefetch + governor, IO traces and offline layout tuning, in-house rings, Eytzinger TOC, coverage feedback from renderer | P6/P7: fast-travel budget missed, console backends needed, 500 km/h flight soak fails |
| v3 | P6–P7 | Console paths through platform, trace-driven prefetch tables (built offline from recorded traces; no model at runtime), read-only mod mount, per-title layout optimisation in the cook, networked streaming for cloud/edge clients | — (10-year target) |

10-year notes: storage will be faster, but worlds and asset density will grow faster still, and
latency under contention will remain the hard part. Keep the request model (priority, deadline,
level) stable so the scheduler and layout optimiser can be improved by agents against recorded
traces without touching consumers.

## Risks and open questions

- **GPU decompression availability varies by platform and driver.** Mitigation: every block has
  a CPU-decodable fallback codec chosen at cook time per platform; parity tests.
- **Prefetch mispredictions waste bandwidth.** Mitigation: confidence-weighted, bandwidth-capped
  prefetch; measure hit rate (target ≥ 70% of prefetched bytes used within 10 s).
- **Epoch-based reclamation bugs** cause use-after-free. Mitigation: loom models, Miri, and an
  ASan CI job on the native backends.
- **Package layout depends on world-partition decisions** (cell size, data layers). Mitigation:
  layout ordering is data (`LocalityKey`) produced by the cook, not hard-coded here.
- **Console SDK constraints** (NDA, file system limits) may force format variants. Mitigation:
  `platform` field in the header; per-platform writer options.
- **zstd.** Decided 2026-10-25 under Ollie's delegation (IO-05): `zstd` =0.14.3 over libzstd
  1.5.7, BSD-3-Clause (the BSD option of its dual licence), only through `euc_compress`, with
  exact pins and the `legacy`, `zstdmt`, `pkg-config` and `bindgen` features banned in
  `deny.toml`. A bump changes cooked bytes, so it is a reviewed change with new goldens. Decision
  record: `reviews/io05-zstd-decision.md` (project files). BSL-1.0 (`xxhash-rust`) is on the
  README §7.2 allow-list.
- **Open question**: should virtual texture and geometry page streaming bypass `StreamHandle`
  and use raw `IoRequest` ranges only? Current lean: yes; the renderer owns GPU page residency
  and uses `IoSource::AssetRange` with `IoDestination::Gpu`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| IO-D1 | Own scheduler on dedicated IO threads, decode on kernel jobs | Deadlines and priorities need one owner; decoding must share the job pool | Generic async runtime (no deadline model, competes with kernel) |
| IO-D2 | Five priority levels, EDF within level, promotion and aging | Simple to reason about; provable non-starvation | Single priority queue (critical requests starve under prefetch); pure EDF (no notion of importance) |
| IO-D3 | 64 KiB compressed blocks, 4 KiB aligned | Random access and parallel decode; direct IO compatible; matches GPU decompression granularity | Whole-asset compression (no partial reads); 4 KiB blocks (poor ratio) |
| IO-D4 | Coarse-level-first, cell-ordered package layout | One sequential read yields a usable low-detail cell; fewer seeks | Type-ordered packages (scattered reads per cell) |
| IO-D5 | Partial residency levels as a first-class concept | Degrade gracefully under pressure instead of evicting whole assets | All-or-nothing residency |
| IO-D6 | `GpuUploadSink` trait defined here, implemented by RHI | Keeps L1 independent of L2 while enabling disk-to-GPU paths | IO depending on RHI (layer violation) |
| IO-D7 | Mount stack with integer priorities | Patches and DLC override without rewriting base packages | Rebuilding packages per patch |
| IO-D8 | Blocking waits only inside `LoadingScope` | Makes hitches impossible by construction outside explicit loading | Convention only |
