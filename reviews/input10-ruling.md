# INPUT-10 Vehicle controls, and VEH-21: ruling

Decision Maker (delegated), 2026-12-27, on the plan over `b94e171f3`.

## A. INPUT-10: approved with changes

1. Size M. No contexts for a passenger or a rider: a mount reads its rider's own `PawnInput`, so those modes push nothing unless the game gives a context. The plan lists the default controls, and none sits on the on-foot `use` or look.
   The goal loses touch and says what is so today: a trigger gets only its threshold, a stick that steers gets the look curve. Depends on VEH-05 and VEH-17 too, and GAME-15 on this.
2. The bindings and their reader move to `euc_gameplay`, behind a new optional feature `vehicles`, off by default. `euc_gameplay_net` turns it on and keeps the old names. `euc_gameplay` is checked without it.
3. Backing is on by default and the game's to choose: no player setting, nothing on the wire, both sides set alike. Only an automatic with a reverse gear and no hull. Gear and shift from `Wheels`, speed from the chassis, after the client's load;
   never telemetry, which is not put back. Standing is under 0.5 m/s. Forwards or in neutral, standing, with the brake at 0.1 or more and no throttle: reverse. In reverse the pedals change places once the shift is over. In reverse, standing, with the throttle or neither
   pedal: first. The player's own gear request wins its tick. Only in the player's reader, never in the step or for computer drivers. The VEH-17 harness keeps `backs: false`.
4. Three rows: `input.drive.pedal_curve` (0.5 to 3, 1), `input.drive.steer_curve` (0.5 to 3, 1.5), `input.drive.pedal_inner` (0 to 0.5, 0.05). No `steer_inner`: the stick's own dead zones hold.
5. One call for the mode is right, with the on-foot context left below. The guide says that fire and jump stay live unless the game blocks them.
6. Tests as in the package. In place of "no gear change in between": enters reverse once, within 0.5 s of standing, and leaves it once. The network test compares with the same drive by gear button.

## B. VEH-21: dropped as planned

A ridden animal gains nothing by being a vehicle as well as `euc_gameplay::riding`'s. VEH-21 becomes "Retire `VehicleClass::Mount`" (P6, S). What was still wanted of it, a rider's own prediction, is the new GAME-72 (P6, M, after GAME-15 and ANIM-26), and VEH-14
waits for that. The specs and the packages that named VEH-21 are corrected.

**Not checked.** No tests were run. The three defaults and the bounds of 0.5 s are judgement. How rebinding shows the new modifiers, and how the settings screen shows the rows, were not looked at.

# INPUT-10 Code review

Decision Maker (delegated), 2026-12-27, by reading: **approved with fixes; `done` once 1 to 5 are in and the merge checks pass.** No second review.

1. A gear key held while getting in changed gear, through the frame. The gears are bound with `Trigger::Pressed`, tested through the frame, and the text says what holds for the frame.
2. A mode's context that was replaced while it was active stayed behind. The name that was pushed is kept.
3. The tap on a hill is bounded for the example car; two shifts of a truck take 1.4 s. The test's comment said 15 m/s for 8.
4. The guide's sample keeps `assists_override`.
5. `VehicleIntent` is in the gameplay framework's implementation status.

**Accepted.** While the box still shifts into reverse, letting go of the brake asks for first though the car has begun to roll: only the brake's own request can have started that shift. A pedal counts from 0.1 for both.

**Not checked.** The settings screen, the display of rebound controls, and the feel of the defaults.
