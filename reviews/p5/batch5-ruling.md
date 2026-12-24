# Phase 5 batch 5 ruling (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6`. Read at `db27475d0`, from the five diffs. Nothing was built, so timings
are the builders'.

**Fix now:** the two WPART-49 fixes in point 4. Everything else can wait.

1. **WPART-40 fix (`c236983e7`): accept.** It meets batch 4 point 4. "Near" is now the larger of 40 m
   and the furthest look-ahead sample with its spread, so a way out in reach keeps the exterior. The
   launch test leaves at 300 km/h on a 0.6 s disk with no pop-in or missed deadline. The spec states
   the rule. Raising the test helper's top speed from 80 to 90 m/s weakens nothing: 80 would have
   clamped 300 km/h.
2. **MCP-44 (`6d4622082`): accept.** It meets batch 4 point 6. Every equality assertion, the default
   budget and the budget-of-0 test stay, and steps now fail if cut short. The cause is still the
   likely one, not proven.
3. **ADB-17 (`229594e40`): accept all four choices.**
   - `set_tags` replaces the tags because the caller named them; other fields stay.
   - Refusing a changed id is right, since the change was meant for another asset. Taking the new
     asset in is what a refresh does.
   - Refusing to delete an unparsed `.meta` protects a file nobody has read.
   - One comparison at the start is enough for ordinary commits.

   Three gaps can wait for ADB-18. A misspelled field parses, is ignored, and is lost at the next
   write. A large commit can write for seconds after its comparison. `HotReload::poll` empties the
   reimport list before cooking, so an error drops the rest until the next cook.
4. **WPART-49 (`51f1f0be5`): accept with two fixes.** The 1 s margin, the wait for pinned proxies, not
   waiting for a failed read, and no new look-ahead at Hard are right. The changed tests are stricter:
   a late let-go is now a miss, as ruled, and the blind drive must break three limits, not two. The
   6.3% is approved: the bench has no baseline row, and it holds two places' proxies during a teleport.

   **Person check, extra reads and memory: acceptable.** By the default radii a place has about 500
   proxies at each of three levels. A pin reads what arrival would read anyway, and holds both places
   only while pinned. Look-ahead adds roughly 4% at 300 km/h. No statistic counts proxy bytes, so this
   holds only while `world.hlod_atlas_px` ships 0: at 512 px, an atlas adds about 1 MB a proxy.
   WPART-50 measures it before WPART-42 turns atlases on.

   **Fix now, both in `euc_world`, each with a test:**
   - `HlodRuntime::load_and_drop` (`hlod_runtime.rs`): a proxy read that never returns has no time
     limit, and `is_region_ready` now waits for it, so a fade might never lift. Time it out after
     `StreamConfig::request_timeout_ticks`, as cells do, and treat it as a failed read.
   - `WorldPartition::update_with_sources` (`partition.rs`): the `resident` test given to
     `plan_over_proxies` must also require the proxy to be in range. Proxies read ahead are resident
     but not shown, so a cell could drop to nothing. Default radii prevent it; a large `radius_scale`
     does not.
5. **ECS-41 (`db27475d0`): accept.** There is no new `unsafe`, and 400 seeds compare it with single
   inserts. All three choices stand. The 6 ms limit stays, for the reference machine; the row is still
   past it on the container, and the PR says so. File the batched spawn: the budget row and world
   partition's spec both expect one. The reference run stays a person check.
6. **Follow-ups** are below. Their ids are free in `docs/game-engine/build`.
7. **Shipping: confirmed, one PR** with batches 3 and 4: sixteen WPs, over the cap again. Two of the
   five commits finish batch 4, and ADB-17 and WPART-49 build on its code. ECS-41 is last and only its
   tests and bench call it, so it reverts cleanly. Batch 4 point 7 otherwise stands: push after 1142
   merges and 1143 is retargeted, with both fixes in. **Building stops** until the queue drains, except
   for these fixes and gate fixes.

## Filed

- **WPART-50 Proxy reads with a due tick and a byte count** (P5, S, WPART-49). Look-ahead proxy reads
  carry the tick they are needed by. `StreamingStats` reports proxy bytes resident and in flight, and
  the teleport case records its peak against the resident payload row. A cinematic waiting without a
  pin gets its proxies too. WPART-42 depends on it.
- **ADB-18 Sidecar commits closed to late and unknown edits** (P5, S, ADB-17). Refuse unknown fields by
  name. Write a commit's temporary files first, compare every `.meta` again, then rename.
  `HotReload::poll` keeps the reimports it did not finish. The spec says that comments are not kept.
- **ECS-46 Batched spawn** (P4, M, ECS-41). `spawn_batch` takes many bundles of one type in one
  command, plans once and reserves its columns once. The world matches `spawn_bundle` for each. No new
  `unsafe` without a ruling. Report `bench_spawn_batch` both ways.

All WPs stay at `review`. Other person checks stand.
