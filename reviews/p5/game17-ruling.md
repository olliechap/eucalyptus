# GAME-17 expansion ruling (Decision Maker, delegated, 2026-12-18)

Ollie is away; decisions that would go to him go to a Decision Maker subagent (Opus 5.5, high
effort) under the project's standing instructions.

1. **Shape.** One L PR, a module `euc_gameplay::inventory`, no new crate. `Carried` stays as the
   simple counter for games without slots; weapons keep drawing ammo from it. Prediction,
   replication, `InventoryTxn` decode fuzzing and the anti-dupe server path go to a filed P6 WP in
   `euc_gameplay_net` (GAME-13's pattern). Conditions:
   - The commit path is authority-side code with no client notion, like damage; the filed WP gates
     it so invariant 2 holds.
   - Integer arithmetic only: weights converted at load to whole milli-units (`u32`), capacity
     checked exactly; loot weights `u32`, integer selection, no `f32`.
   - The `Pickup` op reuses interaction's reach and required-tag check (one shared function).
   - Equip only moves a stack into an `Equipment(tag)` slot whose tag matches and sends an event.
   - Layouts are lists plus equipment slots; grid footprints and containers that stream with cells
     are recorded as not built.
   - The conservation test also checks a whole world: inventories plus pickup entities conserved
     under Move, Split, Equip, Drop and Pickup.
   - Docs in the same PR: Implementation status, `progress.md`, a `docs/guide/` page, and the
     interaction guide or skill text wherever it presents `Carried` as the only option.
2. **Saves.** Inventory saves are their own WP (P5, M, depends GAME-17 and GAME-16): string item ids
   and slot indices, never `ItemId`; `Carried` saved too; the next `SAVE_SCHEMA` with
   `skip_serializing_if`, an identity migration and a corpus file.
3. **Agent tools.** `gameplay.simulate_loot` now (files only, rolls capped); `validate_assets` may
   learn `.item.ron`, `.loot.ron`, `.inventory.ron`. `gameplay.give_item` is filed with the other
   session-world commands as one outline WP (P5, M, depends GAME-17).
4. **Conflicts.** No `use_ability`: `Consume` removes items and sends `ItemConsumed`; "items'
   `use_ability`" joins GAME-18's scope. The sketch's `Replicated` derive and predicted `submit` are
   recorded as not built; Decided sections and GAMEPLAY-D7 untouched. Extensions `.item.ron`,
   `.loot.ron`, `.inventory.ron`. Loot streams keyed by the container's `EntityGuid` bits. The
   nesting-depth cap is a format constant in the spec, not a setting.
5. **Ids.** String ids interned to `ItemId(u32)` in sorted order; `ItemId` is runtime only, never
   saved or sent. Ids checked at load (non-empty, `[a-z0-9_.:-]`, no duplicates); unknown ids in
   loot tables or pickups, loot cycles and tables nested past the cap are load errors. The catalog
   exposes a content hash.
6. **Bench.** `bench_inventory_txn` is an ignored release bench, registered in `euc_verify` budgets
   if gameplay already has entries there; otherwise listed under Still open.
7. **Record.** This ruling goes in GAME-17's Built paragraph; the three filed WPs go in the build
   spec in the same PR; `xtask plan` passes.
