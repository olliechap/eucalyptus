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

## Leaves and other thin things

A leaf card is one flat surface seen from both sides. By default its back takes the light of its own side, so a
bush comes out half bright and half dark. Two material values change that:

- `Material::keep_normal: true` lights both sides alike.
- `Material::light_through: 0.5` lets half of the light on one side show on the other, so leaves glow with the
  sun behind them. Area lights, the sky and bounced light still treat a leaf as solid (MAT-26).

Both can differ for one use of a material, on `MaterialInstance`.

## Not built yet

- Virtual shadow maps (LGT-06) and hardware ray tracing (LGT-10).
- Many-light sampling for a night city (LGT-11).
- Wet ground, puddles and snow (ENV-09).
