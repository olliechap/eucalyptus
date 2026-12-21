# IO-20 ruling: a start set from cook-named start roots

Decision Maker for Ollie (delegated while he is away), 2026-12-18. Recorded by the implementer.

## 1. Where locality comes from

Option (a). Option (b), locality from the world-partition cell that first hard-references an
asset, is ruled out for now: `euc_asset_pipeline` is layer 1 and the world crates layer 3, and no
cook path writes world-partition cells into the content package (`euc_world_cook`'s output never
reaches `write_release`), so there is nothing to read the cell from yet.

- New setting `cook.start_content` in `asset-pipeline.settings.ron`: text, comma-separated
  content paths, default empty, `live: true`, read in `PipelineSettings::from_values`. A game names
  its first level or scene; the cook takes its hard closure.
- Only targets with range chunks (`web-client`, `web-client-etc2`) apply it; the pc and editor
  packages are unchanged.
- In `write_release`: locality 0 for the dependency index and every artifact of every source in
  the hard closure (`EdgeMask::HARD`) of the start roots; locality 1 for everything else. The data
  order (locality, level, type, id) puts the start set first as one prefix.
- A start path the cook lacks fails the cook, naming it. A start path on a target without range
  chunks is ignored, with a line in the cook report.
- `DependencyIndex` gains `pub start: Vec<AssetId>` (sorted), encoded after the path entries as an
  optional trailer (`u32` count, 16 bytes an id), written only when non-empty. Decode accepts no
  trailer or exactly one; other trailing bytes stay malformed. A client from before IO-20 refuses
  a new index; accepted, since a client ships with its package. Noted in the spec.
- Follow-up IO-34 "Locality from world-partition cells" (todo, depends on IO-20): locality from
  the cell of first hard reference once the world cook writes cells into the package, through a
  hook that keeps the pipeline free of world crates (e.g. a `BTreeMap<AssetId, u64>` locality
  input from a higher-layer caller).

## 2. Expanding the WP

Expand it in the same PR as the code, as IO-17 did, correcting the premise: `PackageAsset::locality`
exists but every writer passes 0; this WP sets it from cook-named start roots. Status `review`.

## 3. Named start content wins

1. A non-empty `ClientDesc::start_content` is the start set (IO-17).
2. Otherwise an index `start` list is the start set, fetched as named content is (levels and spans
   per id, `whole = false`, the same over-budget error naming `io.web_chunk_budget_mb`).
3. Otherwise the whole package cut to the budget from the start of its data, as today.

In `Content::fetch_start`; `web.rs` needs no API change.

## 4. Constraints

- With `cook.start_content` empty, package bytes and build id are unchanged (a test pins it).
- Build id: `build.field(b"start")` and the sorted, deduplicated root paths, only when non-empty.
- Determinism: ordered collections throughout; the double cook matches.
- Docs: io-streaming spec (status, package layout locality bullet, still to do), `progress.md`,
  asset-pipeline spec settings and cook sections, `docs/guide/` and the `make-a-game` skill where
  they describe start content. No Open section marked Decided.
- The web_2d fixture's cook sets `cook.start_content`; the smoke runs "named" and "cooked".
