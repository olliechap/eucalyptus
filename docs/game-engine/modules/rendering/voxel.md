# Voxel meshes (`euc_voxel`)

| | |
|---|---|
| Created | 2026-10-19 |
| Author | Claude Opus 5.5 |
| Last updated | 2026-11-24 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_voxel` |
| Depends on | [renderer](renderer.md) (peer: `MeshData`, the mesh pool, `GpuScene::set_geometry`), [materials-shaders](materials-shaders.md) (peer: the pixel material is a material graph) |
| Used by | Games that show pixel art in 3D; the first was a 2D game's voxel view, in its own repository |
| Phase first needed | Built ahead of need for a 2D game; v2 when a game edits voxels at run time |
| Status | Design |

## Implementation status

**Done.** v1 is built in `euc_voxel`. `HeightField` gives each pixel of an image region a column height in steps, or a hole; it is built per pixel (`from_fn`), per cell of a tile grid (`from_cells`) or from an image's alpha (`from_alpha`). `heightfield_mesh` turns it into `MeshData`: tops of one height merge into greedy rectangles, walls appear only where neighbouring columns (or a column and a hole) differ and merge into runs along each edge, and `VoxelParams::bottom` closes each column, so a closed field is watertight. There are no vertex colours: `UvMap` places the field in a texture, tops sample their own pixels and a wall repeats the pixel row or column it rises from. `pixel_material` is an opaque surface material that samples that texture nearest and clamped, with a colour factor, a roughness and an emissive lift; `pixel_instance` makes an instance of it for a texture registered with the material runtime. `ObliqueBox` and `oblique_box` stand up pixel art drawn in the top-down oblique view (a roof above the wall that faces the viewer) as a closed box whose south face shows the wall rows. `sprite_mesh` extrudes one sprite frame into an upright figure a few voxels deep, mirrored on request, standing on y = 0 and facing +Z; `SpriteFrames` uploads every frame of a sheet both ways round once, so a game moves a figure by its instance transform and animates it with `GpuScene::set_geometry`. `upload` and `VoxelGeometry` put a mesh in the renderer's mesh pool and take it out; `append` joins meshes. Unit tests check face counts, merging, a watertight box (every edge shared by two opposite triangles), enclosed volume for uneven fields, UV ranges and wall sampling, figure orientation and mirroring, the oblique box, and that the material compiles with one nearest sample. A 2D game built each map, its neighbours and border as one mesh (about 124 000 to 256 000 vertices for a map with its surroundings) and its people as figures. With `VoxelParams::merge_faces` (`voxel.merge_faces`, on by default) the mesher also shares vertices between faces of one plane wherever position, normal and UV agree, in first-use order, so the output is deterministic and every face samples the same texels; off, it makes one quad per pixel face for checking a mesh (VOX-01, done). On a 64 by 48 field of 4 by 4 blocks at three heights sharing cuts the merged mesh's vertices by about a tenth (1,404 to 1,271), and a per-pixel mesh's by about 60% (16,312 to 6,690): greedy rectangles rarely meet at corners, and tops and walls cannot share because their normals differ, so the quarter estimated below holds only for per-pixel faces. `Atlas::pack` packs several images into one power-of-two RGBA texture on shelves, tallest first, each padded by `ATLAS_PADDING` (2) pixels that repeat its edge, and gives a `UvMap` per image that places a field in its rectangle, so a map and its neighbours share one material; nearest sampling up to a pixel and a half outside a rectangle still reads that image's edge. It fails when the images need more than `DEFAULT_MAX_ATLAS_SIDE` (8192, the WebGPU default) a side, or the limit a device passes to `Atlas::pack_within` (VOX-02, done). `pack` assumes a device at wgpu's default limits (8192); on a device below them, pass `caps.max_texture_dimension_2d` to `pack_within`.

**Done (animated tiles and figure depth, VOX-04).** `TileAnimation` holds the frames of one atlas image and how long each shows; `TileAnimator::update` writes each animation's current frame into the atlas with `Atlas::write_image`, which repeats the frame's edge into the padding again, and returns only the rectangles of animations whose frame changed. `Atlas::upload_rects` writes just those texels into the atlas texture, so water and flowers animate in the 3D view without re-uploading the atlas. `FigureParams::apply_setting` reads `voxel.figure_depth` (1 to 16), and `FigureParams::default` matches its default of 3.

**Done (distance LODs, VOX-03).** `VoxelLod::build` makes a height field coarser in 2x2 or 4x4 (or larger) blocks: each block is one column at its most common height, holes counted and ties going to the higher column, coloured with the average of the pixels under its columns. The field's sides must divide by the block. `VoxelLod::mesh` meshes it at the block times the voxel size, so it covers the same ground; its small image packs into the fine mesh's atlas, so every LOD draws with one material. `upload_lods` uploads the fine mesh and its LODs as one renderer geometry, each LOD at an error of half a coarse pixel. On per-pixel ground each level keeps about a quarter of the vertices.

**Review (run-time edits and chunked rebuilds, VOX-05).** `VoxelChunks` cuts a `HeightField` into square chunks (`voxel.chunk_size`, 32 by default; the last row and column may be narrower) and meshes each on its own with positions relative to its corner, so a chunk draws at `corner * voxel_size` and a big field keeps `f32` precision. A chunk owns the walls on the edges at its west and north sides and inside it, and the field's east and south border edges where it reaches them, so every edge has one owner and the chunks close together exactly as the whole mesh does (per-pixel faces match quad for quad; merged, the same area faces each way and the same volume is held, with merging stopping at chunk sides). `heightfield_mesh` is now the window that is the whole field, and its bytes are unchanged. A `VoxelEdit` is a shape (a pixel, a rectangle, or a disc by `dx² + dy² <= r²`) and an operation (set a height or a hole, or raise by a signed step count, saturating and leaving holes), integers only, clipped to the field. A changed pixel dirties its chunk and the chunks owning its east and south edges. `next_rebuilds` takes dirty chunks nearest a focus pixel (then row, then column) until their area passes `voxel.rebuild_columns` (4,096, four default chunks), always at least one, so the queue drains; the budget is in columns meshed, not time, so the same chunks rebuild on every machine. Edits encode as an `MVED` list (`encode_edits`, `decode_edits`) with one encoding per list that the reader checks without panicking, so a save, a replay or the network can carry them. Each chunk keeps what an edited pixel held before its first edit; `chunk_edits` gives the difference as a reflected `ChunkEdits` (`[index, height or -1]`, ascending, the same whatever order the edits came in), and `load_chunk_edits` puts a chunk back to its base and lays the list on top. A voxel world placed in world partition's cells gives each chunk's owning entity a component holding its `ChunkEdits`, cooked empty; the cell delta then holds the change and a save holds the delta, with nothing voxel-specific in `euc_world` or the save system (a test runs real activation, unload, reload and a save into a fresh world). `ChunkGeometries::replace` uploads a rebuilt chunk as a new geometry and hands back the old one to free after the instance moves to the new one; an empty chunk loses its geometry. The same 500 seeded edits give golden hashes of every chunk's bytes and mesh. Meshing one frame's default budget of rough ground (four 32 by 32 chunks of about 1,000 quads each) takes about 0.9 ms; weld's lookup map now uses a small word hasher, which halved it. Not built yet: LODs for edited chunks and texel edits (VOX-07), and replicating edits with the voxel data in a crate a dedicated server links (VOX-08, P4m).

**Still to do.** A mesher without T-junctions whose rectangles share corners, for a bigger cut in vertices than sharing gives greedy rectangles (sharing a per-pixel mesh would leave about a quarter of the vertices), chunk LODs and texel edits, replicated edits, facades other than the oblique box (signs, fences and trees are columns with relief), an asset processor that bakes voxel meshes, and an agent surface.

## Purpose and scope

Pixel art is drawn flat. A game that wants the same art in 3D (a voxel take on a 2D game, a diorama, a figure of a sprite) needs meshes whose faces carry the art's pixels exactly, with few enough faces to draw whole maps. This module owns turning images and heights into such meshes, and the material that draws them sharp. It knows nothing of tiles, maps or what a pixel means: the game says how high each pixel stands.

**In scope**

- Height fields from images, tile grids or alpha.
- Meshing: merged tops and walls, optional bottoms, UVs into the source image.
- Oblique boxes: top-down building art stood up.
- Extruded sprite figures and per-frame geometry for animation.
- The nearest-sampled pixel material.
- Uploading to and freeing from the renderer's mesh pool.

**Out of scope (owned elsewhere)**

- Which pixels stand how high: the game (for example, by each cell's tile flags).
- Tile data: [tilemaps](../world/tilemap.md).
- Lights, sky and exposure: [lighting](lighting-gi.md), [environment](environment.md) and [post](post-upscaling.md).
- Sparse voxel volumes, voxel GI and destruction: not planned here.

## What to build

1. Height fields and the merged mesher with UVs. Built.
2. The pixel material. Built.
3. Oblique boxes. Built.
4. Extruded sprite figures and sheet frames. Built.
5. Index-shared vertices and merging across heights; LODs for far areas.
6. Run-time edits with chunked rebuilds (v2). Built (VOX-05, review); chunk LODs and texel edits are VOX-07, replication VOX-08.
7. An asset processor that bakes meshes, and the agent surface.

## Public API sketch

```rust
pub struct HeightField { /* width, height, Option<u16> per pixel */ }
impl HeightField {
    pub fn from_fn(w: u32, h: u32, f: impl FnMut(u32, u32) -> Option<u16>) -> Self;
    pub fn from_cells(cols: u32, rows: u32, cw: u32, ch: u32, f: impl FnMut(u32, u32) -> Option<u16>) -> Self;
    pub fn from_alpha(image: &PixelImage, region: [u32; 4], height: u16) -> Result<Self, VoxelError>;
}
pub struct UvMap { pub texture: [u32; 2], pub origin: [u32; 2] }
pub struct VoxelParams { pub voxel_size: f32, pub step: f32, pub bottom: bool }

