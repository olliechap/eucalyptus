# TERR-03 addendum: the activation row, and contact forms made at insert (2026-12-28)

Decision Maker (delegated by the project owner). Read: `09c35487` and the uncommitted work on it in the
`saves-batch` worktree. Nothing was built or run; the times are the coordinator's, on a 4-core container.
Amends `reviews/terr03-ruling.md`.

**Ruling: the forms-in-prepare change is accepted, as a WP of its own, PHYS-84, committed before TERR-03 on the
same branch. TERR-03 goes to `review` with the activation row recorded as not met. The row and `verify/baselines`
stay as they are. Two cheap savings go into PHYS-84; the rest is PHYS-85, which has to bring the tile under
0.3 ms. Dropping a layer's staged tile is right, with three changes. PHYS-83 for friction is confirmed.**

## Findings

- **The insert cost is a physics fault, not terrain's.** `insert_batch_here` made the contact kernel's form of
  each new shape on the tick thread. PHYS-06b requires that the tick thread does no work that grows with the
  batch, and `euc_world_physics` promises about 0.03 ms.
- **`bench_cell_insert` cannot see it.** It inserts one batch as a warm-up, then the same batch for every sample,
  so the world's registry already knows the shapes. Its good figures say nothing about a first insert.
- **Destructible batches still have the fault.** `insert_piece` calls `shapes().add` for every piece a batch goes
  in as, and the prototype puts only the whole compounds in `forms`. `cell_insert_destructible` hides it too.
- **A kept registry entry keeps its form.** `tidy` looks only when more than 64 shapes are known, or twice those
  last in use. So up to 64 dead forms can stay, more in a large world. That is bounded, and better than before.
- **The sweep correction is right.** `reviews/terr03-ruling.md` was wrong to include sweeps among the paths that
  number a field's triangle. Finding it from the witness point, only for a field with cell materials, is accepted.
- **0.3 ms is within reach, 0.15 ms is not known to be.** About 0.32 ms of the 0.73 goes on writing the field in
  its file form, batching and hashing the bytes, and reading them back. A path that never makes the bytes saves
  most of that. A larger hash block alone does not.

## 1. PHYS-84, forms made in prepare

A separate WP, because it fixes every static batch, needs tests that have nothing to do with terrain, and should
be findable if a contact changes. File it in `docs/game-engine/build/simulation/physics.md`.

### PHYS-84 A static batch brings its contact forms

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-06b | todo |

Provisional on PHYS-56 (P5, `review`), whose pieces it covers: `plan check` refuses a dependency in a later
milestone, so **Built** names it instead.

**Goal.** Putting a prepared batch into a world makes no contact form and hashes no shape on the tick thread,
whether or not the world has seen its shapes.

**Change.** As prototyped in `detect.rs`, `static_batch.rs` and `world/batches.rs`, and:
1. When a batch's cuts are made (`cuts()`, and so `destructible()` and `prepare_part_removal()`), the form of each
   piece goes into `forms` too. A cut in a world that took the batch in before that absorbs `forms` again first,
   since the world looks only in its own registry.
2. `PreparedStaticBatch::memory_bytes` counts the forms made in `build`.
3. `hash_words` uses 16 KB blocks. A height field's hash covers its hole bits, 32 to a word, instead of a word for
   each cell. The hash must cover everything `field_form` reads. It is never stored or sent, so its value may
   change.
4. `bench_cell_insert` and `cell_insert_destructible` insert a batch the world has not seen in each sample: its
   hull, its field and its parts differ from every other's. Preparing stays off the clock.

**Tests.** A count of forms made, under `test-faults`, beside `faults::tree_leaves_built`; and a fault switch that
leaves `forms` empty.
- `an_insert_makes_no_contact_form`: a fresh batch with a hull, a mesh, a field, a cooked compound and primitives;
  in a world without a grid, on a region corner so that it goes into four regions, and destructible. None is made
  by the insert, and some by prepare. Control: with the switch, the insert makes some.
- `forms_from_prepare_change_no_contact`: 30 bodies fall on that batch for 240 steps. The state hashes are equal
  at every step with the switch on and off.
- `a_shape_the_kernel_refuses_is_refused_by_the_insert`, with the same error as before, and the world is left as it
  was. If no shape passes prepare and is refused by the kernel, say so in **Built** instead.
- `shapes_of_batches_that_left_are_forgotten`: 1,000 different batches in and out while one stays. `known` and
  `by_content` hold at most 65 entries, the one that stayed still has its form, and a snapshot taken before the
  churn restores and steps to the same hash. Control: without `tidy` in `absorb` it holds more.
- `hash_words_is_the_hash_of_the_bytes`: for 0, 1, one block less one, one block, one block and one, and 10,000
  words.

**Done when.** `cargo test -p euc_physics -p euc_world_physics`; no physics golden or determinism hash moves;
`bench_cell_insert` in release, before and after, in **Built**. If it is over its 0.5 ms limit after, stop and
report. `cargo run -p xtask -- ci --affected --test-jobs 4`.

**Docs.** Module spec, PHYS-06b and PHYS-06c paragraphs: what the insert does now, and that the earlier bench
figures were for shapes the world knew. The 0.03 ms in `euc_world_physics/src/kind.rs`: replace it with the new
figure.

