# GAME-83, a save's cost does not grow with the world's history: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `6a54f707` on `saves-next`, against `reviews/game83-ruling.md`
and the old `capture` at `25b1f9d6`. Nothing was built or run; figures and test results are the implementer's.

**Ruling: right as built, and it may stay at `review`. One piece of work goes in before the merge: the name lookup of
step 7, measured in a scene that can show it. My trigger for that step was wrong. The longest tick at 300 km/h then
stays a `Person check:`, with what follows if it fails written beside it.**

## Checked

| What | Found |
|---|---|
| `read` and `apply` against the old `capture`, line by line | The same rule in every branch |
| `never`, `always`, an unreadable name, a baseline that does not decode, removals kept from a layer | As before |
| Pairing `now` with the baseline | Both come from the one `Arc`, so `zip` cannot slip |
| Counters | An unload counts into the partition's, a save into a throw-away one, as `snapshot` did |
| Bytes left behind by a change | Not possible: `delta` is private, and `make_mut` is the one way in and forgets them |
| A copy for writing | Takes no bytes with it; the holder of the old one keeps its bytes |
| Loaded bytes | Kept only after `decode` compared them with this build's encoding; older headers are not |
| `rest` | Holds deltas, values and a list of guids; nothing of the world, the partition or its lock |
| A panic or a failure in `finish` | Inside the writer's `catch_unwind`; fails its own save, and is not cached |
| `Tombstones` | Borrowed on the tick, copied once |
| Tests | All ten of the ruling are there, two under other names that Built gives; no old expectation changed |

Two small effects, both accepted. A cell that was visited and not changed is encoded again at the next save. When a
world has both a cell that does not encode and a persistent entity without a guid, the save now reports the guid.

## The drive at 300 km/h

A median of 1.4 ms and a longest tick of 2.3 to 2.8 ms, against "No hitch > 2 ms". Without saves the longest is
0.4 ms, so the save is what costs. The figure itself would be fit for a `Person check:`. The row is for the reference
runner, and a container's longest tick is a noisy number.

But the scene is kinder than a game, and in the one thing that step 7 is about:

- `World::get_value` finds a component by name each time: `resolve_name` walks the registered types, comparing the path
  and the short name of each, and `find` walks them again. **The bench registers one type.** A game registers dozens.
- Each prop has **one component**. A cooked entity has several, and each is a read.
- For an adopted entity `read` calls `get_value` for every registered name, so the walk is squared.

So 0.31 ms could not have set off step 7, whatever the lookup costs a game. That is a fault of the ruling's trigger,
not of the build, which followed it.

## Must change

1. **Measure a game's shape.** `bench_save` prints one more case, beside the others and not as the row: 25 live cells
   of 40 entities, no stored cells, **40 reflected types registered and 4 of them on each prop**, the four registered
   last. A macro can make the types. The row's own scene stays as it is.
2. **Resolve each name once per `read_deltas`.** In `euc_ecs`, borrowed from the world and not the `Copy` handle that
   the ruling sketched, so that it can neither outlive the world nor be used on another:

   ```rust
   /// A reflected component found by name once, to read from many entities ([`World::value_reader`]).
   pub struct ValueReader<'w> { /* &'w World, &'w ReflectReg */ }
   impl World {
       /// The errors are those of [`Self::get_value`].
       pub fn value_reader(&self, name: &str) -> Result<ValueReader<'_>, EcsError>;
   }
   impl ValueReader<'_> {
       pub fn read(&self, entity: Entity) -> Option<euc_reflect::Value>;
   }
   ```

   - `get_value` becomes `Ok(self.value_reader(component)?.read(entity))`, so there is one rule.
   - `TrackedSet::read` takes the readers found so far. A name that is unknown or ambiguous is remembered as such and
     stays `Now::Unreadable`. An unload keeps calling the same `read`; it may start with none found.
   - An adopted entity goes through one list of the world's readers, made at most once per `read_deltas`.
   - Test in `euc_ecs`: a reader gives what `get_value` gives, for a path, a short name, an unknown name, an ambiguous
     one, `EntityGuid`, an entity without the component and a dead one. `an_unload_and_a_read_agree` covers the rest.
   - Written like this it holds no `fn` or `dyn` of its own and needs no code-pin row.
   - **If the new case gets less than 10% faster, leave `euc_ecs` as it was,** and say so in Built with both figures.
3. **Built.** Give the new case before and after, and the drive after. Replace "Step 7 is not needed" with what was
   found.
4. **The open line on the drive.** In place of the one there now:

   > Person check: the reference runner gives `bench_save_snapshot` and the longest tick of the drive ("Save stress",
   > 2 ms). The gate's log has both. If the drive is over, the next step is a package of its own: a save reads only the
   > live components whose change stamp has moved since the last one. Not slicing (D4).

   Do not file that package now. Whether it is needed is what the check tells.
5. **`docs/guide/saving.md`.** "About 0.35 ms for 1,000 loaded things" is true of things with one component each. Say
   so, and give the new case's figure too: "about 0.35 ms for 1,000 loaded things of one component each, and N ms with
   four".

None of this changes what is saved. The bytes need no second comparison by hand if the existing tests pass.

## With the nightly gate

`reviews/ci-rows2-ruling.md` settles step 8. With it, the header of `tests/bench_save.rs` ("the nightly run turns no
feature on") and GAME-60's bullet "Still open: the nightly `gate.perf` does not run" are out of date: change both.

## Optional

- `a_cell_that_does_not_encode_fails_its_save_only` uses a store that fails. That is enough with the test of
  `SharedDelta` beside it.
- The comment changed in `LoadedPlugin::unload` (6da19760) has one line far longer than those around it. Wrap it.

After points 1 to 5 no second review is needed, unless the new case with readers is over 2 ms in the container. In that
case send the figures back before the merge.
