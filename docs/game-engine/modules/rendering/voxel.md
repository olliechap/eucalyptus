# Voxel meshes (`euc_voxel`)

| | |
|---|---|
| Created | 2026-10-19 |
| Author | Claude Opus 5.5 |
| Last updated | 2026-10-19 |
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
| Used by | Games that show pixel art in 3D; the first is the *Pokered* side game's voxel view in its own repository (`eucalyptus-pokered`) |
| Phase first needed | Built ahead of need for the *Pokered* side game; v2 when a game edits voxels at run time |
| Status | Design |

## Implementation status

**Done.** v1 is built in `euc_voxel`. `HeightField` gives each pixel of an image region a column height in steps, or a hole; it is built per pixel (`from_fn`), per cell of a tile grid (`from_cells`) or from an image's alpha (`from_alpha`). `heightfield_mesh` turns it into `MeshData`: tops of one height merge into greedy rectangles, walls appear only where neighbouring columns (or a column and a hole) differ and merge into runs along each edge, and `VoxelParams::bottom` closes each column, so a closed field is watertight. There are no vertex colours: `UvMap` places the field in a texture, tops sample their own pixels and a wall repeats the pixel row or column it rises from. `pixel_material` is an opaque surface material that samples that texture nearest and clamped, with a colour factor, a roughness and an emissive lift; `pixel_instance` makes an instance of it for a texture registered with the material runtime. `ObliqueBox` and `oblique_box` stand up pixel art drawn in the top-down oblique view (a roof above the wall that faces the viewer) as a closed box whose south face shows the wall rows. `sprite_mesh` extrudes one sprite frame into an upright figure a few voxels deep, mirrored on request, standing on y = 0 and facing +Z; `SpriteFrames` uploads every frame of a sheet both ways round once, so a game moves a figure by its instance transform and animates it with `GpuScene::set_geometry`. `upload` and `VoxelGeometry` put a mesh in the renderer's mesh pool and take it out; `append` joins meshes. Unit tests check face counts, merging, a watertight box (every edge shared by two opposite triangles), enclosed volume for uneven fields, UV ranges and wall sampling, figure orientation and mirroring, the oblique box, and that the material compiles with one nearest sample. *Pokered* builds each map, its neighbours and border as one mesh (about 124 000 vertices for Pallet Town and 256 000 for Route 1, with their surroundings) and its people as figures.

**Still to do.** Greedy merging across tops of different heights with shared vertices (an index-shared mesh would be about a quarter of the vertices), LODs for far areas, run-time edits and chunked rebuilds, a texture atlas so several maps share one material, tile animation in 3D (animated tiles show their first frame), facades other than the oblique box (signs, fences and trees are columns with relief), an asset processor that bakes voxel meshes, and an agent surface. `voxel.merge_faces` and `voxel.figure_depth` are not read yet.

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

- Which pixels stand how high: the game (for *Pokered*, by each cell's tile flags).
- Tile data: [tilemaps](../world/tilemap.md).
- Lights, sky and exposure: [lighting](lighting-gi.md), [environment](environment.md) and [post](post-upscaling.md).
- Sparse voxel volumes, voxel GI and destruction: not planned here.

## What to build

1. Height fields and the merged mesher with UVs. Built.
2. The pixel material. Built.
3. Oblique boxes. Built.
4. Extruded sprite figures and sheet frames. Built.
5. Index-shared vertices and merging across heights; LODs for far areas.
6. Run-time edits with chunked rebuilds (v2).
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
```

## Integration points

Peer edges at L3 to the [renderer](renderer.md), whose `MeshData`, mesh pool and GPU scene the meshes go to, and to [materials-shaders](materials-shaders.md), whose material graph the pixel material is. Both are listed in `xtask/src/layers.rs`.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | Ahead of need (*Pokered*) | Height fields, merged meshing, pixel material, oblique boxes, sprite figures | A game edits voxels at run time, or maps outgrow one mesh |
| v2 | When a game needs it | Shared vertices, LODs, chunked rebuilds, baked assets, agent surface | — |
