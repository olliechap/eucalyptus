# ECS-13 `Relation<R>` and hierarchy v2: ruling (Decision Maker, 2026-12-18)

Delegated review (owner away). Read: AGENTS.md, the WP rules, build spec ECS-13/16/17/23, module
spec item 13, `euc_ecs`'s hook table, hierarchy, despawn, commands and rollback, every `ChildOf` use.

## 1. Dependencies

ECS-17 is `done` (2026-12-11, `reviews/done-sweep/sweep-all-b-ruling.md` row 3), as are ECS-16 and
ECS-12a. I rule the row, as the 2026-10-29 resolution asked: **Depends on `ECS-12a, ECS-17`**, so
ECS-13 is ready at P5. Relations change only through `insert`, `remove`, `despawn` and commands and
are read by ordinary queries, so ECS-12a's access model needs nothing new.

## 2. Split

One PR cannot also carry world snapshots. **ECS-13** (P5, L) keeps relations, the reverse index,
despawn policies, wildcard reads and whole-world rollback; **ECS-40** (P5, M) puts relations in
world snapshots; **ECS-41** (P7, M) allows several targets per kind (section 7). Until ECS-40,
snapshots do not carry relations (as for any unregistered component) and no engine crate uses them.

## 3. API (ECS-13)

```rust
pub enum DespawnPolicy { Cascade, Orphan, Forbid }
pub trait RelationKind: 'static {
    const NAME: &'static str;            // unique per world; orders kinds; ECS-40's column name
    const ON_DESPAWN: DespawnPolicy;     // what despawning a target does to its sources
}
pub struct Relation<R: RelationKind> { target: Entity, _kind: PhantomData<fn() -> R> }
pub struct Related<R: RelationKind> { sources: Vec<Entity>, _kind: PhantomData<fn() -> R> }
impl World {
    pub fn target<R: RelationKind>(&self, source: Entity) -> Option<Entity>;
    pub fn sources<R: RelationKind>(&self, target: Entity) -> &[Entity];   // empty if none
    pub fn relations_of(&self, source: Entity) -> impl Iterator<Item = (&'static str, Entity)> + '_;
    pub fn relations_to(&self, target: Entity) -> impl Iterator<Item = (&'static str, &[Entity])> + '_;
    pub fn register_relation<R: RelationKind>(&mut self);                  // idempotent
}
impl WorldRollbackSetBuilder { pub fn relation<R: RelationKind>(self) -> Self; }
// EcsError: RelationToSelf { relation, entity }, DespawnForbidden { relation, target, source }
```

`Relation<R>` (`new(target)`, `target()`) is the source's component: one target per kind, retargeted
with `insert`, removed with `remove`. `Related<R>` (`sources()`) is the target's, kept by the
engine, sorted by entity index, present exactly when it has a source. Both are `MUTABLE = false`;
`Clone` (with `clone_from` for `Related`), `Copy` (`Relation`), `PartialEq`, `Eq`, `Debug` are by
hand without bounds on `R`. Default storage; a game may register either sparse.

