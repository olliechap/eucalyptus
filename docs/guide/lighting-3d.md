# 3D lighting

A new 3D client already has a sky, haze, auto exposure and a filmic picture. It has no sun until you
add one. The world's features are in `client.features.world()?`: `lighting`, `environment` (the sky,
fog and clouds), `post` (exposure, bloom, grading), `materials`, `characters` and `vfx`.

## Add the sun and lamps

```rust
let world = client.features.world()?.clone();
// The way the light travels, and how bright it is in lux.
let sun = LightDesc::directional(Vec3::new(-0.55, -0.65, -0.5), 80_000.0);
world.lighting.set_light(1, sun.with_color([1.0, 0.96, 0.9]));
let lamp = LightDesc::point(position, 1_600.0, 12.0);          // lumens, and metres of reach
world.lighting.set_light(2, lamp.with_color([1.0, 0.8, 0.55]).with_shadows(true));
```

The number is the light's name: set it again to move or change that light, and `remove_light` takes it
away. Lights use real units, and exposure follows them:

| Light | About |
|---|---|
| Midday sun | 100,000 lux |
| Mid-morning sun | 80,000 lux |
| Sunset | 1,000 to 10,000 lux |
| Full moon | 0.25 lux |
| A household bulb | 800 to 1,600 lumens |

A directional light casts shadows from the start, and a point, spot or area light once you ask with
`with_shadows(true)`. Lamps with shadows cost the most, so give them to the few that matter.
`LightDesc::spot`, `rect` and `disc` are the other kinds.

## Set the sky, fog and exposure

```rust
world.environment.set_sky(AnalyticSky {
    gradient: Some(SkyGradient { zenith: [0.15, 0.3, 0.7], ..SkyGradient::default() }),
    ..world.environment.sky()
});
world.environment.set_fog(FogSettings {
    height_fog: HeightFog { density: 0.01, height: 0.0 },
    ..world.environment.fog()
});
world.post.update(|stack| stack.bloom.intensity = 0.05);
```

| Need | Use |
|---|---|
| The sky's colours | `AnalyticSky::gradient`. It also colours the fog |
| Fog that never hides what is far | `DistanceFog::max_opacity`: 0.8 leaves a fifth of a tower's colour, however far |
| One object that stays clear in the fog | `Material::fog`, or `MaterialInstance::fog` for one instance: 0 takes none of it, 1 all. Give the object a mesh of its own: impostors, terrain, foliage and transparent materials take all of it |
| How a surface takes rain and snow | `Material::weather`, or `MaterialInstance::weather`: a `MaterialWeather` with `porosity` (0 only shines when wet, 1 goes dark), `wets`, `puddles` and `snow`. Left alone it takes all of them, but a skinned character gets wet and has no puddles or snow. On terrain it is the layer's `accepts_wetness` and `accepts_snow` |
| Rain that shows on the ground | Nothing to do: while the weather rains, puddles ring and walls run, but not under a roof. Snow lies in patches up to 5 cm and buries bumps from 2 to 25 cm |
| How bright the sky is drawn, or how much it lights the scene, on its own | `AnalyticSky::brightness`, `ambient` |
| A sky worked out from the air, for a day that passes | `EnvironmentHandle::set_atmosphere`, with `set_sky_inputs`; `euc_weather` keeps the clock |
| Clouds | `EnvironmentHandle::set_clouds` |
| A darker, brighter or fixed picture | `PostStack::exposure` |
| A look for one area (a cave, a dream) | `PostHandle::set_volumes` |
| Colour grading, depth of field, motion blur, vignette | `PostStack::grade`, `dof`, `motion_blur`, `lens` |
| A jump to somewhere much darker or brighter with no slow fade | `PostHandle::reset_history` |

## Put models in the scene

```rust
let hut = client.spawn_scene("props/hut.glb", &SceneOptions::at(position))?;
```

