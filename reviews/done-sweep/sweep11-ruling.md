# Delegated review by the Decision Maker, 2026-12-23: eleven work packages at `review`

| WP | Ruling | Mark `done` now | Carried or remaining checks |
|---|---|---|---|
| ADB-07 | **APPROVE** the six budget rows as provisional; samples are carried | **Yes** | VER-20: samples for the six rows; keep or restate the 5M resolve row (ADB-14) |
| MEM-07 | **APPROVE** the protected-area sign-off (tested on Linux; the Windows code read only) | **Yes** | VER-23: `cargo test -p euc_memory` on Windows. VER-20: `bench_arena` |
| WPART-16 | **APPROVE** MHLD v3 and MHAT v1 | **Yes** | VER-20: cook time. VER-23: resident bytes |
| WPART-15 | **APPROVE** the MWMF v2 tables; **HOLD** the WP | **No**: D9 needs WPART-39 at review or done, and it is `todo` | The activate-span run, with WPART-39 |
| TERR-10 | **APPROVE WITH CONDITION**: the append-only type table rule is written down and a WP is filed | **Yes, only in a change that meets the condition** | VER-20: interaction field cost. VER-23: the look |
| UI-12 | **HOLD**: the role choices are sound, but text nodes reach screen readers without a name | **No**: a defect inside the WP | NVDA and VoiceOver trials, after the fix |
| UI-20 | **APPROVE** the `*` bytes and the 4.3% cost | **Yes** | None new (UI-27 owns the generator's limit) |
| VER-39 | **APPROVE** the mechanism and eight of nine reasons; **REFUSE** the ninth | **No**, until that marker is replaced by a test | None on hardware |
| POST-33 | **APPROVE** the study tooling | **Yes** | None. POST-29 stays blocked on a person |
| INPUT-11 | **APPROVE** both defaults | **Yes** | VER-23: the pad and keyboard trial |
| IO-24 | **APPROVE**: its blockers are cleared and the route review passes | **Yes** | None on hardware |

Seven can be marked now (ADB-07, MEM-07, WPART-16, UI-20, POST-33, INPUT-11, IO-24), TERR-10 with its
condition in the same change, and three stay at `review` (WPART-15, UI-12, VER-39).

**Reviewer.** Model `claude-opus-5-6` (Opus 5.6). The delegation names Opus 5.5, which this session
could not select. If the model named in the delegation is a condition and not a description, these
rulings need confirming by that model or a person.

**Read at** `5def4525e`. No tracked file was changed. No hardware or hands-on check was done: nothing
here ran on Windows, macOS, a real GPU, a pad or a screen reader.

## May these be delegated?

Yes, all eleven.

- `agents/protected-areas.ron` gives `engine/crates/core/euc_memory` to the architect and
  `verify/baselines`, `verify/gates` and `goldens` to qa-lead. `agents/people.ron` has no holders.
  Only MEM-07 touches one of these paths for approval, and `reviews/mem07-ruling.md` says a delegated
  reviewer can sign it.
- The module "Human review required" lists cover formats, integrity checks, the role mapping and gate
  definitions. None of those I read says a delegated review does not meet it. WPART-15 and WPART-16
  say "delegated to review", POST-33 says a delegated review may approve it, and
  `reviews/io24-ruling.md` says a person or the delegated review marks it.
- The one text I know that bars delegation is MEM-25's (the mimalloc fork). It is not in this list.
- Precedent for marking and carrying: `reviews/done-sweep/sweep9-ruling.md`, `sweep10.md` and
  `opencode-ruling.md` (PLAT-25's real-pad check went to VER-23).

## Gate evidence

| PRs | What was gated | What it shows |
|---|---|---|
| #1134 | `021faa3c7`, tree `9a441d74` | `ci ok` with Miri and cargo-deny; `browser smoke package` ran, no browser step skipped |
| #1135 | `b559b4f2d`, tree `0462166a` | `ci ok`, with cargo-vet |
| #1136 to #1141, #1144, #1145 | only the batch head `73a1cd775`, tree `7a5468ad` | "All 73 steps passed and none was skipped", with cargo-deny, Miri and cargo-vet |

Limits of the batch evidence:

- The merges in the batch were not gated one by one, and the comment says so.
- It used a split-test copy of the pipeline with the same 1,877 cargo units, resumed three times at one
  commit, on a 4-core software-rendering container.
- This checkout (`5def4525e`, tree `1f83f0563`) is a middle commit and was not gated itself. The later
  main `b7a0eda19` has the gated tree `7a5468ad`. The two differ by #1141 and #1144, which touch
  none of these WPs' own code.

**Cite as base: main `b7a0eda19`, gated as `73a1cd775` (tree `7a5468ad`).**

The gate says nothing about Windows, macOS, a real GPU or a budget. The comments are the only record I
have of these runs; I did not repeat the full gate. Every dependency of the eleven is `done`. WPART-39
is not a listed dependency, but D9 names it.

My own runs, all passing at `5def4525e`: the tests of `euc_memory`, `euc_world`, `euc_world_cook`,
`euc_geometry_build`, `euc_input` and `euc_verify_harness`; and selected tests of `euc_terrain`,
`euc_terrain_cook`, `euc_ui_core`, `euc_ui`, `euc_io` (lib, `ranged`, `signing`), `euc_client`
(content), `euc_post` (study) and `xtask` (mutants). Not run: Miri, the wasm tests, a browser smoke.

## Rulings

### ADB-07: approve, mark done

- (a) The six rows (`asset-database.md:619-622`, `628-629`) stand as provisional. Their baseline
  entries have `samples: []`, which is honest. `reviews/adb07-ruling.md` already approves them on
  those terms and sends the samples to VER-20, so samples are not needed before `done`.
- The `bench_mreg_resolve_5m` row stays at 100/300 ns with its miss on record. Restating a limit to
  fit a container's number is what the row exists to prevent. ADB-14 owns the fix.
- Evidence: `euc_asset_db/src/graph.rs:1-520` (`set_edges`, `apply_pending`, `components`); two release
  bench runs on a shared container:

| Bench | Run 1 | Run 2 | Target / limit |
|---|---|---|---|
| `bench_cycles_edit_5m` | 0.0120 ms | 0.0073 ms | 0.5 / 2 ms |
| `bench_cycles_batch_1k_5m` | 19.0 ms | 11.8 ms | 50 / 200 ms |
| `bench_reverse_deps` | 0.089 ms | 0.087 ms | 5 / 20 ms |
| `bench_cell_closure` | 49.5 ms | 29.1 ms | 15 / 50 ms |
| `bench_mreg_open_5m` | 257.9 ms | 210.0 ms | 250 ms / 1 s |
| `bench_mreg_resolve_5m` | 927 ns | 567 ns | 100 / 300 ns, **miss** |

- The runs differ by up to 1.7 times, so they cannot set a limit. `bench_cell_closure` missed its
  target in both and came within 1% of its hard limit in one: watch it on the reference machine.
- (c) VER-20 has no ADB-07 line yet. The marking change adds it (text below).
- (d) No new defect.

### MEM-07: approve, mark done

- (a) Signed off as the code stands now, after MEM-24. Read: `virtual.rs:1-720` and tests `860-1127`,
  `arena.rs:1-560`, all of `segments.rs`.
  - `decommit_to` keeps the larger of the bytes asked for and the bytes in use, rounded up to a page.
    It releases the budget charge only after the OS call succeeds, and gives back nothing on a refusal
    or for a whole-block range.
  - `Arena`'s fast path uses `Cell`s only, with no lock or atomic. Every unsafe block I read has a
    SAFETY comment and I found none unsound.
  - MEM-24 added only `reserve_address_space` to `virtual.rs`; `reviews/mem24-ruling.md` signs that
    off for Linux only.
- **Limit of this sign-off:** the Windows path (`MEM_DECOMMIT`) was read and has never been run.
- (c) The Windows run (VER-23) and the reference bench (VER-20). `bench_frame_alloc` here was 3.77 ns
  (`FrameArena`) and 4.19 ns (`Arena`) against a 2 ns target and 4 ns limit (`memory.md:563`), so one
  is over the limit on this container. Acceptance does not rest on it, but it must not be lost.
- (d) Follow-up: `REQUIRED` in `xtask/src/wasm_test.rs:33` does not name
  `a_whole_block_range_decommits_nothing` (`virtual.rs:991`), so the browser build could drop that
  test unnoticed. Note: on some kernels `mmap(MAP_FIXED)` could in theory fail after unmapping; the
  code would then count a hole as committed. Not seen, not a blocker.

### WPART-16: approve, mark done

- (a) MHLD v3 (96-byte header: atlas id at 72, emissive scale at 88, side at 92, zero bytes at 94) and
  MHAT v1 (28-byte header) are approved. Read: `euc_world/src/hlod.rs`, `hlod_runtime.rs:575-625`,
  `euc_world_cook/src/hlod_atlas.rs:225-250`, `hlod_cache.rs:575-625`.
- Readers check magic, version, reserved bytes, exact length in 64 bits, side (a power of two, 64 to
  4096) and flags against lengths, with truncation and 20,000-case tests. A proxy becomes resident
  only when its atlas id and side match its descriptor.
- (c) Cook time and resident bytes (D7). No line for them exists in `verification.md` yet.
- (d) Notes for WPART-42: a v2 descriptor under 96 bytes is refused as "shorter than its header", not
  as another version; nothing at runtime checks that a non-zero emissive scale has an emissive texture.

### WPART-15: format approved, stays at `review`

- (a) MWMF v2 (72-byte header, 80-byte interiors, 72-byte portals) is approved. Read:
  `euc_world/src/manifest.rs`, `portal.rs:1-330`, `euc_world_cook/src/manifest.rs:184-375`. Field
  offsets match the document. The reader names another version before it measures the header, and
  checks order, ranges, padding, host cells, portal ends, unit normals and positive extents.
- (b) **Not done.** `reviews/wpart15-ruling.md:72-74` (D9) says it is marked done only with WPART-39 at
  review or done. WPART-39 is `todo`. The format need not be reviewed again unless its bytes change.
- (c) WPART-39's `interior_hop` gate and city, then the activate span on the reference machine.
- (d) Note: the reader accepts -0.0 where the document promises one encoding. The writer normalises it.
  Refuse it in the reader when WPART-39 touches the file.

### TERR-10: approve with a condition

- (a) The key's position bits and the derived guid are approved. The key is
  `FoliageKey { type_index, x_bits, z_bits }` (`foliage_removal.rs:41-52`). The guid derives from the
  cell, and `derive`'s outputs are pinned (`euc_ecs/tests/guid.rs:500-505`).
- **Real gap: `type_index` is a position in the world's foliage type table**
  (`euc_terrain/src/foliage.rs:18-19`, `foliage_type.rs:22`), and the scatter hash uses it too
  (`euc_terrain_cook/src/foliage.rs:408`).
  - Inserting, removing or reordering a type in a later release changes the keys of every renumbered
    type. Saved removals then match nothing and felled trees come back. By reading, it should not
    remove a wrong tree.
  - I found no append-only rule in the crates, the module spec or the guide.
- **Condition, in the same change that marks it done:**
  1. The module spec and the `FoliageType` and `FoliageKey` docs say that a shipped world's foliage
     type table is append-only, and what happens to saves otherwise.
  2. The follow-up below is filed.
- (b) `done` only in a change that has both. Otherwise it stays at `review`.
- (c) The interaction field's GPU cost (VER-20); the look at trails, the 80 degree lay and meshes
  (VER-23). The re-cook of ground-cover pipelines is a release note for games, not a hardware check:
  put it in the game guide, which I found does not mention it.
- (d) Follow-up **TERR: a stable foliage type key in saves** (P4m, S, depends on TERR-10): key removals
  by a stable type id, or have the cook refuse a type table that renumbers a shipped one. Also pin a
  literal guid, since `a_cells_guid_is_derived_and_fixed` recomputes the value it checks. Do it before
  a game ships saves; afterwards it is a migration.

### UI-12: hold, stays at `review`

- (a) The twelve role choices match the spec table (`ui-runtime.md:251-266`) and are reasonable.
  **The mapping as built is refused because of one defect.**
- **Defect.** `euc_platform/src/a11y.rs:196` maps text to AccessKit's `Role::Label`, and `:211` puts the
  text in `set_label`. AccessKit takes the name of a `Role::Label` node from its **value**
  (`accesskit_consumer` 0.39.3 `src/node.rs:756`).
  - On Windows (`accesskit_windows` 0.35.3 `src/node.rs:404`, `adapter.rs:256`, `:315`), text, prompts,
    toasts and subtitles have no name, and toast and subtitle announcements are never raised.
  - On macOS, plain text is still exposed, but those announcements are silent (`event.rs:237`, `:301`).
  - A probe against the consumer library printed `Button ... reads Some("Play")` and
    `Label: data label Some("Saved"), name an adapter reads None`.
  - `tests/a11y.rs:54` builds a toast but does not check that it has a name.
  - This is from the adapters' source and the probe, not from a screen reader.
- **Fix, inside UI-12:** for text nodes, set the AccessKit value to the label; add a test through
  `accesskit_consumer` that a text node and a live toast have their name. If that needs a new
  dev-dependency, it is AccessKit's own crate, and the ruling in `reviews/ui12-ruling.md` applies.
- (c) After the fix, and only then: NVDA on Windows 10 or 11 and VoiceOver on macOS, as the WP's own two
  lines describe, adding "a toast and a subtitle are announced". Once the fix is gated, those trials
  may be carried to VER-23 and the WP marked done by another delegated review.
- (d) Notes: `Pane` maps to an unknown role on macOS; `List` has no item children (UI-30).

### UI-20: approve, mark done

- (a) `STAR_FIELD = 0x3e61_74e9_8df2_5dc9` is approved. The other 93 glyphs keep their hashes
  (`latin_field_bytes_are_pinned` passes).
- Read: `field.rs:1454` (`generate_with`), `:1646-2060` (the pass). It changes a texel only when that
  lowers the deepest wrong point, so a field without the fault is untouched. It uses basic arithmetic
  and `sqrt` in `f64`, and ties go to the first tried, so it is deterministic.
- My run gave `*` a worst error of 0.306, 0.320, 0.518 and 0.504 at 24, 48, 96 and 200 px, under the
  0.65 bound, matching the WP. It was 1.0 at 200 px before.
- The cost, 1,979,333 to 2,064,728 instructions a glyph (+4.3%), is the WP's own figure; I did not
  rerun `xtask instr`. It is accepted: it mends a visible hole. The generator was already over its
  150 µs limit, and UI-27 (`todo`) owns that.
- (c) None new. (d) None new: the holes it leaves, in quads on the outline and in very thin spokes, are
  recorded in the WP. UI-27 should take them in.

### VER-39: mechanism approved, one marker refused, stays at `review`

- (a) **Mechanism: approve.** `xtask/src/mutants.rs:1006-1085`. A marker covers one line, needs a reason,
  is not honoured in a doc comment or string, and every skip is printed. Its test passes.
- **Markers.** All nine came in with #870 (`0e7db41e7`). None has been added since. Paths are under
  `engine/crates/ai-tooling/`.

| Marker | Reason holds? |
|---|---|
| `euc_verify/src/hidden.rs:49`, `euc_verify_harness/src/hidden.rs:581` | Yes: the body is `Self::default()` |
| `fuzz.rs:680` `unwrap_or(false)` | Yes |
| `fuzz.rs:766` `notify_one` | Yes: the watchdog never sleeps past the hang time |
| `fuzz.rs:800` `drop(state)` | Yes: the process exits next |
| `fuzz.rs:823` `hang - spent` | Yes, but only while the `notify_one` at 766 stays |
| `fuzz.rs:971` `drop(watchdog)` | Yes |
| `scratch.rs:84` `self.keep = true` | Yes: the path has been moved out |
| **`fuzz.rs:1033` `hidden.add(&variant)`** | **No** |

- **Why the ninth fails.** Its reason is that no failure text holds variant bytes "today". But the text
  includes the target's name, which a test chooses. I ran a hidden variant whose bytes equal its
  target's name, on a copy of the harness with and without that line, through the public API:
  `kind = withheld` with it, `kind = panic` without it. So a test can kill this mutant and it is not
  equivalent. The line feeds the guard that keeps hidden variants out of logs, which this WP exists to
  protect, and mutation testing is a gate (`verify/gates/engine.ron:226-236`).
- No leak was found in the harness: the guard is fed and works. The fault is in the marker.
- (b) Not done. The WP's Goal is that every mutant is killed or truly equivalent. **To clear it:** delete
  the marker, add that test, and run `cargo test -p euc_verify_harness` and the gate. This is small,
  and with it in, this ruling allows `done` without another review of the other eight.
- (c) None. (d) No separate WP.

### POST-33: approve, mark done

- (a) Approved for the renderer owner, as tooling only. Read: all of `euc_post/src/study.rs`, the
  example, and the packet's "Running POST-29" section.
  - Images go through `ColorFilter::apply`, the reference POST-28 holds the GPU to. Strength 0 is the
    identity.
  - I ran the example twice: 233 files (229 PNGs), byte for byte the same. The deutan clip 5 sheet
    shows the four rows as described.
  - The results table is blank, participants are codes, and no verdict is drafted.
- (b) `done`. **This does not unblock POST-29** or approve any correction, default or claim.
- (c) None for this WP. POST-29 needs a person to run the study.
- (d) Notes for whoever runs it: the first colour is always on the left; each participant type sees each
  pair once a condition, so 8 "different" trials a condition, which is few (repeat with other seeds);
  file names carry the answer, so do not show them.

### INPUT-11: approve, mark done

- (a) `input.access.hold_assist` = `off` and `input.access.repeat_press_secs` = 0.5 s (0.2 to 2.0) are
  approved (`input.settings.ron:537-566`). `off` changes nothing for a player who has not chosen an
  assist. Half a second is a moderate starting window, and a player who needs longer has the range
  or toggle. The code's defaults match (`access.rs:31`, `:88-97`) and out-of-range values are ignored.
- Read: all of `access.rs` outside its tests, and `map.rs:515-790`. With no assist the triggers see the
  physical edges as before; no assist adds a press; nothing changes on the wire, so the module's
  wire-format review is not triggered. All `euc_input` tests pass.
- (c) The pad and keyboard trial goes to VER-23. If it finds 0.5 s wrong, the default changes there.
- (d) Small wording fix: the row's help and `docs/guide/input.md:37` say the hold lasts that long after
  each **press**. The code and the ruling count from each **release** (`access.rs:23-24`).

### IO-24: approve, mark done

- (a) Every reason it was held is cleared. IO-22, IO-23 and IO-25 are `done`. The smoke failure was a
  fault in the smoke's own check, fixed in #1130 (it fails on `976cf7bba` and passes with the fix on
  WebGL2 and WebGPU). `browser smoke package` has since passed inside the gates of #1133 and #1134.
- **Adversarial review its ruling asks for.** Routes from the page to a mounted package, all from
  `with_content` (`euc_client/src/web.rs:389`):

| Route | Where the pin is checked | Result |
|---|---|---|
| Range requests | `PackageReader::from_ranged` (`package.rs:1189-1190`), from tables held, before it returns | Nothing past the tables is fetched; a test asserts zero fetches |
| Server answers 200, or gives no length | `fetch_range` gives `None`; whole fetch, then `pinned_memory` (`content.rs:146-158`) | Checked on the same bytes that are mounted |
| Package without range chunks | The same whole-fetch route | Same |
| Each variant, and the fallback URL | The pin is looked up for the URL chosen (`web.rs:404-406`) | A URL the page does not pin stops loading |
| Package without a block hash table | `digest()` refuses it (`package.rs:1404`) | Stops loading |
| Malformed digests meta | `parse_content_digests` | Stops loading |
| Another build's chunks later on | Length check on each answer; every block checked against pinned hashes | The read fails, not played |

- No route falls back to another URL or to an unpinned mount after a pinned failure.
- Accepted by design in `reviews/io24-ruling.md`: a page without the meta loads unpinned with a warning,
  and whoever controls the page controls the pin. Out of scope: content a game hands to the client
  itself does not pass through this check.
- (c) None needed. The smoke covers Chromium only, on a software renderer; Firefox and Safari have not
  been run. (d) No defect found.

## Lines for the marking change

Status line form, for each WP marked:

> **Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `<ruling file>` row `<WP>`:
> `<row text>`. Base: main `b7a0eda19`, gated as `73a1cd775` (tree `7a5468ad`). Every dependency is done.

Under **VER-20** (reference machine):

- Person check: ADB-07: record reference samples for `bench_cycles_edit_5m`, `bench_cycles_batch_1k_5m`,
  `bench_reverse_deps`, `bench_cell_closure`, `bench_mreg_resolve_5m` and `bench_mreg_open_5m`; then keep
  or restate the `bench_mreg_resolve_5m` row (100/300 ns), with ADB-14.
- Person check: MEM-07: run `bench_arena`; `bench_frame_alloc` against 2 ns, hard limit 4 ns, for
  `FrameArena` and the virtual `Arena`. Over 4 ns, file a WP.
- Person check: WPART-16: the cook time of the proxy atlases (ruling D7).
- Person check: TERR-10: time `foliage.interaction` with 64 stamps a frame, within the ground-cover
  budget, beside the TERR-09/TERR-19/TERR-22 line.

Under **VER-23** (display machine, operating systems, hands-on):

- Person check: MEM-07: `cargo test -p euc_memory` on Windows, for `MEM_DECOMMIT`; in MEM-06's run.
- Person check: WPART-16: resident bytes of the proxies and atlases in a real session (D7), with WPART-42.
- Person check: TERR-10: look at trails and flattened grass in a lit scene on real hardware: the 80
  degree lay, and how mesh plants respond.
- Person check: INPUT-11: toggle and repeated presses on a pad and a keyboard (aim, sprint, a 1 s hold),
  and whether `off` and 0.5 s are the right defaults.

UI-12's two trials are not carried yet. They stay in UI-12 until its fix lands.

## Follow-ups to file

1. **TERR** (next free number): a stable foliage type key in saves. Part of TERR-10's condition.
2. **MEM** (next free number, XS): name `a_whole_block_range_decommits_nothing` in `xtask wasm-test`'s
   `REQUIRED` list.
3. Text only, no WP: the INPUT-11 help and guide wording; the pipeline re-cook note in the game guide;
   the WPART-16 notes into WPART-42 and the -0.0 note into WPART-39.

The UI-12 and VER-39 defects are fixed inside those WPs, not filed separately.

## Applied in the marking change

All eight markings the table allows, TERR-10 with its condition (TERR-42 filed), and VER-39 with its
ninth marker replaced by a test, checked by removing the line and seeing the test fail. The MEM item
in follow-up 2 was one line, so it was done instead of filed. UI-12's text names are fixed and tested;
UI-12 stays at `review` for its trials.
