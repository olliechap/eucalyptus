# GAME-15 Vehicle seats: ruling

Decision Maker (delegated), 2026-12-27, on the plan over `af4717f6d`: **approved with conditions.** All are in the package's text.

1. GAME-73 (seats over the network) moves to P4m. GAME-75 keeps the free camera and photo mode (P4, S, on GAME-12 and GAME-23); the replay viewer is the new GAME-77 (P4m, on GAME-75 and REPL-27). The spec's P4 lines say so.
2. One pinned order: riders, vehicle seats, movement, warped starts, the vehicles' own steps, pose colliders; after the step sync out, telemetry, damage, effects. Tested in a deterministic world with the plugins in either order, with and without `NetVehiclePlugin`.
3. Focus and reach go to the nearest seat's point for seats on the entity. Every other mount keeps its answer bit for bit.
4. The seat's frame is the mount's `WorldTransform` times the offset and is the rider's entity frame. `ModelFacing` has no part in it.
5. The camera takes the vehicle's drawn transform. Its hint is a field of `MountSeat`, so `plugin.rs` needs no `vehicles` feature. Within 1 cm at 30 m/s; getting in is no cut.
6. `NetRiderSeat::capture` is `None` for a seat on the entity until GAME-73; nothing on the wire changes.
7. Seats without a door of their own keep "first free in order". `driver_first` is off unless `seats_of` sets it. From a door that is not the seat's there is no montage.
8. Speed is measured against the ground stood on, or under the exit, on every tick of the climb. Above the limit the climb ends as refused.
9. Thrown and `bail_out`: no montage, no drop to the ground, the first free exit, falling with the mount's velocity. None free: `bail_out` is refused, a thrown rider stays, drives no more and is tried again. Standing up on the spot is only for a mount that is gone.
   A destroyed vehicle and a fallen two-wheeler take nobody.
10. The handbrake stays on when the driver leaves at or below the limit. Above it the input goes to rest without it. `assists_override` is kept.
11. Balance goes only when a seated driver leaves above the limit, and comes back with a driver or once it stands. A bot's bike without a pawn is not touched.
12. Networked vehicles take nobody, and neither the system nor `drive_seated` touches them, until GAME-73.
13. New fields read with a default and are left out when they have it. Old rows and saves load; a seat that is gone gives a free exit. The package says that a save does not keep the handbrake.
14. `SeatedIn` and `OccupantChanged` leave the specs. Vehicles owns the seat data, `Riding` says who sits where, `Mounted` and `Dismounted` are the events. `change_seat` sends `Mounted` only.
15. Tests: boats, 1 mm after the ease, thrown at a wall at 20 m/s, two for one seat, a driver who leaves a passenger, a held `use`, the same state on 1, 4 and 14 workers, and a world without `anim.mounts` refused.

**For GAME-73's plan.** Interest, lag compensation and anti-cheat use the pawn's real place or the vehicle's history, never the still `NetPawn`. Getting out is a marked teleport for remote clients. A late joiner must not see the pawn at its old place.
The driver's pawn is placed after the predicted vehicle step, in re-simulation too.

**Not checked.** No run was made. The slope on each vehicle's handbrake, exits against each collider, a car on a path, trailers and GAME-74's dependencies were not looked at.

# GAME-15 Code review

Decision Maker (delegated), 2026-12-27, by reading: **approved with fixes; `done` once 1 to 6 are in, each with its test, and the merge checks pass.** No second review.

1. Getting out was a camera cut wherever the world is drawn between ticks. The step from the seat to the door moves the pawn's previous pose along and counts no snap. A respawn still cuts.
2. The vehicle came back into the camera's sweep while the view still eased out through its body. It stays out until the ease is over.
3. A change of seat or a bail out at speed held the camera back by a frame's travel. What it framed last is carried on with the vehicle.
4. The dismount montage played at any door. It plays at the seat's own, or at any where the seat has none.
5. A vehicle that the network took with somebody at the wheel was still written to. The system lets it go, and `make_networked_vehicle` refuses riders at once.
6. A rider whose seat was taken away at speed stood up inside the vehicle. It leaves by a free exit, falling, or stays until there is one.

**Accepted.** The brake where no axle has a handbrake, against condition 10. A ray from the seat to the exit. The camera's ease of 0.3 s. The marker `NetworkedSeats`. No allocation test for a world without vehicles: the system returns at once. Hashes compared with their columns in name order.
Two changes for every mount: the press that gets off does not get on again in the same tick, and a rider whose seat is gone is put off.

**Added since, not reviewed again.** A pawn that respawns from a seat stays where it respawned; `anim.mounts` had put it back. A bike that lost its rider and came to rest upright is left on its brake, from the review's remarks.

**Not checked.** Trailers, vehicles on a path, cooked chassis colliders, and exits against moving bodies.