This draws a file's static meshes with their own materials, and loads each file once. Check
`hut.skipped` for what was left out: skinned meshes are [characters](characters-3d.md). It adds no
collision, so give the prop a `Collider` too. For a plain block, `EmptyScene` in `euc_client` and the
example's `paint` show the calls. `PbrMaterialData::default()` is bare metal: set `metallic: 0.0` for
anything that is not.

## Shadows, bounced light and quality

These are the player's settings, and the quality presets set them. The rows are in
[`lighting-gi.settings.ron`](../game-engine/modules/rendering/lighting-gi.settings.ron).

| Setting | What it does |
|---|---|
| `r.shadow.method`, `r.shadow.cascades`, `r.shadow.resolution`, `r.shadow.distance_m` | How the sun's shadows are drawn, how sharp, and how far |
| `r.shadow.max_local_lights` | How many lamps cast shadows |
| `r.shadow.contact` | Small shadows where things touch |
| `r.gi.method` | Bounced light: baked probes, screen space or software ray tracing |
| `r.gi.reflections`, `r.gi.ao` | Reflections, and the darkening in corners |

## When it looks wrong

| You see | Try |
|---|---|
| Everything is black | There is no light, or its direction points up: it is the way the light travels, so `y` is negative for a sun |
| Everything looks like dark metal | `metallic: 0.0` on the material |
| The first frame of a screenshot is too bright or dark | `Client::shot`, which lets exposure settle first |
| Shadows stop a little way off | `r.shadow.distance_m` |
| You cannot tell which part is wrong | `client.features.light_debug(mode)`, which draws one part of the lighting |

## Bake a world's lamps

List the lamps that never move, and the places that shiny things reflect, in the world file:

```ron
lights: [
    // Lumens; a bulb has 800 to 1,600. `color` is linear, white when left out; only its hue counts.
    (position: (21.0, 2.4, 5.0), kind: Point(lumens: 800.0), color: (1.0, 0.8, 0.55)),
    // Nits. It shines along its own -Z; `rotation` is optional, `two_sided` false when left out.
    (position: (21.0, 2.9, 5.0), rotation: (-0.70710677, 0.0, 0.0, 0.70710677),
     kind: Rect(width: 1.2, height: 0.3, nits: 3000.0)),
    (position: (29.0, 3.0, 9.0), kind: Disc(radius: 0.2, nits: 8000.0), two_sided: true),
],
captures: [
    // `centre` is the position when left out; `rotation`, `blend_m` (1.0) and `face_size` (128) are optional.
    (position: (21.0, 1.5, 5.0), half_extents: (3.0, 1.5, 3.0)),
],
```

Then cook the world and bake it: `eucalyptus-cook world hlod --out DIR`, `eucalyptus-cook light bake --world DIR
--list`. The bake takes each object's colour from its own first material; `materials` in the bake file is only for a
colour you want to set by hand. For a room at night give a key without a sun and with a dark sky.

- A `Rect` or `Disc` lamp is baked whole. Do not set it with `set_light`, or its light counts twice. It makes no
  highlight on shiny things, and moving things cast no sharp shadow in its light.
- A lamp the player can switch off does not belong in the list: its bounced light would stay. Nor does a street
  lamp that goes on at dusk: a listed lamp shines in every time key, noon too.

The bake holds what a `Point` lamp sends on from the walls. `WorldLamps` gives the light that falls straight from it,
while its cell or its room is there, so do not set a listed lamp with `set_light`:

```rust
let lamps = WorldLamps::new();
lamps.register(&mut partition)?;                   // once, before the partition's first update
// Each tick, after the partition's update:
lamps.sync(&partition, &world.lighting);
baked.sync(&partition, &mut io, &world.lighting, &statics, &mut |light| {
    Some(WorldLamps::light_key(light))             // so a lamp's baked shadows fall on its own light
});
```

A lamp can flicker, or be shot out:

```rust
if let Some(lamp) = lamps.nearest(hit, 0.5) {
    lamps.set_scale(lamp, 0.0);                    // 1 is as listed; kept while the lamp is out of reach
}
```