**Reverse index on the hook table.** The reverse index is `Related<R>`, as `Children` is for
`ChildOf`, never a world-side map: queries read it and whole-world rollback copies it exactly. A
kind joins the table at its first store or `register_relation` with two entries: `Relation<R>`'s
(`check`, `on_insert`, `on_remove`, and a new crate-private relation part holding the name, policy,
`Related<R>`'s `TypeId` and monomorphic fn pointers for target, sources, cascade and orphan) and
`Related<R>`'s (a `check` refusing with `EngineMaintained`; a public `remove` is refused too).
`insert` learns of a relation through a `#[doc(hidden)]` associated item on `Component`, read only
in the `!T::MUTABLE` branch, so other types pay nothing (`only_hooked_types_join_the_hook_table`).

**Insert.** `check` refuses a dead target (`Dead`) and the source itself (`RelationToSelf`); the
same target again is `Skip` (no store, no change tick); a new target runs `on_remove` (unlink old),
store, `on_insert` (link). Longer cycles are allowed. Link and unlink edit `Related<R>` **in place**
by binary search on entity index, through a crate-private path that stamps it changed, never cloning
the list; it goes with its last source; unlink returns at once for a dead target. A `NAME` another
kind in the world uses, or `EntityGuid`/`ChildOf`, panics at first store or registration.

**Wildcard reads.** No new query machinery. (R, \*) is `Query<(Entity, &Relation<R>)>` with
`With`/`Without`. The targets of R with their sources are `Query<(Entity, &Related<R>)>`. One
target's sources with their data are `world.sources::<R>(t)` with `QueryState::get`. Across kinds,
(s, \*) and (\*, t) are `relations_of` and `relations_to`: the hierarchy first as kind `"ChildOf"`
(its sources are `Children`), then the kinds in `NAME` byte order. `relations_to` lists only kinds
that have a source, and neither call allocates.

**Despawn policies**, applied to the sources of every entity a despawn removes. `Cascade` despawns
each live source. `Orphan` removes `Relation<R>` from each (a removal: recorded if tracked, ticks
stamped). `Forbid`: `despawn` first walks the set it would remove (entity, `Children` subtree,
`Cascade` sources, recursively); a live `Forbid` source outside the set that relates into it makes
it return `DespawnForbidden` with nothing changed after today's reservation flush. The walk runs
only while a `Forbid` kind is hooked, else one branch. Despawning a source only unlinks it.

**Order (determinism).** Per entity, `despawn_cascade` keeps: public hooks; engine `on_remove` hooks
(relation entries in `NAME` order); removal records; mark dead; then, depth-first, `Children` in
index order as today, then each kind in `NAME` order with its sources in index order; then
`remove_from_storage`. A dead entity is never revisited, so mutual `Cascade` ends. The order is
independent of which kind a world met first, so equal worlds get equal free lists and next ids. No
`HashMap`.

**Commands.** `Commands::insert(s, Relation::<R>::new(t))`, `remove::<Relation<R>>` and `despawn`
apply at the sync point in queue order, unchanged. A refused deferred operation (dead, self,
`Forbid`) is dropped like every deferred error. `insert` flushes reservations before its check, so
entities spawned in one system can be related through commands. Hook commands from a cascade apply
after the outermost despawn (ECS-17).

**Rollback and restores.** `WorldRollbackSetBuilder::relation::<R>()` adds both types as built-in
ops (no registration); `restore_world` copies them and runs no hook; a capture refuses an unlisted
kind. `RollbackSet` cannot take the immutable `Relation<R>`. Until ECS-40 the RON and binary
restores leave no relations and no `Related<R>`, and the determinism hash does not see them.

## 4. Hierarchy v2

The hierarchy stays as it is. `ChildOf(pub Entity)` and `Children` are used by name and pattern in
19 files across 11 crates (netcode, anticheat, vfx, char_render, audio_world, gameplay,
gameplay_weapons, gameplay_net, script, animation, physics), and it has a pinned snapshot column and
a cycle check; moving it onto `Relation<ChildOf>` would break all of that for no gain. Hierarchy v2
means: the hierarchy appears in the relation API as the built-in kind `"ChildOf"` with policy
`Cascade`, and its cascade is the first step of the one ordered cascade (the PR may route `Children`
through that loop if order and every hierarchy test are unchanged). No crate outside `euc_ecs`
changes; no migration WP.

## 5. Budgets and benches

Performance budgets gains two rows: ignored benches in `tests/bench.rs` (10,000-entity smoke runs in
`cargo test`), rows with empty samples in `verify/baselines/reference/euc_ecs.json`, qa-lead
sign-off (delegated).

| Metric | Target | Hard limit | Bench |
|---|---|---|---|
| Relate, retarget and unrelate, 100k sources over 1,000 targets, per op | ≤ 150 ns | 300 ns | `bench_relation_link` |
| Despawn 1,000 targets with 100 `Cascade` sources each (101k entities) | ≤ 3 ms | 6 ms | `bench_relation_cascade_despawn` |

`bench_despawn_batch` and `bench_despawn_tracked` stay within tolerance (before and after numbers in
the PR).

## 6. Files, tests, Done when

**Change.** New `src/relation.rs` (kinds, entries, link, unlink, cascade, orphan, the `Forbid` walk,
the reads); small changes in `lib.rs` (`insert`, `despawn`, `EcsError`), `guid.rs`
(`ComponentHooks`) and `world_rollback.rs`.

**Tests** (`tests/relations.rs`). Linking: `relate_sets_target_and_reverse_index`,
`retarget_moves_source_between_targets`, `removing_relation_unlinks_target`,
`same_target_again_is_a_no_op`, `sources_are_sorted_by_index`. Refusals:
`dead_and_self_targets_are_refused`, `related_cannot_be_inserted_or_removed`,
`duplicate_kind_name_panics`, `reserved_kind_names_panic`, `compile_fail` doctests for `get_mut` of
both types. Despawn: `despawning_source_unlinks_target`, `cascade_despawns_sources_depth_first`
(order pinned by removal records), `orphan_removes_relation_from_sources`,
`forbid_refuses_despawn_with_world_unchanged`, `forbid_allows_sources_inside_the_despawn`,
`deferred_forbidden_despawn_is_dropped`, `mutual_cascade_terminates`,
`hierarchy_cascades_before_relations`, `kinds_cascade_in_name_order_whatever_first_met` (equal free
lists and next ids). Reads: `wildcard_queries_over_targets`, `relations_of_and_to_list_every_kind`.
Others: `commands_relate_reserved_entities`, `relations_same_under_both_executors` (Deterministic;
Parallel at 1, 2, 8 workers; equal binary snapshots and relation lists),
`world_rollback_restores_relations`, `snapshot_restore_leaves_no_relations`.

`relations_alloc.rs`: a warm retarget between targets that keep a source, and the four reads,
allocate nothing. These stay unchanged and passing: `child_despawn_cascades`,
`world_without_hierarchy_snapshots_as_before`, `only_hooked_types_join_the_hook_table`,
`tests/hooks.rs`, `tests/world_rollback.rs`, and `euc_vfx`'s `tests/attach.rs`.

**Settings.** None.

**Done when.** `cargo test -p euc_ecs --all-features`; `cargo test` for `euc_script`, `euc_vfx`,
`euc_netcode`, `euc_animation`, `euc_physics` and `euc_anticheat`; `cargo run -p xtask -- ci`. In
the same PR: module spec Implementation status ("Built (ECS-13)"; Still to do drops `Relation<R>`,
adds "relations are not in world snapshots (ECS-40)"), Entity lifecycle item 4 (policies and order),
the Relations sketch (section 3, with a note citing this ruling) and Performance budgets; the ECS
row in `progress.md`; ECS-13's text from sections 3 to 6 and 8 with the row `P5 | L | ECS-12a, ECS-17`;
ECS-40 and ECS-41 added; status `review`.

**Review.** No reverse index outside `Related<R>`, and no relation special case outside the hook
table and the one cascade. Order is by `NAME` and entity index only. An unhooked or mutable insert
costs what it did. No new `unsafe`, crates or settings.

## 7. Follow-up WPs (ECS-39 is the highest number in use)

**ECS-40 Relations in world snapshots** (P5, M, ECS-13, todo). A built-in column per hooked kind,
named `R::NAME`, written only while a live entity holds it, rows the target's `to_bits` in 16 hex
digits (as `ChildOf`), in `schema_hash`. Restores check it first (target alive in the header, not
self; else `EcsError::Snapshot`, world unchanged), then insert through the hooks in index order.
`restore_ron` refuses an unregistered kind, `restore_ron_known` skips and names it, a plugin swap
keeps relations; `NAME` may not equal a reflected name. No-relation worlds snapshot byte for byte as
before (pinned); MSNP stays version 1; the state view and hash see relations.

**ECS-41 More than one target per kind** (P7, M, ECS-40, todo). Flecs-style pairs: one source holds
several targets of one kind. Start only when a module spec names a consumer. Until then, a game uses
one kind per role or an intermediate entity.

ECS-14 keeps its row; when it is expanded, check whether shard handoff needs ECS-40.

## 8. The implementer must not

- Rename, move or re-type `ChildOf`/`Children`, change their hooks, check, column, MSNP version or
  order, or edit any crate outside `euc_ecs`.
- Add relation snapshots, reflection or restores (ECS-40), many targets (ECS-41), query filter
  types, runtime-typed kinds, or cycle checks beyond self.
- Keep relation state in a world-side map, iterate a `HashMap`, or clone a `Related<R>` per link.
- Run public hooks for relation upkeep, or change ECS-17's hook order or restore muting.
- Add a public, documented `Component` item, a setting, a crate or `unsafe`; treat dropped deferred
  errors differently from others; use relations in another crate before ECS-40.
- Mark ECS-13 `done`, change ECS-14's row, or mark an Open section Decided.

