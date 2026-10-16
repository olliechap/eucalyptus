# Sky Pool Drop

`sky_pool_drop` is a game plugin. It loads and does nothing else yet.

Made with the new-game questions on 2026-10-16. What its maker said:

> Climb the tallest crane on Skeleton Row, walk out over the drop in the wind, and jump for the Sky Pool on level forty.

## Answers

- 2D or 3D: 3D
- Camera: Third person
- Players: One player
- World size: One scene
- Machines: Mid-range PCs
- Platforms: Windows, Linux, macOS

## Template

Third-person 3D: A third-person pawn and a follow camera. Its starter code arrives with gameplay framework v1. Until then the game has no gameplay code.

## Modules

- Diagnostics (`mer_diagnostics`)
- ECS (`mer_ecs`)
- Math (`mer_math`)
- Memory (`mer_memory`)
- Platform (`mer_platform`)
- Reflection (`mer_reflect`)
- Runtime kernel (`mer_kernel`)
- Asset database (`mer_asset_db`)
- Asset pipeline (`mer_asset_pipeline`)
- IO and streaming (`mer_io`)
- Audio engine (`mer_audio`)
- Input (`mer_input`)
- RHI (`mer_rhi`)
- Physics (`mer_physics`)
- Character rendering (`mer_char_render`)
- Environment rendering (`mer_env_render`)
- Geometry (`mer_geometry`)
- Lighting and GI (`mer_lighting`)
- Materials and shaders (`mer_materials`)
- Post-processing and upscaling (`mer_post`)
- Renderer (`mer_renderer`)
- VFX (`mer_vfx`)
- Animation (`mer_animation`)
- Gameplay framework (`mer_gameplay`)
- Player settings (no crate yet)
- Scripting (`mer_script`)
- UI runtime (`mer_ui`)
- Telemetry and live ops (`mer_telemetry`)

## Settings

- Quality preset (`settings.preset`): Medium, waits in `game.ron` until the engine reads it

Players start at the medium quality preset.

## Design

The design notes in `docs/` are all Open. Do not invent past them, and do not mark a section Decided; a person does that.

From `engine/`:

```bash
cargo test -p sky_pool_drop
```
