# VEH-17 Networked vehicles: ruling (2026-12-25)

Decision Maker (delegated; the project owner has asked not to be the one who approves). Read on commit `4f100ca71`.
This file records the ruling on the plan as it was given to the implementer, condensed; it is not a transcript.

## The plan: approved as amended, size L

**What the plan had wrong or missed.**

1. The local ring of exact wheels had the wrong key: `Wheels.last` is a pose, so after a correction of the chassis
   alone the kept wheels would read the move as slip.
2. A take-over had no defined start: the wheels' mirror is the owner's alone and arrives a round trip after
   prediction begins, and a component missing from the history counts as a match.
3. A rollback can reach before the take-over, since the driver's pawn is already predicted.
4. Led ground is a tick early for the wheels: 1.7 cm on a lift at 1 m/s.
5. `lead_stops_at` holds one function, which pawns use.
6. Bandwidth: 31 other vehicles at 264 bits and 30 Hz are about 31 KB/s if every field changes.
7. Netcode does not compare tick length over the wire; it accepts nothing but 60 Hz.
8. The hashes left out the material table and the collider's shape.

**Rulings.**

- **A. Layout:** accepted. `NetVehicle` takes a canonical quaternion sign before rounding, is normalised on load and
  compared by angle; outside ±8192 m it is counted and logged once, never clamped silently. `NetVehicleShown` goes at
  15 Hz or less. If the soak misses, smallest-three rotation at 3 x 11 + 2 bits and lower rates by distance need no new
  ruling; any other change of a width does.
- **B.** The server keeps its exact state.
- **C.** Steer, engine, gear, throttle, brake, skid and slip are sent; compression, surface and spin are worked out,
  with rays that leave out the vehicle's own body and use the damaged radius.
- **D.** Moving ground is kinematic to the owner, as `veh16-ruling.md` F allows.
- **E.** For P4 the other car is kinematic in a collision. The largest correction in the race, and the one when the
  owner is struck from behind, are reported.
- **F.** Settings are sent rather than hashed. They go to the stepper for that vehicle and never overwrite the client's
  `VehicleSettings`. The server steps networked vehicles with the rounded wetness it sends. `assists_override` is the
  server's, sent.
- **G.** One package, with small changes to `euc_netcode` for R4 and R5 that leave pawns as they are.

**Required.**

- **R1.** Kept wheels only if chassis, wheels, damage and model all equal the ring's entry bit for bit; entries dropped
  on resync, despawn, loss of prediction and reload.
- **R2.** Every predicted mirror is in the history from the first predicted tick. A moving vehicle starts from its led
  pose with rolling wheels.
- **R3.** The state prediction started from is kept; a re-simulation holds the vehicle until that tick.
- **R4.** The owner's wheels see moving ground at the end of tick N-1; the physics step stays led to N.
- **R5.** Lead stops combine pawns and vehicles, and a proxy is not stopped by a vehicle that stands on it or by that
  vehicle's driver.
- **R6.** `vehicles.chassis` and `vehicles.lod` respect both markers; `Velocity` survives the change between kinematic
  and dynamic; an owned spawn does not lose its first step.
- **R7.** Losing the owner clears `VehicleInput`; no frame is neutral input on both sides; gear changes come from the
  frame's `edges`.
- **R8.** `HostOwned` counts as an owner; the hand-over runs before `VehicleSet::PREPARE`.
- **R9.** `repair_vehicle` and placements of a networked vehicle call `mark_teleport`.
- **R10.** The material table's surfaces and the collider are hashed too. A model not loaded yet waits and is not a
  mismatch. After a mismatch or refused bytes the vehicle is Followed and the player's pawn still predicts.
- **R11.** Tolerances never above 5 cm, 0.5 degrees or 10 cm/s. Corrections a minute and their size are reported.

**Suggested.** `hit_relevant::<NetVehicle>()`; an owned vehicle without a pawn gives its client's `NetViews`; Followed
vehicles far from the camera skip the wheel rays; clients are told of a burst or explosion from the damage mirror.

**`done` by delegated review when** VEH-08, 09, 12 and 16 are `done` and R1 to R11 are met, each with a test where there
is behaviour; the plan's tests pass, with: a pose-only correction, take-over parked and at 20 m/s at 0 and 100 ms round
trip (agreement within 0.5 s), a pawn correction that spans the take-over, leaving at full throttle and a disconnect, a
snap, a resync, a held tick and a teleport, despawn while predicted, a listen-server host, and a lift at 3 m/s; drift with
the rounded chassis within 5 cm and 0.5 degrees after 1 s; bed and raft drift reported; the soak under 32 KB/s for every
client with real views, no vehicle starved and the rate without the budgeter given (over 24 KB/s is a reported miss);
decoding fuzzed; no allocation on a steady predicted or re-simulated tick; the 15 tick window measured with pawn and
vehicle (over 1.5 ms on a shared machine goes to VER-20); the offline suite unchanged and bit identical and the pawn and
led-proxy tests passing; misses reported and not loosened, all docs in the same change; the code reviewed by the Decision
Maker; and `cargo run -p xtask -- ci --affected --test-jobs 4` passing on the final commit with cargo-deny and cargo-vet.

## The code: approved with changes

Decision Maker (delegated), 2026-12-25, on `d3cc0b36d` against `4f100ca71`; condensed, not a transcript.

**Required, and made.**

1. A mismatch of models that has ended is forgiven: counted once, and the vehicle is predicted as soon as the hashes
   agree. Refused bytes stay refused.
2. Tests for `repair_networked_vehicle` (R9), for a seated pawn that stops nothing, and for a vehicle out of reach (A).
3. A passenger's capsule breaks the driver's prediction (299 corrections in 299 frames, up to 0.24 m): written down, and
   added to GAME-15's scope.
4. The allocation row names the two systems that were measured.
5. The bandwidth miss stands beside replication's budget row.

**Differences from the plan's ruling, all approved.** (a) Physics settles a touch between two vehicles, and a proxy moves
through the step; R5 was wrong there, for a proxy that stands still stops a car that only brushes it. (b) A seated pawn
stops nothing. (c) Codecs on inner types. (d) `NetVehicleShown` is held to 15 Hz by the server's writes.

**`engine/ci/code-pins/allow.ron`.** `pending_max` from 197 to 201 is approved for exactly `Prediction.lead_contacts`,
`Prediction.ready`, `Prediction::lead_contacts` and `Prediction::predict_while`; the other three rows too.

**Misses, accepted as reported.** 35.4 KB/s without a budget (the P4 gate runs with the budget set, or shows that the
default fits); 62 mm and 0.70 degrees when rounded on every tick, which no client is; crashes between players put right by
up to 1.55 m, a question of feel for the P4 gate.

**`done` by delegated review when** the five changes are in with their tests passing, the documents say so in the same
change, the three crates' full suites have passed, and `cargo run -p xtask -- ci --affected --test-jobs 4` passes on the
final merged commit with cargo-deny, cargo-vet and nothing skipped (the merge thread's run on its batch counts).

**Not checked:** the full suites and the gate, that the offline suite is bit identical, Windows, macOS, a browser, a real
network, a remote pawn that stands on the driver's moving vehicle, a streamed physics world, and how it feels to drive.
