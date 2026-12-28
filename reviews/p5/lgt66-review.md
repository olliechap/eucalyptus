# LGT-66 review: the light bake reads what the world cook writes (2026-12-28)

Decision Maker (delegated by the project owner). Read at `37207d95` against `reviews/p5/lgt66-ruling.md`.
Reading only: nothing was built or run. The test results are the builder's.

**Ruling: accepted. No finding blocks LGT-66.** F1 matters only if the stack below it is merged without it.
F2 to F5 are small and can go in this pull request. The full merge check must still pass, and so must the
`test-no-default` and rustdoc runs that were under way. LGT-66 stays `review`.

## Findings

| # | Severity | Blocks | What |
|---|---|---|---|
| F1 | Medium | Only a merge of the lower stack without this commit | `catalogue.json` was stale since WPART-46 |
| F2 | Low | No | "A bake that fails changes nothing" is not true of a write that fails |
| F3 | Low | No | No test takes the two capture kinds through `--list` |
| F4 | Low | No | One comment still says that a world cook lists the baked payloads |
| F5 | Trivial | No | Four long lines |

**F1. The catalogue.** WPART-46 (`1983eaf3`) changed `light_bake`'s description and output schema and did not
export `catalogue.json` again; this commit's diff brings in its `interiors` output. So
`the_committed_catalogue_matches_the_server` should fail at every commit from `1983eaf3` to `37277d25`. The WPART-46
ruling and my review of it did not ask for that test. If the stack goes in as one merge, nothing is needed. If
WPART-46 or the CHAR packages go in first, export the catalogue again in that pull request.

**F2. A failed write.** `cook_light_bake`'s doc says that a bake that fails changes nothing in `world_dir`. That
holds until the listing starts. `MadePayloads::list` then writes files one by one, and a second bake reuses
their names. A write that fails halfway leaves new files under the old manifest's records, whose lengths may
differ. The order is right and running the command again repairs it, so no code changes. Say it: "A bake that
fails before it writes its payloads changes nothing in `world_dir`; one that fails while it writes them is repaired
by running it again". Add "or a `light bake --list`" to the Still open point about a cook that stops.

**F3. Captures.** A world made by commands has no captures, so `reflection_captures` and `reflection_capture` are
only counted as dropped, never written, listed or removed by `--list`. The code treats all four kinds
alike, through `PAYLOAD_KINDS`. Cheap cover: in the unit test in `command.rs`, let the manifest that was read list
one record of each kind for the baked cell, with its file. Then list one new payload, and check that `removed` is 4
and that the files `.mblc`, `.mblk`, `.mrci` and `.mrcp` are gone.

**F4.** `euc_lighting_bake/src/cell_payloads.rs` line 1: "what a world cook lists in its manifest". It is now
`light bake --list`.

**F5.** Wrap `command.rs` line 8, the usage text's lines 13 and 16 in `eucalyptus-cook-light.rs` (16 is prose),
and step 7 of LGT-22 in `lighting-gi.md` (line 6148). A usage line with every flag may stay long.

## The five points

1. **The reason in `surface_contract.ron`, edited by hand**: fine. It is the tool's hint word for word, and only
   that line changed. `surface_contract` passed with it.
2. **`rooms_leave_the_hlod_as_it_is`**: right. It compares the files the manifest lists as proxies, and the check
   that there are as many files as records keeps it strict.
3. **`--payloads` with `write_atomic`**: accepted. Same names and bytes, one function for both.
4. **The `#[path]` include**: accepted. `euc_world_render` already has `euc_lighting_bake` as a dev-dependency, so the
   affected-crates run sees a change to the file. A public test helper would be worse.
5. **The shelter record added by hand**: as ruled. It takes the steps the shelter command takes, and
   `euc_terrain_cook`'s own tests cover that command.

## Checked

- **Name**: `find_world` handles none, one, several, a named one and the old name as ruled. The world's id comes
  from the file name. `manifest.mwm` is left only in the refusal, its test and records.
- **Heights**: boxes of exterior objects, layers' included, at the object's own cell; rooms' bounds at the
  host; rounded outward. An infinite or NaN height ends as `BadHeight`. Bad room bounds are still reported as
  the interior's, because `finish` checks interiors before cells, and `assign` takes any value.
  `ManifestBuilder::finish` did not change.
- **Files**: meshes once each, every file atomic, the manifest last. The old manifest is read before the new
  one replaces it.
- **Listing**: only the baked cells' and rooms' records are replaced; the manifest is compared before anything
  is written; only files of records that this run took out are removed. A cell that held nothing else comes
  back with the same bytes.
- **Tests**: each one the ruling names is there, with its bounds and its control. The dropped-kinds test holds
  `euc_world_cook`'s four names to lighting's constants, in a cell and in a room.
- **Agent tool**: `list` defaults to false, is refused with `payloads`, keeps `asset.write`, and the outputs are
  optional.
- **Docs**: the package text, Built, Still open, LGT-68, WPART-46's points, both module specs, `progress.md` and
  `docs/agents.md`. No Open section was marked Decided. The ruling's copy is the same as mine.

## Protected edits (delegated approval, not the owner's)

- `engine/layers.ron`, `("euc_lighting_bake", "euc_world_cook")`: approved. As ruled, with its comment. A plain
  dependency of a tool-side crate, and no edge back.
- `verify/surface_contract.ron`: approved, one reason text.
- `catalogue.json`: generated. Its changes are `light_bake`'s only: this package's, and WPART-46's (F1).
