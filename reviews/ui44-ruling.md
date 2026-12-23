# UI-44 ruling: template parts, repeated lists and conditions

Decision Maker (delegated), 2026-12-23.

Read: the WP as expanded, the ui-runtime spec, UI-07's template code and `UiTree`. Build it, with the
corrections below.

1. **Format.** Stays version 1: every addition is an optional field.
2. **Names.** Item, index and prop names resolve to where they were written, so a part cannot catch
   its caller's names. Errors at load: a name not in scope or reused by a nested `each`; a `Prop`
   source outside a part; `fill` anywhere but on a part use's child; more than `slot` and `children`
   on a slot node; a part whose root is a slot; a prop default that is itself a `Prop`; a bound prop
   in an `a11y` label or as what a `when` compares with. Parts nothing uses are checked too, and
   nesting of parts counts towards the depth limit.
3. **Meaning.** Empty is missing, `false`, 0, `""`, an empty list and `None`; `Some(x)` tests `x`; a
   number that is not one fails `Above` and `Below`. `max` counts after `when`, and 0 is an error. One
   instance has at most 16,384 live widgets; rows over either limit are counted in `cut`. `Index` is
   the place in the source list. Repeated keys match by occurrence; an unusable key falls back to
   the position. Lost focus goes to the row now in that place, else the last row, else nowhere.
   Neither `each` nor `when` on a root.
4. **`KeyedRows`** is in this WP and shares the diff. A `make` that fails, or that puts its row
   elsewhere, is an error that leaves the rows consistent.
5. **Virtualisation** is left out. UI-45 is filed for it and the spec says it is missing.
6. **Enums and structs.** `ExtractStats`, `BindSource`, `WhenTest`, `RowKey` and `TemplateRow` are
   `#[non_exhaustive]`; `TemplateNode` and `UiTemplate` are not, and have `Default`.
7. **Code pins.** `pending_max` stays at 197. `UiBindings` keeps a copy of the `WidgetFactory`, and
   that row's reason says so. One new `call-only` row, `KeyedRows::sync`.
8. **Breaking.** `UiBindings` is no longer `Clone`: two copies would both own the same rows. A signal
   from `UiBindings::signal` is a row's only while that row is there.

**The written code** (Decision Maker, 2026-12-23). The code pin rows are approved. Two defects had to
be fixed before merge, and were: a screen that covers nothing (a HUD over a menu, a menu under an open
dialog) left a stale saved focus, so removing the row it named moved the player's focus; and every binding copied the whole component or resource
it read, so a condition on each of 1,000 rows took 250 ms in the
review's release measurement. Fixed too: a slot filled
inside another filled slot is an error, rows stay in order when the game removes one itself, and a
part's props are shared, not copied, while a template loads.
