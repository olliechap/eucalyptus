# Two CI rows for GAME-60: ruling (2026-12-28)

Decision Maker (delegated by the project owner). Read: `34fbd14c` on `saves-batch`. Nothing was built or run.
`engine/ci` is a protected path owned by the qa-lead. This approves the two edits below and nothing else there, as
earlier delegated rulings did (`reviews/phys74-ruling.md`). The pull request must list both files as protected edits.

**Ruling: both edits are approved, the first with a sharper reason, the second with a comment. One change goes with the
first: the plugin contract in `euc_script` must allow for this thread. A gap in the nightly bench run is recorded.**

## 1. `Captured.storage` in `engine/ci/code-pins/allow.ron`: approved as `world-owned`

After the `save.rs` rows, before `scenario.rs`, on one line:

```ron
(file: "crates/gameplay/euc_gameplay/src/save_writer.rs", item: "Captured.storage", class: "world-owned",
 reason: "a waiting save's share of `Saves.storage`; dropping `Saves` with the world finishes its saves and joins the writer thread"),
```

**The class.** `world-owned` means that replacing the world drops the value before the library is unmapped. That holds.
The others do not fit:
- `drained-at-sync` is for work queued outside the world, drained by the swap itself. Here the world's drop does it.
- `pinned` would be wrong as well as needless. The host looks at pins before it replaces the world, so a waiting save
  would refuse a swap that is safe.
- `call-only` excludes a thread that outlives the call.

**The unload path.** The host never unmaps a library while the world it registered into lives on. `swap_to`,
`unload_plugin` and the failed first load in `install` all do `*world = self.fresh_world()` before
`unload_checked`. Where `swap_to` unloads the new library earlier, that library has registered nothing yet.
Resources are not carried over. So `Saves.storage` and the writer's shares go in the same drop, and it returns only
when the thread has ended. A row for one is as good as a row for the other.

**The cases asked about.**

| Case | What happens |
|---|---|
| The world is dropped with saves waiting | `SaveWriter::drop` sets the shutdown, the thread empties the queue, `join` |
| The storage panics in `write` | Caught, with its share of the storage inside the catch; the thread goes on |
| The storage panics in `Drop` | Caught as well, since GAME-66's commit moved it in |
| An inline save, or no thread | The share is dropped before `submit` returns |
| `Saves` replaced or removed, the world living on | The same drop, and the same join |
| Outcomes left behind | `SaveError` holds text and numbers only, none of it borrowed from the library |

A game that clones `Saves.storage` and keeps it outside the world breaks the contract. That was so before.
A swap now waits for up to four saves. That is right: they are the player's.

**The change that goes with it: `engine/crates/gameplay/euc_script/src/plugin.rs`,** comments only, not protected. A
plugin links its own copy of the engine crates. If it installs `GameplayPlugin` itself, `euc-saves` runs code from the
plugin's image, and it outlives `unregister`. It is safe, because the world's drop joins it before the unmap. But the
`GamePlugin` docs say "Start no thread that outlives `unregister`", and the `SAFETY` comment in `LoadedPlugin::unload`
rests on it. Bring both in line with what is true:

- In the docs: "Start no thread that outlives `unregister`, unless something in the world joins it when dropped, as
  `Saves` does with its writer: the library is unmapped after both."
- In the `SAFETY` comment: a plugin starts no thread that outlives `unregister` and the drop of the world.

No fixture test is needed for this row. SCRIPT-32b, still `todo`, is to add the test that a world resource's `Drop`
runs while the library is mapped, "covering the `world-owned` rows".

## 2. `bench_save` in `engine/ci/pre-merge.ron`: approved

The step "test gameplay world saves" gets `"--test", "bench_save"` after `"--test", "save_cells"`. `check-feature-tests`
accepts several `--test` flags in one step. The comment above it becomes:

```ron
// The same, tested: cell deltas saved and loaded with a streamed world (GAME-45), and the scene
// that the save bench measures (GAME-60); the bench itself is ignored here.
// Approved: reviews/ci-rows-ruling.md, Decision Maker (delegated, 2026-12-28)
```

What it runs is `the_scene_is_saved_whole`, with 10 stored cells. `bench_save_snapshot` is `#[ignore]`d, so it does not
run at all in this step. Say it so in the pull request, and not that the bench runs in debug without a gate.

## Found while reading: the nightly run never measures this bench

`gate.perf` runs `cargo test --release` over the workspace with no features. No crate in the workspace turns on
`euc_gameplay`'s `world`, so Cargo skips `bench_save` there without a word. It is the only bench in a `tests/` file
behind `required-features`. The row in `verify/baselines` would stay without samples, and GAME-60's and GAME-83's
`Person check:` would wait for a figure that no run makes.

This does not hold up the batch, and no edit to `verify/gates` is approved here. For now:

- GAME-60's **Still open** gets a bullet: "The nightly `gate.perf` does not run `bench_save_snapshot`, because it turns
  no feature on. Until GAME-83, run it by hand on the reference runner."
- The header of `tests/bench_save.rs` says that the perf gate judges its samples. Add "when it is run by hand".
- GAME-83 gets a step: a perf gate of its own for `-p euc_gameplay --features world --test bench_save`, or a way to
  run the bench without the feature. The edit to `verify/gates/engine.ron` goes to the qa-lead with it.

GAME-83 also adds `ReadCells.rest`, a boxed closure, which `check-code-pins` will ask about, and perhaps more. A
closure that waits in the writer is `world-owned` for the reasons above. Those rows need a ruling of their own then.
