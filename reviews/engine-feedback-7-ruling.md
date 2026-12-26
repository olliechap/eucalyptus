# Engine feedback 7 ruling: what entries 1 to 20 still asked for, and nine new crates

Decision Maker (delegated), Claude Opus 5.6, 2026-12-26. Not the owner's, and not an audit. **Nobody audited the
crates.** Made by reading the change `b5863bec7..7fc6077f4`, the work packages and parts of the crates' sources. This
ruling built and ran nothing, so it does not say that a test passes.

## 1. The packages

**Accept at `review`, once the fixes in section 2 are in:** ENV-45, PLAT-50, RHI-55, KERN-60 and AUD-28. None is
`done`. RHI-51 stays `todo` with its new text.

1. **ENV-45: accept the method, with one fault to fix (2.1).** The share scales colour and cover together, so in each of
   the three fog passes a pixel is the clear surface blended towards the fogged one, and the sky keeps all of its fog.
   Terrain, foliage, impostors and merged far meshes write no instance id, as the limits say. With no such material
   there is no extra pass or screen texture: the cost is one read of a single texel a pixel in each fog pass, and a
   short walk over the material list. That is free enough. No picture was looked at.
2. **PLAT-50: accept at `review`, person check open.** The new calls match the arguments the code gives them, details
   are bounded both ways, and each pointer outlives its call. The store flag 0 is accepted as unverified: I could not
   find its value in what I read of Valve's page either. It must stay in the module's list of unverified things, and
   the person check must see that the page opens and the cart is unchanged. On Steam an existing board keeping its own
   order is right. The fake library shares our reading of the pages, so its tests show that the code is consistent,
   not that Steam agrees.
3. **RHI-55: accept at `review`, never run on Windows.** One folder and a full path is the right rule: a library from a
   player's PATH must not run inside the game. `wgpu` 31.0.1 does drop Direct3D 12 when the named file fails to load,
   so the second start is needed. This is also the delegated architect approval for the `euc_rhi` protected area, for
   this change only. It does not cover what `dxcompiler.dll` itself loads, which follows Windows' own search order.
4. **KERN-60: accept, with one fix (2.2).**
5. **AUD-28: accept, with fixes 2.3 to 2.6.** Accepted as built: `symphonia` with SIMD off; keys with the decoder's
   version, and the host's maths for Vorbis and MP3; unchanged WAV keys; refusing instead of shortening; cutting the
   padding where its length is known; and 2^28 samples a file, which is 1 GiB decoded and more while it grows. **AIFF
   may stay out**: nobody asked for it, WAV and FLAC cover it, and the spec lists it as still to do.
6. **`sounds` off in `euc_client`: accept.** Its dependency there turns default features off, and only the cook and the
   engine's tools turn `sounds` on, so a shipped game links no `symphonia`. A game that turns it on takes on the MPL's
   duties, so the guide's "do not ship that build" stays.

## 2. Must fix before merge

1. **Water takes the fog of what is under it (ENV-45).** `water_gpu.rs` draws every water surface before the share pass
   and writes `gbuffer.depth` but not `gbuffer.ids`. Water in front of a material with `fog: 0` therefore stays clear of
   fog itself: a patch in the sea around a clear tower's foot. In `fog_share.rs`, a pixel that water covers takes all of
   the fog. One way: where the view has `WATER_DEPTH`, the share is 1 if that depth is above 0 and differs from
   `gbuffer.depth`. The test for above 0 matters, because the copy may cover only part of the picture. Add a GPU test:
   water over a `fog: 0` surface is fogged as it is over a `fog: 1` one.
2. **`Client::failed_adapters()` can list the adapter in use (KERN-60).** A device lost in its first 120 frames counts
   against its adapter, and a computer with only that one goes on with it. A game following `docs/games.md` would then
   tell the player that it moved to a slower adapter. Leave the adapter in use out of the list, compared as `Tries`
   compares them, and test it. The log line may stay.
3. **Banks and music sets load only `.wav` (AUD-28).** `load_samples` in `euc_client/src/audio.rs` asks for
   `<media>.wav`, while `docs/guide/audio.md` now says that a music set's sounds may be FLAC, Ogg or MP3. That is the use
   entry 18 is about. Take the first that exists of `.wav`, `.flac`, `.ogg` and `.mp3` (`Content::exists`), from a folder
   and from a package, and keep naming `.wav` when none does. Correct the comments on `load_bank` and `load_music`, and
   add a test.
4. **An MP3 with a large picture in its tag is refused (AUD-28).** The `id3v2` feature is off, so `symphonia` searches
   for the first frame byte by byte and gives up after 1 MiB: "not a sound this reads". Cover art is often larger, and a
   smaller one can hold bytes that look like a frame. In `sound_import.rs`, skip a leading ID3v2 tag by the length in its
   header before probing, checked against the file's end. Test with the MP3 fixture behind a tag of over 1 MiB, and with
   a tag that claims more than the file holds.
