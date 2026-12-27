# TERR-43 ruling (Decision Maker, delegated, 2026-12-27)

Made by `claude-opus-5-6`. Read at `7e88d294`, with uncommitted work in the tree. Nothing was built.

1. **Crate edge: approved.** `("euc_terrain_cook", "euc_world_cook")`, optional, under `command` only, with
   `euc_asset_pipeline`. A triangle file would be a second format that goes stale; the reverse edge puts
   terrain and weather in every world cook.
   - `command` is a default feature, as in TILE-18, so the gate tests it. The workspace entry gets
     `default-features = false`, so no dependent links it. Tests pass both ways.
   - `WorldFile` stays private. `euc_world_cook` exports one function giving the grid, layers and placed
     meshes, which `world hlod` uses too.
   - Name it `eucalyptus-cook terrain shelter`: it writes no tiles or foliage.

2. **Input: approved, smaller.** Without splines and foliage the ground, camber and crowns are wrong. But
   splines, placements and exclusions already have a format, `MTED`.
   - The RON holds the tile folder, types, rules, seed, canopies, layer states and an `MTED` path. Strokes
     and erosion in that file are refused: saved tiles already hold them.
   - `TerrainDocument` holds canopies and states, and writes the `MTED` from its current state, since its
     history keeps only 256 edits. Test the round trip.
   - Refuse unknown fields and unknown or ambiguous type names. Report absent optional parts.

3. **Listing: approved.** `from_manifest(m).finish()` returns the same bytes, interiors and portals included.
   - Write blobs first, then the manifest by rename. Remove only `.shelter` files that the old manifest
     listed and the new one does not.
   - Refuse a manifest whose grid, layers or `static_meshes` payloads differ from the world file's.
   - `world hlod` does not carry masks over, since roofs may have moved. When it drops some, it says so
     and names the command to run.

4. **Which objects: approved.** A layer with meshes but no state hides nothing. Hiding a `shelters: false`
   object does nothing; an unknown, layer or interior guid is refused.

5. **Warning: approved with a fix.** "Masks from two or more layers" misses the case this WP names. With
   two roofs over one spot, each layer's mask equals the base, so the cook writes neither. Check every
   cell that two or more layers' states **touch**.
   - Combine only the masks written, as the runtime does. One public `euc_weather` function orders by
     priority, then id, and combines; `ShelterKind` uses it too.
   - The check is asked for separately, so existing cooks keep their bytes and step counts.
   - Seasons are never on together, so the text says "if these can be active together". The docs say
     pairs are not checked.

6. **Done also needs:**
   - Tests: the command end to end, streamed through `ShelterKind` to a dry floor; a second run identical
     and all cached; the two-roof warning; none for separate roofs.
   - A bench: ignored, release, `bench::exclusive()`, one leaf cell's uncached shelter step, triangle and
     crown counts stated. No budget row: no spec gives a number.
   - Both specs, the `layers.ron` comment, `progress.md` and `eucalyptus-cook`'s usage text.
   - WTHR-17 as a dependency. It and TERR-39 are at `review`, so this WP is provisional.

**File separately:** `light bake` reads `manifest.mwm`, but `world hlod` writes `<world>.manifest`.
