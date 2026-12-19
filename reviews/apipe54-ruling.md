# APIPE-54 ruling: named boxes and points on sheet frames

Decision Maker for Ollie (delegated while he is away), 2026-12-18.

The WP cites `reviews/apipe18-manifest-ruling.md` F4 and F8, which are not in the repository. This
ruling stands in for them for APIPE-54: the WP's **Spec** line cites this file instead.

1. **IR: accepted.** `MarkShape::Rect.at` is the rect's top-left corner. `SheetFrame` stays
   `Copy` and unchanged. A mark's `frame` names a frame as proposed: a table index for a Table,
   and for a Grid the cell `(clip * directions + direction) * columns + column`, with
   `columns = texture_size[0] / frame[0]` as `check` already computes it. That is the cell's
   row-major position in the image.

2. **Bounds: accepted, with three changes.** `SpriteSheetIr::check` also requires:
   - marks strictly ascending by `(frame, name)`, comparing names as bytes. This gives
     uniqueness and one canonical byte form, and `decode` refuses an unsorted list;
   - `frame` names a frame: below `frames.len()` for a Table, below
     `clips * directions * columns` for a Grid;
   - `x`, `y` and, for a rect, `x + w` and `y + h` (computed in `i64`) all within
     ±`MAX_SHEET_ANCHOR`, so every edge converts to `f32` exactly.

   Names are 1..=64 bytes of UTF-8. `MAX_SHEET_MARKS = 131_072`. The decoder checks the count
   against the bound, and against what is left using the smallest encoded mark, before it
   allocates.

3. **MSPR v3: accepted.** The encoder always writes v3, and v2 and v1 decode with no marks. Every
   cooked sheet's bytes change, which the two importer version bumps cover. The
   `a_png_key_is_pinned_and_sheets_key_on_their_own_input` test must still pass unchanged.

4. **Lookup: accepted, with these signatures.**
   - `frame_index(&self, clip: usize, direction: u32, frame_in_clip: u32) -> Option<u32>`
     returns `None` for any index out of range.
   - `marks_of(&self, frame: u32) -> &[SheetMark]` uses `partition_point` on the sorted list.
   - `mark(&self, frame: u32, name: &str) -> Option<&SheetMark>`.
   - `marks_at(&self, clip: usize, direction: u32, elapsed_ms: u64) -> &[SheetMark]` returns an
     empty slice when `frame_index` is `None`.

   The engine names no mark.

5. **Aseprite: accepted, with these changes.**
   - Parse each key's `frame`. A slice's keys must be strictly ascending by frame and name an
     exported frame. Otherwise the import is refused, naming the slice. The export's frame `i`
     is Aseprite frame `i`, as the importer already assumes.
   - A key whose `w` or `h` is 0 hides the slice from that frame on. Zero in one dimension is
     enough.
   - Read mark keys' `x` and `y` as `i32`, because a slice may sit off the canvas. Widening the
     shared `Rect` for the `anchor` slice is fine. Ignore `color`, `data` and `center`.
   - The `anchor` slice keeps today's rule (its first key). A per-frame anchor is not part of
     this WP.
   - Bound the total over the export frames some clip plays, before expanding. For each key span,
     count the used frames it covers with a prefix sum of `used`. Marks on frames no clip plays
     are dropped with those frames.
   - Accepted as proposed: refusing duplicate names on one frame, the pivot point rule
     (`bounds.xy + pivot`, as for the anchor), coordinates minus the sheet anchor (in canvas
     space, so trimming does not matter), the dedup key gaining the frame's sorted marks, and
     `SPRITE_SHEET_IMPORTER_VERSION` 2 -> 3. Document that a 1x1 slice with no pivot is a 1x1
     rect, not a point.

6. **.msheet: accepted.** `SHEET_MANIFEST_FORMAT` is 2. Format 1 is still read, and a "newer
   format" error names 2. A manifest may list marks in any order. The reader bounds the list as
   it reads it, refuses a duplicate `(frame, name)` and anything `check` refuses, and sorts.
   `to_ron` writes marks sorted, after `clips`, and writes format 1 when there are no marks, so
   canonical files do not change. `MSHEET_IMPORTER_VERSION` goes from 1 to 2.

7. **Renderer, settings and tests: accepted.** Add three tests:
   - a Grid sheet's marks found through `frame_index` (the cell formula);
   - a v3 record with unsorted or duplicate marks refused by `decode`;
   - a slice key whose frame is out of order or past the frames refused.

   **Docs, in the same change:**
   - the APIPE-17 mapping table gains a row for `meta.slices[]` other than `anchor`;
   - the APIPE-18 paragraph and the `.msheet` entry under formats describe format 2 and marks;
   - a Done (APIPE-54) paragraph in the spec's Implementation status;
   - the module's `progress.md` row;
   - the WP set to `review`.

   No guide page describes sprite sheets today, so the guide does not change.