5. **Say what cannot be noticed (AUD-28).** "Never a shorter sound" is not true of every file. An MP3 without its
   encoder's length note that is cut short reads as a shorter sound, as does a FLAC that states neither its length nor
   its checksum. MP3 frames often have no checksum, so a damaged one may be heard instead of refused. Correct the module
   comment of `sound_import.rs`, `build/audio/audio-engine.md` (AUD-28) and `modules/assets/asset-pipeline.md`.
6. **The cache key's test looks at one crate of eight (AUD-28).** The decoders are crates of their own and can take a
   patch without `symphonia`, which would change samples under an old key. In
   `the_cache_key_names_the_decoder_in_the_lock_file`, compare the version of every `symphonia*` package in the lock.
7. **`LocalStore::declare_board` changes the order of a board it already has (PLAT-50)**, which the trait says a store
   does not do. A stand-in keeps no order in its files, so keep the behaviour and say so, on the trait's method and in
   `docs/guide/stores.md`: `LocalStore` takes the last order it was given, and Steam keeps the first.
8. **Record the nine crates** as section 3 says.

## 3. The crates

**Admitted: nine crate versions, all `safe-to-deploy`, each as an exemption with the note
`new: reviews/engine-feedback-7-ruling.md`.** They are normal dependencies of `euc_asset_pipeline`, which ships as the
cook, and none is reached only by tests. That games do not link them does not lower the criteria.

