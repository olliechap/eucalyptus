# APIPE-11 ruling: heightmap import, ASTC split out

Decision Maker for Ollie (delegated while he is away), 2026-12-18.

1. **Scope: the split is accepted.**
   - APIPE-11 becomes "Heightmap import for terrain": P5, size S (it was M), depends on "—"
     (APIPE-06 was there for ASTC; the `TerrainSourceWriter` it builds on, PROC-21, is done).
     The scope is 16-bit greyscale PNG and RAW only.
   - **APIPE-55 "ASTC textures"**: P5, L, depends on APIPE-50b, status `todo`. It covers the
     encoder, the `MTEX` formats (append only, as APIPE-50a left room for), the RHI upload path,
     and a cook target. APIPE-50b already added the `texture_compression_astc` cap. APIPE-55 is
     gated the same way the APIPE-50 ruling gated ASTC: it starts only for a measured reason,
     which means a mobile, handheld or console target that needs it, or an ETC2 quality shortfall
     measured on a game's content. Its first step is its own ruling: in-house encoder (as ETC2)
     or `astc-encoder` (Apache-2.0, C++ FFI, from the module spec's open-source table), the
     footprints, HDR, and the target's name. That ruling decides the licence and the encoder. This
     ruling decides neither.
   - The implementer moves the ASTC text out of APIPE-11 into APIPE-55. The ASTC entries in the
     build spec's "Missing" line and the module spec's "Still to do" now point to APIPE-55.

2. **Where it lives and the API: accepted, with three changes.**
   - **Decoding**: `euc_asset_pipeline`, new `heightmap.rs`, behind `import`. The function is
     `decode_heightmap(bytes, raw_size: Option<(u32, u32)>) -> Result<Heightmap, AssetError>`,
     with `Heightmap { width: u32, height: u32, samples: Vec<u16> }`, row by row and top row
     first.
     - The format is sniffed: PNG by its magic. Anything else is RAW, little-endian `u16`.
     - RAW uses the stated width and height. With no size given, RAW is read as square only when
       the byte count is exactly 2·n². Without `import`, the function is a stub that returns an
       error naming the feature, as `decode_png` does.
     - **Change 1**: the samples are `u16`, not f32. Both sources are 16-bit. EXR, if it comes
       later, adds its own path.
   - **Change 2**: `euc_terrain_cook` does not take the pipeline's type. It gets no crate edge at
     all: `heightmap_samples(grid: &GridDesc, resolution: u16, origin: (i64, i64), width: u32,
     height: u32, samples: &[u16], min_m: f32, max_m: f32) -> Result<SourceSamples<f32>,
     TerrainCookError>`, which `TerrainSourceWriter::heights` takes.
     - **Change 3**: it takes the grid, so it can refuse a heightmap that falls off the grid
       (see point 3).
   - **Mapping**: `min_m + v / 65535 * (max_m - min_m)`, computed in f64 and rounded once to f32.
     Then `v = 0` gives exactly `min_m` and `v = 65535` gives exactly `max_m`. There is one
     heightmap texel per lattice sample and no resampling.
     - Image x goes to lattice +x and image row to lattice +z, so row 0 is `origin.z`. This is the
       `SourceSamples` row order. There is no flip option.
     - The texel spacing is the lattice's `leaf_size_m / (resolution − 1)`. The doc comment says
       this, with the exact-fit sizes `k·(n−1)+1`: 1025, 2049, 4097 and so on for 129, and
       `k·512+1` for 513.
   - **Who calls it: the API with tests, nothing more.** No `eucalyptus-cook` subcommand: the
     asset pipeline cannot depend on world crates. No MCP tool: the `terrain_*` session tools
     edit an in-memory document, so an import tool there means a new undoable edit, which is a
     WP of its own.
     - To make the API usable, there is a compiled doc example on `heightmap_samples` that goes
       from file bytes to `decode_heightmap` to `heightmap_samples` to the writer to
       `write_source_dir_in_content`, and keeps the `SourceWriteRecord`.
     - The writer's name is `heightmap:<content path>`. The doc example keeps the record beside
       the heightmap as `<file>.terrain.ron`, so a re-import keeps a person's sculpting.
     - An agent tool comes when a game asks for it in its `docs/engine-improvements.md`.
   - Import writes source tiles, not cooked output. So there is no cook step, no DDC key and no
     processor version.

3. **Bounds and refusals.**
   - **Size**: each side is at most **16385** (`MAX_HEIGHTMAP_SIDE`). That fits exactly 128 leaf
     cells of 129, or 32 hero cells of 513. The header is checked before anything is allocated.
     PNG decoding uses `image::Limits` as `image_import` does. Each side must also be at least 2.
     The doc comment states the peak memory (about 0.5 GiB of `u16` plus 1 GiB of f32 at the
     cap).
   - **PNG**: only 16-bit greyscale is accepted.
     - 8-bit is refused, not widened: 256 levels make terraces. The error says to export
       16-bit.
     - RGB, RGBA, grey with alpha and palette PNGs are refused at any depth, with the colour type
       named.
   - **RAW**: these are refused:
     - an odd byte count;
     - a byte count that is not 2·w·h;
     - a non-square byte count with no size given;
     - a zero side.

     RAW is little-endian only.
   - **Range**: refused when `min_m` or `max_m` is not finite, when `min_m >= max_m` (an inverted
     or flat range), or when either is beyond ±`MAX_SOURCE_HEIGHT_M`. A flat terrain does not
     need a heightmap.
   - **Fit**: these are refused:
     - a heightmap any of whose samples lie outside the grid's level-0 lattice
       (`0 ..= cells_per_side·(n−1)` on each axis);
     - one that wholly covers no cell;
     - a `samples` length other than w·h.

     A heightmap that covers some cells only in part, such as 1024² at 129, is accepted. The
     writer leaves the cells at its edge alone and lists them in `partly_covered`. The doc comment
     says so.
   - **Out of scope**: EXR, GeoTIFF (`tiff` is not added as a dependency) and the terrain spec's
     tiled streaming import over 16k². The implementer amends the terrain spec's dependency row
     to say that only 16-bit PNG and RAW are built, through `euc_asset_pipeline`, and that the
     rest is future work. No WP is filed for them until a game asks.

4. **Settings: none.** Each import is an explicit call with explicit arguments, and the size cap
   is a constant beside the decoder. Nothing goes into either `.settings.ron`.

5. **Tests that must exist.**
   - **Pipeline**:
     - a generated 16-bit grey PNG decodes to the exact samples, with the dimensions and row
       order right;
     - 8-bit grey, 16-bit RGB, grey with alpha and palette PNGs are each refused with their
       reason;
     - a crafted header over 16385 is refused before allocation;
     - RAW decodes exactly as little-endian, a 2n² RAW is inferred as square, and an odd,
       mismatched or non-square-without-size RAW is refused;
     - the stub without `import` returns its error (the APIPE-41 builds pass);
     - heightmap PNG and RAW are added to `tests/robustness.rs`'s mutation run.
   - **Terrain cook**:
     - the mapping's endpoints are exact, and a few f32 bit patterns are pinned;
     - a 257² heightmap at origin (0, 0) on a 129 grid writes exactly the four cells, and each
       tile's sample (i, j) equals texel (x0+i, z0+j), shared edges included;
     - a non-zero origin lands in the right cells;
     - a 1024² heightmap writes 7×7 cells and reports the cells at its edge as `partly_covered`;
     - every refusal in point 3 has a test: range, off-grid, covers no cell, length, zero side,
       a resolution other than 129 or 513;
     - a re-import of a changed heightmap replaces the untouched cells and keeps a cell a person
       sculpted, reported as `Edited`;
     - one end-to-end test runs through a temporary content folder: write the sources, read them
       back, cook them, and check that `Terrain::sample` at chosen points gives the mapped height
       within the u16 quantisation;
     - the doc example compiles and runs.
   - **Person check, carried at `review`**: a heightmap exported from a real terrain tool
     imports with the expected orientation and heights.
   - **Docs in the same change**:
     - the Implementation status of the asset-pipeline spec and the terrain spec;
     - both modules' rows in `progress.md`;
     - the build spec's "Where the code stands".
