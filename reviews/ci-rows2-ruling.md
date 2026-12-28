# Two code-pin rows and a nightly gate for GAME-83: ruling (2026-12-28)

Decision Maker (delegated by the project owner). Read: `6a54f707` on `saves-next`. Nothing was built or run.
`engine/ci` and `verify/gates` are protected paths owned by the qa-lead. This approves the edits written out below and
nothing else there. The pull request must list all three files as protected edits.

**Ruling: both rows are approved as `world-owned`, with a sentence in the docs for a caller who captures a save itself.
The gate is approved with four changes: its name, its limit, the test it names, and a test that holds it in place. It
also needs `engine/ci/nightly.ron` raised, which the proposal left out. No baseline row is needed.**

## 1. The rows in `engine/ci/code-pins/allow.ron`

Each on one line, in the order of the file: `CapturedSave.rest` before `Migration.apply`, `ReadCells.rest` after it.

```ron
(file: "crates/gameplay/euc_gameplay/src/save.rs", item: "CapturedSave.rest", class: "world-owned",
 reason: "what a save has still to do; run or dropped by the writer that `Saves` owns, which is joined as the world is dropped; a caller of `Saves::capture` finishes or drops it before then"),
(file: "crates/gameplay/euc_gameplay/src/save.rs", item: "ReadCells.rest", class: "world-owned",
 reason: "goes into `CapturedSave.rest`, or runs in the call that read the cells"),
```

**The class holds.** The closure's code lies in the image that compiled the `CellStore`, which can be a plugin's. It
waits only in the writer's queue. The host replaces the world before it unmaps the library, that drops `Saves`, and the
writer empties its queue and is joined. This is the path of `Captured.storage` (`reviews/ci-rows-ruling.md`). `save_now`
and `capture_save_with` run the closure before they return.

**`Saves::capture` is public. That does not change the class; it needs a sentence.** A caller that puts a
`CapturedSave` in a static or on a thread of its own holds plugin code outside the world without a pin, which the
`GamePlugin` contract forbids already. A clone of `Saves.storage` has always been the same case.
- `pinned` would be wrong: a save waiting in the queue would refuse a swap that is safe.
- Making it private would take it from the bench and the tests, and from a game that writes its saves its own way.

Add to the docs of `CapturedSave`:

> It can hold code of the game's [`CellStore`]. A plugin finishes or drops it before its world goes: keep it in the
> world or in a thread the world joins, never in a static.

And to `ReadCells::rest`: "Keep it no longer than the save: see [`CapturedSave`]."

## 2. The gate in `verify/gates/engine.ron`

**A second `Perf` gate works.** From `euc_verify`'s `runner.rs` and `perf.rs`:

| Question | Answer |
|---|---|
| Do the samples clash? | No. Each gate has its own `<gate id>.bench.jsonl`, named to its process alone |
| Are they judged? | Yes: every gate of kind `Perf`, by the kind and not by the id |
| Does one gate miss the other's benches? | No. Only what was logged is judged; an absent bench is not a failure |
| Does the name matter? | Ids are compared whole, so `--only gate.perf` does not select the new one |
| A baseline row? | It is there: `euc_gameplay::bench_save_snapshot`, target 2 ms, hard limit 4 ms, no samples |

On a machine whose class has no baselines of its own, the reference class's hard limit judges it. So
`verify/baselines` is not touched.

**What changes from the proposal.**

- **The name is `gate.perf_save`.** The other ids join words with an underscore.
- **`timeout_s: 1800`.** The limit covers the build. The feature gives the crates below another build than
  `gate.perf`'s, and run with `--only` it starts cold: a first release build took 10 min 30 s in the soak's
  notes. 900 s would leave little for the bench. `gate.bot_soak` and `gate.streaming_full` have 1800.
- **It names its test, with `--exact`.** A `Perf` gate that logs nothing passes with "no benchmarks ran". With a loose
  filter, a renamed bench would leave the gate green for ever.
- **`--nocapture`.** A passing run's log then has the drive at 300 km/h, which the `Person check:` needs.

After `gate.perf`:

```ron
    // Added in GAME-83. The save snapshot's bench needs euc_gameplay's `world` feature, which gate.perf
    // does not turn on, so Cargo leaves it out there without a word. Judged as gate.perf's benches
    // are. The log also has the longest tick at 300 km/h ("Save stress"), which is not judged.
    // Approved: reviews/ci-rows2-ruling.md, Decision Maker (delegated, 2026-12-28)
    (
        id: "gate.perf_save",
        kind: Perf,
        scope: (crates: ["euc_gameplay"]),
        triggers: [Nightly, Release],
        owner: "qa-lead",
        timeout_s: 1800,
        flake_policy: (retries: Some(0)),
        run: Cargo(["test", "--release", "-p", "euc_gameplay", "--features", "world", "--test", "bench_save", "--", "--ignored", "--exact", "bench_save_snapshot", "--test-threads=1", "--nocapture"]),
    ),
```

The scope is enough. A change to `euc_world` or `euc_ecs` reaches `euc_gameplay` through the crate graph, which counts
optional dependencies.

## 3. What has to go with the gate

- **`engine/ci/nightly.ron`: "nightly gates" from `Some(540)` to `Some(570)`.** Its gates now sum to 510 minutes, and
  the margin is 30, so it is exactly full. `check-plan`, and a test in `euc_build`'s `ci.rs`, fail without this. The new
  gate makes it 540 and 30. Approved here, that number only, with the usual "Approved:" line in the comment above it.
- **`euc_verify/tests/nightly_gates.rs`** (not protected): `assert_nightly_gate` takes the kind as an argument, and a
  new test, `the_nightly_gates_run_the_save_bench`, uses it for this gate with `Perf`, `--release`, `euc_gameplay`,
  `world`, `bench_save`, `--ignored` and `--nocapture`. It also shows that the named test is there, once, at the top
  level and `#[ignore]`d.
- **Docs.** `build-system.md`, "nightly pipeline": 540 minutes becomes 570. The header of `tests/bench_save.rs` and
  GAME-60's bullet on the nightly run say that `gate.perf_save` runs it.
- **Run it once** in the container, and put the outcome and the time in Built:
  `cargo run -p euc_verify --bin euc-verify -- run --trigger nightly --only gate.perf_save`. It must report one
  benchmark judged. "No benchmarks ran" is a failure of this work, though the gate calls it a pass.

## 4. For a person, not for this change

`cert/pc.ron` row EUC-PC-06, "Benchmarks stay within their hard limits", passes by `gate.perf` alone, and says that it
runs every ignored `bench_*` test. The save bench was never among them, and after this it is in a gate that the row does
not name. Only a person changes a row there. Add to GAME-83's open lines:

> Person check: `cert/pc.ron` EUC-PC-06 passes by `gate.perf`, which does not run `bench_save_snapshot`; decide whether
> `gate.perf_save` gets a row.
