# Engine feedback ruling: APIPE-56, LGT-56, LGT-57, ENV-31, KERN-51

Decision Maker (delegated), 2026-12-23. The diff read and the golden images compared; no tests run by
the ruling.

1. **Re-bless `masked_card.png`: accept, with conditions.** The new image differs by at most 4 codes
   of 255, mostly 0 or 1; the card, the holes and the shadow edges look the same. Both bounds stay
   (0.01 and 0.019). It is blessed from the final code, the full-history figure in `look.rs` is
   updated, and ENV-31 records the old and new FLIP.
2. **`AnalyticSky::directional_ambient` on by default: accept.** The atmosphere sky already lights by
   direction and the switch restores the flat pair. The limits (translucents and SDF GI's sky misses
   read the pair), what a custom `ambient` does and the way back are documented.
3. **The contact shadow trade, with no new setting: accept.** Added speckle falls by about 95%, FLIP
   rises by about 0.004 inside unchanged bounds, and contact shadows still clearly beat none. The
   cost note says the march goes on past a partial hit. The GPU cost stays a person check.
4. **The re-pinned module hashes and cook keys: accept.** Only modules that read the forward light
   moved, and the keys follow from `GLTF_IMPORTER_VERSION` 4. Every source cooks again once.

The golden and the default are listed under ENV-31's `Still open:` for the owner to overrule. The WPs
stay at `review`, and the change merges only after a full `xtask ci` on the final tree.

Also found and fixed: the projection ran with `directional_ambient` off; the samples around a contact
hit could pass the ray's end; `--shot-warm` with a bare `--shot` was ignored and is now an error.