**Not in scope.** `attach_collider` makes its form on the spot, as before. A world with in-house detection off pays
for forms it does not use, on the worker: accepted.

PR 1206 touches the same file. Whoever lands second rebases, and runs these tests again.

## 2. The bench and TERR-03's status

**Do now:** only item 3 of PHYS-84. **Do not do now:** a way around the bytes. It adds to the physics API and
changes where a batch's handles come from, so it is not a last-minute change to TERR-03. File:

### PHYS-85 Prepare a height field without its file form

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PHYS-84, TERR-03 | todo |

**Scope.** `PreparedStaticBatch` gets a constructor for one height field given as checked data. It makes no `.mphys`
or `MPSB` bytes, and its handles come from one hash of the field's canonical values, its place, layer, material and
tag. The same hash can name the contact form, so the heights are hashed once. `euc_terrain` uses it. A batch read
from bytes keeps its handles. Tests: the same surface, materials, holes and contacts as the batch from bytes, the
same refusals, and equal handles on 1 and 4 threads. Settle first that no part of the engine needs the two paths'
handles to be equal.
**Done when** `bench_tile_activation` has a median under 0.3 ms in release. If it does not, bring the breakdown: a
person then decides about the row. Report the hero tile's time as well.

**The bench keeps one number under its name:** the whole cycle, prepared on the spot. It is what the row's text
covers, and what a browser build pays on its one thread. The bench also prints, without recording them, the tick
thread's time with 2 workers (the load, and activate to unload) and a hero tile's time. A second recorded number
would need a row and a baseline.

**Status.** `reviews/terr03-ruling.md`'s 0.3 ms line under Done when is replaced by this:
- TERR-03 may go to `review`. It may not be marked `done` until PHYS-85 meets the limit or a person accepts the
  miss.
- **Built** begins: "Built (review; the tile activation row is not met)". It gives the median on the spot, the
  tick thread's two figures with 2 workers, the hero tile, and the machine. It says that the reference runner has
  not measured it. It does not call the row met because the tick thread is quick.
- **Still open** has: "Person check: `bench_tile_activation` is over its 0.3 ms limit. PHYS-85 brings it down, or a
  person accepts it."
- The module spec's Implementation status and `progress.md` say the same in one sentence.
- TERR-03 depends on PHYS-84 as well.

That is acceptable to land, because the work is on a `Background` job and the tick thread pays about 0.03 ms. It is
not acceptable to call finished: a browser build pays all of it at once, and about 16 ms for a hero tile in the
first version. Say so in the docs of `with_colliders`.

## 3. A layer's staged tile

Dropping a tile that was given up before it went live is right, and so is charging the resident tile again. Before
this, a layer that had been switched off could still replace the ground at the next activation. Three changes in
`payload.rs`:

1. **`on_layer_activate` takes only its own layer's tile.** The default calls `on_activate`, which takes whatever is
   staged. Layer B can be ready and spawning its entities over several ticks when layer A loads a tile over B's.
   B's activation then takes A's tile while its job still runs: the old collider goes, the insert reports "not
   prepared yet", and the ground is gone. Do nothing when the staged tile is another layer's.
2. **`staged_ready` for a layer asks only about that layer's tile,** and is ready when the staged one is not its own.
   Otherwise A's failure fails B. For the whole cell (`None`) it asks as now.
3. **Start the collider last.** `on_loaded_staged` starts the job before the arena store and the charge, either of
   which can fail. On a live cell that leaves a batch without its tile, and the next activation could pair it with
   another tile. Call `ground.stage` after the tile is in `staged`, and `unstage` if it fails.

Tests, on the kind itself with 2 workers and one held (the pattern is `hold` in `euc_world_physics`' tests):
- `a_layer_given_up_before_it_goes_live_leaves_the_ground`: the base tile's height and collider stay, nothing is
  staged, and the heap charge is the base tile's.
- `one_layers_activation_does_not_take_anothers_tile`: the case in change 1. At every step a ray meets ground at
  the resident tile's height. Control: it fails with the default `on_layer_activate`.
- `a_tile_that_fails_to_load_leaves_no_batch`: no `PhysicsWorld`, on a live cell.

A layer's tile that did go live still stays until the cell goes, as TERR-02 recorded.

## 4. Ids

PHYS-83 for "Contacts read the triangle's material" is confirmed: read it for PHYS-81 everywhere in
`reviews/terr03-ruling.md`. PHYS-84 and PHYS-85 are the two above. I could not see PR 1206's ids in the local
refs, so check all three against it when filing.

## Tidy before the commit

- Delete `euc_terrain/tests/zz_scratch.rs` and `zz_split` in `bench_activation.rs`. The first line of that file's
  docs starts with a stray "x".
- Rewrap the long line in the module docs of `euc_terrain/src/lib.rs`.
- Test the sweep's fallback: a capsule that starts in contact with the field reports a cell it touches.
- The rest of TERR-03's ruled tests stand, the sphere drop first. If a test there needs a bound changed, ask.

## Must not

- Edit the row, `verify/baselines` or `engine/layers.ron`.
- Skip the checks of `CookedShapeRef::decode` for bytes that come from a file or the network.
- Leave the warm-up insert of the same batch in `bench_cell_insert`.
- Commit PHYS-84 and TERR-03 as one commit.
