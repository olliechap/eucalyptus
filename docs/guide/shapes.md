# Shapes from code

A game that builds its map when a run starts can make its props from code and draw thousands of
them in a few draws.

## Make a shape

`MeshData` makes closed shapes round the origin, with normals, UVs and tangents:

| Call | For |
|---|---|
| `MeshData::cube(half)`, `MeshData::plane(half_x, half_z)` | Blocks and ground |
| `MeshData::rounded_box([x, y, z], radius, segments)` | Crates, stones, cushions; a ball when the radius reaches the half size |
| `MeshData::cylinder(radius, half_height, sides)` | Posts, barrels, wheels |
| `MeshData::cone(radius, half_height, sides)` | Spikes, roofs, simple trees |
| `MeshData::tapered_cylinder(bottom, top, half_height, sides)` | Trunks, buckets, lampshades |
| `MeshData::tube(&path, radius, sides)` | Pipes, cables, rails, branches; a loop when the path ends where it starts |

`shape.colored([r, g, b, 1.0])` (linear) gives a shape its own colour. Shapes of many colours can
then share one white material, which is what lets them join. The material must be one from
`euc_materials` (such as `standard_material`), whose surfaces read vertex colours; a plain
`GpuScene::add_material` colour does not.

## Join still shapes

An instance for each shape works, but each different mesh is a draw. `MeshJoiner` joins shapes
that share a material into one mesh for each block of the map:

```rust
let post = MeshData::cylinder(0.1, 0.6, 10).colored(WOOD);
let mut joiner = MeshJoiner::new(32.0);              // 32 m blocks
for place in &posts {
    joiner.add(material, &post, place.position, place.rotation, Vec3::ONE)?;
}
let map: Vec<JoinedInstance> = joiner.finish().iter()
    .map(|m| m.spawn(&device, scene, m.key, FLAG_CAST_SHADOW))
    .collect::<Result<_, _>>()?;
// When the next run makes a new map:
for part in map { part.despawn(scene); }
```

- **Block size** trades draws for culling: a block is drawn whole when any of it is in view. 16 to
  64 m suits most maps; 0 joins everything with the same key.
- **The key is whatever must stay the same.** Use `(material, flags)` when some shapes cast shadows
  or [fade near the camera](camera.md#3d-fade-what-gets-in-the-way) and others do not. A joined
  mesh still fades only where it is close or in the way.
- **Keep apart** what moves, breaks, or is hidden alone: a joined shape cannot be taken out again.
- **Many copies of one mesh** are already one draw as instances. Joining pays when the meshes differ.
- `MeshData::append` joins two meshes by hand, as for one prop made of several shapes.

## Collision

These are pictures only. Give the simulation its own simple shapes (boxes, capsules) from the same
map data, so it runs the same with nothing drawn.

## Not built yet

Cutting one shape out of another, and levels of detail for a joined mesh.
