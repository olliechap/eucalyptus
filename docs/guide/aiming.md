# Aiming

`euc_animation::AimLayers` points a 3D character's arms, spine and head at targets. You set the
targets; the engine shares the turn with the spine, keeps to the limits and raises and lowers the
arms smoothly. It needs no aiming pose or clip, only the names of the joints.

## Set it up once

```rust
use euc_animation::{AimGrip, AimLayers, AimSpine, AimTarget, ArmAim};

// How the weapon sits in the hand, in the hand joint's own space.
let grip = AimGrip { barrel: Vec3::X, top: Vec3::Y, muzzle: Vec3::new(0.2, 0.06, 0.0) };
let right = ArmAim::new(&skeleton, ["upperarm_r", "lowerarm_r", "hand_r"], grip)?;
let spine = AimSpine::new(&skeleton, &["spine_01", "spine_02", "spine_03"])?; // hips to chest
let layers = AimLayers::new(&skeleton, Vec3::Z)? // the way the model faces
    .with_spine(&skeleton, spine)
    .with_arm(&skeleton, right);
world.insert(character, layers);
```

Add a second `ArmAim` for a weapon in the other hand: each arm has a target of its own.

## Aim

```rust
let layers = world.get_mut::<AimLayers>(character).unwrap();
let arm = layers.arm_mut(0).unwrap();
arm.target = AimTarget::Entity { entity: enemy, offset: Vec3::UP * 1.3 };
if arm.on_target() { /* a shot now goes where the arm points */ }
arm.target = AimTarget::None; // the arm lowers
```

| I want | Use |
|---|---|
| Aim at a place, along a stick, or at a moving thing | `AimTarget::Point`, `Direction`, `Entity` |
| How far an arm turns | `ArmAim::limits` (`ArmLimits`: outward, inward, up, down) |
| Hold the arm at its limit instead of lowering it | `ArmAim::release = None` |
| Faster or slower | `raise_s`, `lower_s`, `turn_speed` |
| How much the body turns with the arms | `AimSpine::share`, `max_yaw`, `max_pitch` |
| The head looks at something | `AimLayers::with_look(HeadLook::new(look_at))`, then its `target` |
| A weapon held in two hands | One `ArmAim` for the firing hand and `with_hold(HandIk { .. })` for the other |
| The weapon itself | A `SocketFollower` on the hand: it follows the aimed arm on the same tick |

The limits are from the chest. To turn the whole character toward a target behind it, turn the
pawn as usual; the arm keeps pointing at its target while the body turns.

Online, targets are not replicated: set them on each side, for example from the remote pawn's look
direction.

## Not built yet

`AimOffset` (nine authored poses) is still applied by the game's own system. Arms do not avoid
walls.