- Its bounced light is baked and stays when the lamp is out, so the room does not go black.
- Your own light numbers leave the top bit clear: the world's lights have it set.
- `r.shadow.max_local_lights` lamps cast shadows, those that matter most to the view. In a baked world
  the others are stopped by the walls of their room, and their shadow is a soft one from the baked probes, which
  moving things do not cast. Without a bake they shine through walls. A world that
  was baked before this has to be baked again for the soft shadows of a room's own lamps.
- Give a window or a hole in a wall a portal. Without one a lamp without a shadow map lights the room behind it only if
  the bake gave it one of that room's few places for shadows.
- A lamp that you set yourself shines through walls too when it has no shadow map. To stop it, say where it hangs:
  `.with_place(LightPlace::Room(room.0.into()))`, or `LightPlace::Outside`.
- Every object of the world file casts a shadow. `flags: 0` on one turns that off while the game runs, and lamps and the
  sun then shine through it, though the bake still counts it. A world cooked before this was the default has to be
  cooked again. `flags` is a word of bits, and a value of your own replaces the 1 that is the shadow: for 4 write
  `flags: 5`. Flat ground with nothing below it throws no shadow that shows, so `flags: 0` on its tiles saves the time
  of drawing them into the shadow maps.
- A lamp's light ends where it gives half a lux: 11 m for 800 lumens, 64 m at most.
- Save where a lamp hangs and not its `LampId`, which changes when the world is cooked with other lamps.

## Light in rooms

`eucalyptus-cook light bake --list` gives each interior of the world file an atlas for its lightmapped meshes and
light probes of its own for everything else in it: characters, props, sprites and fog. They come and go with the
room, so you call nothing. They are read with `r.gi.method` `baked`, and by the other methods where those have no
answer.

- Let an interior's `bounds` reach to the outer face of its walls and no farther. What is in the bounds is lit by
  the room, so a bit of street in them gets the room's light.
- Give each door and open archway to the outside or to another interior a portal: light then goes through it without a
  step, as far as you have it open with `set_portal_openness`. An opening without one steps in a line across it.
  The portal's rectangle covers the whole hole, and its centre lies in the wall, within half a metre of the bounds'
  side. Of a room's portals the four largest let light through.
- Let the bounds of two interiors that share a door touch and not overlap. A flat of several rooms can also be one
  interior; light then passes between the rooms through their doors, and also a little through the walls between them.
- Over one leaf cell of the world only 16 active rooms have their own light, the smallest first. The others take the
  outdoor probes' light; `rooms_left_out` of `world.lighting.probe_page_stats()` counts them.
- A door is baked open unless it is a static mesh of the world, so behind a closed one stays the light that came in.
- Baked by an older engine, a room takes the light of the outdoor probes round it, and daylight shows along its
  walls. Bake again.

### Give walls and floors a lightmap

Probes stand half a metre or more apart, so they miss light that changes over a shorter distance: the floor and the
wall close to a piece of furniture, and its own sides. A lightmap holds baked light on the surface itself. In the
middle of a small, evenly lit room it looks no better than the probes, and it costs a longer bake, a larger world and
one more pass for each view. Ask for one in the source's `.meta`, among its importer's settings:

```ron
importer: (name: "gltf", version: 4, settings: { "lightmap_uvs": true })
```

`true` is for 4 texels a metre; a number from 0.25 to 64 is for that many. Then run `world hlod --out` and
`light bake --list`, in that order, as after any change of the setting. `light bake` says how many objects of each cell
and room have a lightmap and how large it is.

- Ask for it on walls, floors, ceilings and large things that stand still. Leave small, thin and many-leaved things to
  the probes: cut into many pieces they cost vertices and room in the lightmap, and look no better.
- Model a wall in its own size. A cube that the world stretches into a wall has coarser light on its large side.
- A mesh with a second UV set of its own keeps it, and that is its lightmap's.
- Under `r.shadow.method` `baked` a lamp's shadows on such a surface are as coarse as its lightmap. `cascaded` keeps
  them sharp.
- Spots that look cloudy are the bake's noise, in lightmaps and probes alike. The `light_bake` tool's `quality` `high`
  lowers it. For probes alone, raise `r.gi.bake_rays_per_probe`.