pub fn heightfield_mesh(field: &HeightField, uv: &UvMap, params: &VoxelParams) -> Result<MeshData, VoxelError>;
pub fn oblique_box(b: &ObliqueBox, uv: &UvMap, voxel_size: f32) -> Result<MeshData, VoxelError>;
pub fn sprite_mesh(image: &PixelImage, region: [u32; 4], params: &FigureParams) -> Result<MeshData, VoxelError>;

pub struct SpriteFrames { /* GeometryId per (frame, mirrored) */ }
impl SpriteFrames {
    pub fn build(renderer: &mut Renderer, image: &PixelImage, frame: [u32; 2], params: &FigureParams) -> Result<Self, VoxelError>;
    pub fn get(&self, index: u32, flip_x: bool) -> Option<GeometryId>;
}

pub fn pixel_material() -> Material;
pub fn pixel_instance(name: impl Into<String>, texture: impl Into<String>, roughness: f32, emissive: f32) -> MaterialInstance;
pub fn upload(renderer: &mut Renderer, mesh: &MeshData) -> Result<VoxelGeometry, VoxelError>;

// Run-time edits (VOX-05).
pub struct VoxelEdit { pub shape: EditShape, pub op: EditOp }   // Pixel/Rect/Disc; Set/Raise
pub fn encode_edits(edits: &[VoxelEdit]) -> Vec<u8>;
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<VoxelEdit>, VoxelError>;
pub struct VoxelChunks { /* field, chunks, dirty set, edits against the base */ }
impl VoxelChunks {
    pub fn new(field: HeightField, chunk_size: u32) -> Result<Self, VoxelError>;
    pub fn apply(&mut self, edit: &VoxelEdit) -> EditReceipt;
    pub fn rebuild(&mut self, columns: u32, focus: Option<[u32; 2]>, uv: &UvMap, params: &VoxelParams)
        -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError>;
    pub fn chunk_edits(&self, chunk: ChunkCoord) -> ChunkEdits;
    pub fn load_chunk_edits(&mut self, edits: &ChunkEdits) -> Result<EditReceipt, VoxelError>;
}
pub struct ChunkGeometries { /* chunk -> geometry */ }
```

## Integration points

Peer edges at L3 to the [renderer](renderer.md), whose `MeshData`, mesh pool and GPU scene the meshes go to, and to [materials-shaders](materials-shaders.md), whose material graph the pixel material is. Both are listed in `engine/layers.ron`.

## Performance budgets

Measured on the reference machine (README §2.1), optimised. Benches in `euc_voxel/tests`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Meshing one frame's default rebuild budget again (four 32 × 32 chunks of rough ground, about 1,000 quads each, closed) | ≤ 1 ms | 2 ms | `bench_voxel_rebuild_frame` |
| Meshing one such 32 × 32 chunk again | ≤ 0.3 ms | 0.6 ms | `bench_voxel_chunk_rebuild_32` |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | Ahead of need (2D games) | Height fields, merged meshing, pixel material, oblique boxes, sprite figures | A game edits voxels at run time, or maps outgrow one mesh |
| v2 | When a game needs it | Shared vertices, LODs, chunked rebuilds, baked assets, agent surface | — |
