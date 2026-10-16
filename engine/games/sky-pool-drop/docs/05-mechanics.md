# Mechanics

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

Every number here is a starting value in `content/tuning.ron`, tuned in play. Movement modes are the engine's gameplay-framework modes; the game sets their values.

## Moves

| Move | Input (keys / pad) | Values |
|---|---|---|
| Walk and run | WASD / left stick | Walk 2.0 m/s at half stick, run 4.5 m/s at full; turn rate 720°/s; stop in 0.1 s |
| Sprint | Shift / left stick click or LB | 6.5 m/s on flat footing; not on beams |
| Jump | Space / A | Apex 1.1 m; a running jump keeps ground speed |
| Crouch and slide | C or Ctrl / B | Crouch 1.6 m/s; from a sprint, a 1.0 s slide |
| Vault | Jump into a 0.5 m to 1.2 m ledge | Over or onto it, keeping speed |
| Ladder | Walk into a ladder within 0.6 m, or Interact | Snap on; climb 1.5 m/s; Jump at the top steps off |
| Mast climb | Interact on the lattice | 1.5 m/s in any direction on the mast face |
| Interact | E / X | Hoist lever, grab a ladder or the mast |
| Look | Mouse / right stick | Camera orbit; see [feel](06-feel.md) |
| Pause | Esc / Start | Pause menu |

## Stamina

100 points. Climbing (ladder or mast) drains 8 per second, so a full bar is about 19 m of climb. Standing on footing refills 25 per second; hanging refills 6 per second. At zero Troy hangs and cannot climb until he has 25 again. He never lets go on his own. The bar shows only while climbing or refilling.

## Beams and wind

A beam is a walkable top 0.6 m wide (tie-in struts, the jib's top chord). On a beam Troy walks at most 2.0 m/s and cannot sprint. The wind pushes him sideways at 0.12 m/s per m/s of crosswind (half when crouched). The stick counters it. If his centre leaves the beam's top he falls.

Wind is the engine's wind field: a base speed and direction per round, more with height, and gusts.

| Round | Base wind at the walk | Gusts |
|---|---|---|
| Tier one | 3 m/s | Up to +30%, rare |
| Tier two | 8 m/s | Up to +50%, every 6 to 10 s |
| Tier three | 13 m/s | Up to +60%, every 4 to 8 s |
| Night run | 11 m/s | Up to +40%, every 6 to 10 s |

## The fall

Gravity 9.81 m/s². In the air the stick steers horizontally at 6 m/s² up to 7 m/s of drift. Wind adds drift at 0.15 m/s² per m/s of wind. Hold Jump to **tuck**: terminal speed rises and steering and wind drift halve. Hold Crouch to **spread**: fall speed is capped at 18 m/s and steering is 1.5 times stronger. Troy rotates to upright on his own; steering tilts him toward the steer, up to 45°.

## Landing

- **Water**: the pool's water volume, 12 m by 5 m. Splash, the score card, the crowd. The round is landed.
- **Slab**: any other surface at more than 8 m/s of fall speed: level thirty-nine's slab, the pool's coping, the diving board, the street, the crane. Thud, dust, a 0.4 s fade, respawn at the checkpoint, total under 3 s.
- Landing on footing below 8 m/s (a short hop onto the deck) is just walking.

## Score

| Part | Full marks | Loses |
|---|---|---|
| Line | Centre line of the pool | Up to 4 by distance from the centre line, relative to the half-width |
| Speed | No horizontal speed | Up to 3, all of it at 7 m/s |
| Tilt | Upright | Up to 3, all of it at 45° |

The score is 10 less the losses, to one decimal. 9.5 and up shows as a ten.