- Corners that look too dark or too wide are texels that are too large. Ask for more texels a metre there.

## Leaves and other thin things

A leaf card is one flat surface seen from both sides. By default its back takes the light of its own side, so a
bush comes out half bright and half dark. Two material values change that:

- `Material::keep_normal: true` lights both sides alike.
- `Material::light_through: 0.5` lets half of the light on one side show on the other, so leaves glow with the
  sun behind them. Area lights, the sky and bounced light still treat a leaf as solid (MAT-26).

Both can differ for one use of a material, on `MaterialInstance`.

## Change the finished picture

For an outline, a night-vision look or a colour that only some things keep, add a `RenderFeature` that reads
`euc_post::POST_GRADED` and writes `OUTPUT`. The picture is already exposed, graded and tonemapped, and the UI draws
over what you make. It works the same in a window and in a screenshot.

```rust
fn uses(&self) -> Vec<ResourceUse> {
    vec![
        ResourceUse::new(InsertionPoint::Post, POST_GRADED, UseKind::Read), // asks post to make it
        ResourceUse::new(InsertionPoint::Post, OUTPUT, UseKind::Write),
    ]
}
```

In `build`, add one raster pass at `InsertionPoint::Post` that reads `POST_GRADED` and draws the whole of `OUTPUT` with
`LoadOp::Clear`. Add no pass when `graph.texture(POST_GRADED)` is `None`, as in a view with post off, or the output
goes black. `engine/crates/rendering/euc_post/tests/graded.rs` is a whole one to copy.

- It costs nothing until a feature asks. Only one feature can do it at a time.
- `POST_LIGHT` is the light before exposure and grading, whatever is turned on.
- For a change to the light itself, a post material (`PostStack::materials`) is less work.

**Mark things for your shader** with `FLAG_USER_0`, `FLAG_USER_1` and `FLAG_USER_2`, which the engine never uses:

| What | How |
|---|---|
| A character or a crowd body | `user_flags` on its component or its desc, or `set_user_flags` |
| A scene file's props; trees and bushes | `SceneOptions::user_flags`; `FoliageTypeDraw::user_flags` |
| Everything with one material | `GpuScene::set_material_user_flags` |
| Anything else in the GPU scene | `InstanceDesc::flags`, or `GpuScene::set_user_flags` |

In the feature, also read `euc_post::POST_MARKS`, declared like `POST_GRADED`. It has the size of the picture, and its red,
green and blue are how much of the pixel is covered by things with `FLAG_USER_0`, `1` and `2`, from 0 to 1. Read it at
the same place as the picture. Test it against 0.5, or mix by it for a soft edge. It holds still under temporal anti-aliasing,
where an id read from `GBUFFER_IDS` flickers along every edge (POST-48).

- Terrain, ground cover and far impostors have no marks. Glass and other see-through things have none either, so the pixel
  gives the marks of what is behind them.
- A marked thing thinner than about a third of a render pixel can still flicker.
- Add the feature before play, for example in `Game::start`. The first one that asks for marks has post make a
  pipeline, which can cost one long frame on a computer. In a browser post draws nothing until it is ready.
- For a mark of its own per thing, read `GBUFFER_IDS`. It is at the render size, which `r.post.scale` makes smaller than
  the picture, so scale the position by `u_view.viewport.xy` over the picture's size. Its low 28 bits are 0 for nothing, or one
  more than the slot, and `user_flags(slot)` (in `USER_FLAGS_WGSL`, included after `SCENE_WGSL`) gives the flags.
- Ids and depth have no steady version. Adding `u_view.jitter.xy` to the place you read them may help in part: one game saw about
  12 times fewer dots flash, and the engine's own test scene saw no gain. Try it in your picture.

## Not built yet

- Virtual shadow maps (LGT-06) and hardware ray tracing (LGT-10).
- Many-light sampling for a night city (LGT-11).
- Rings on lakes, pools and rivers where rain lands (ENV-48).