| Crate and version | Published | Licence | Criteria | What was looked at |
|---|---|---|---|---|
| `symphonia 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | registration of formats and decoders, and features, read; forbids `unsafe` |
| `symphonia-bundle-flac 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | reader read in part; scanned; forbids `unsafe` |
| `symphonia-bundle-mp3 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | reader read in part; scanned; forbids `unsafe` |
| `symphonia-codec-vorbis 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | scanned; forbids `unsafe` |
| `symphonia-common 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | scanned; no `unsafe` found, though it does not forbid it |
| `symphonia-core 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | format probe read; scanned; forbids `unsafe` |
| `symphonia-format-ogg 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | reader read in part; scanned; forbids `unsafe` |
| `symphonia-metadata 0.6.1` | 2026-08-13 | MPL-2.0 | `safe-to-deploy` | features read; scanned; forbids `unsafe` |
| `regex-lite 0.1.9` | 2026-02-03 | MIT OR Apache-2.0 | `safe-to-deploy` | scanned; forbids `unsafe`; used by `symphonia-metadata` for tag names |

**Checked for all nine:** the list against both lock files; licence fields; checksums, dates and that none is yanked,
from the local copy of the crates.io index; no build script and no proc macro; and RustSec's database of 24 December,
which has no entry for any of them. `scanned` means a text search for `unsafe`, starting processes, the network, files,
the environment and embedded files. The only match was `symphonia-core` letting a caller pass it an open file.

**Not done:** no crate was read in full, the packages were not compared with their repositories, and neither cargo-vet
nor cargo-deny was run.

**`engine/deny.toml` needs no change.** It allows both licences, lets only `euc_asset_pipeline` use `symphonia`, and
bans the AAC decoder. One addition is approved but not required, if cargo-deny passes with it: a `[[bans.features]]`
entry for `symphonia` with `allow = ["flac", "mp3", "ogg", "vorbis"]` and `exact = true`, since the SIMD features
would change cooked samples.

Record each with `cargo vet add-exemption <crate> <version> --criteria safe-to-deploy --notes "new: reviews/engine-feedback-7-ruling.md"`.
Any other new name or version needs its own record. This file stays while the store names it.

## 4. Optional

- **RHI-55:** when the file beside the game is dropped, say so. Today the log only names `D3DCompile`.
- **AUD-28:** refuse a `.flac` file that holds something else. The format is found from the bytes, so a renamed Ogg
  file would be keyed as if every host read it alike.
- **AUD-28:** let the `audio_*` tool's bank loader take the other formats too. It says `.wav` only, which is true.
- **ENV-45:** say that a clear object's reflection in water still takes the water's own fog.
- **PLAT-50:** wrap the long line in the module comment of `steam.rs`.

## 5. Still open

- PLAT-50 needs PLAT-46's person check against Steam. RHI-55 and KERN-60 need a Windows computer.
- Before merge, `xtask ci --affected --test-jobs 4` passes on the final tree, after `git fetch origin main`.
- Fixes made as section 2 describes need no new ruling. A different answer to 2.1 or 2.4 does.

## Addendum: the fixes

Decision Maker (delegated), Claude Opus 5.6, 2026-12-26. Made by reading `7fc6077f4..39704a7cc`. No build or test was
run, so this does not say that one passes.

**Accept. All eight fixes are in as section 2 describes, and no further change is required.**

1. **Water and fog (2.1).** The share is 1 where the depth copied before the water is above 0 and differs from the
   depth now. That copy is made once a view, before the sea and before the lakes and rivers, so it holds for all of
   them, and where only a part is copied, that part covers the water. `wgpu` lets a depth texture be read this way. The
   new GPU test covers a lake at the default quality, not the sea, a river or the `low` quality.
2. **`failed_adapters` (2.2).** The adapter in use is left out, compared by `Tries`' own key, with a test. The log's
   "using" line now follows the same list, so a computer with one adapter no longer logs it after a loss. That is fine.
3. **Banks and music sets (2.3).** The order is `.wav`, `.flac`, `.ogg`, `.mp3`, and a missing sound is still named as
   `.wav`. The test loads a music set from a folder and from a package. It needs `sounds` as a dev-dependency of
   `euc_client`; a shipped build does not take it, so point 6 of section 1 stands. The `AssetFormat` import in
   `content.rs` also mends builds without `mesh`, which used it without importing it. The first ruling missed that.
4. **Tags (2.4).** The length in the header is used, with the footer, and checked against the file's end. Both tests
   asked for are there.
5. **What cannot be noticed (2.5), the cache key's test (2.6) and `declare_board` (2.7)** are as asked.
6. **The crates (2.8).** The nine exemptions match section 3 in name, version, criteria and note.

**`engine/asset-allowlist.ron`: the entry for `tests/fixtures/sounds/two_tones.*` is approved.** It matches four files,
28 KB in all. I measured the WAV: 440 Hz on the left and 660 Hz on the right, 0.1 s, and nothing else. Decoded with
ffmpeg, the FLAC is the same samples and the Ogg and MP3 are close to them. Their tags name only the encoders. They are
test tones, not game content, and the tests need real files of each format. Its reason is true. A new file that the
pattern would match needs its own approval.

**Refusing a `.flac` file that does not start with `fLaC` after a tag: approved.** It is the option in section 4, and it
keeps the promise that a FLAC key is the same on every host. A file with two tags in a row is refused too, which is
acceptable: the error says that it is not a FLAC, and nothing is misread.

**Optional, needing no new ruling:** `after_id3` says `mp3:` in its error for a `.flac` or `.ogg` file too, so give it the
format's name; and wrap the long comment lines in `euc_client/src/audio.rs`, `stores.md` and `runtime-kernel.md`.

Section 5 still holds: the gate passes on the final tree before merge, and the person and Windows checks stay open.

## Second addendum: the web storage targets

Decision Maker (delegated, for the qa-lead), Claude Opus 5.6, 2026-12-26. Made by comparing the uncommitted
`engine/ci/web-storage-targets.ron` with the one at `92b8a169f`, the log of the `--update` run that wrote it, and the
source. Nothing was run. The two rulings the file's header names, `p4w-ver42-budget-ruling.md` and
`ver51-design-ruling.md`, are not in this repository, so the rules were taken from `web_storage.rs`, VER-42 and VER-51 in
`build/ai-tooling/verification.md`, and the terms in `p5/rendering-batch-signoffs.md` 3.

**Accept the file as written. No change to it is required.**

- **Entries:** all 90 are still there, in the same order, and two are added at the end. The log names the same two:
  `a_material_takes_its_share_of_every_kind_of_fog` for `env.fog_share`, and
  `a_materials_fog_reaches_the_scene_and_an_instance_overrides_it` for the four `materials.half_fog.gbuffer.*`. Each is
  the only entry that makes its pipelines. The second set is a test's own material, listed as other tests' materials are.
- **Pipelines, 633 to 638:** those five are new. Four others changed signature, one for one: `env.sky_fog`,
  `env.sky_atmosphere` and both `env.fog_apply`. Their layouts each gained the share texture in `92b8a169f`, which is no
  storage buffer. No other pipeline came, went or changed.
- **The rest:** `exempt`, `exempt_crates`, `features` and `profile_absent` are unchanged, and the share pass is not a
  new render feature. The header's commit and counts, and every entry's time, match the log. The log's 641 is higher
  because it also counts `test.*`.
- **Limits:** none of the 641 is over 8 storage buffers in a stage, and the allow-list is unchanged and empty. The run's
  tests took 307 s with the entries run twice, inside the 10 minutes.

**What this run does not show.** Its base was `b5863bec7`, so it looked for new pipelines in the last commit only, while
`origin/main` was at `a155c706e`, further back. It also skipped 430 tests reached only through changed helpers, as the
step's limit of 40 says; `--full` covers them at the next rendering done sweep. So the gate in section 5 must run its web
storage step with the default base, `origin/main`, on the final tree. If that asks for more entries, or `main` changes
this file, run `--update` again: a result that only adds entries, drops none and leaves the four lists and the allow-list
alone needs no new ruling.
