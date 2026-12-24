# PHYS-06e, PHYS-12a, PHYS-12b, VEH-05 and VEH-07: review and ruling (Decision Maker, 2026-12-23, read on 525554cf6 and fda27f892)

Delegated review under the owner's standing instruction, by `claude-opus-5-6` at high effort. Read
from the code; the measurements are the authors'. Marks: (done) is carried out in the change that adds
this file.

## A. PHYS-06e's fixes: pass

The fresh review `phys06e-ruling.md` asked for. Findings 1 to 4 are closed.
1. Low: two touching bodies left asleep across a cut, one of them struck, link a tick late. The
   sleeping rule is accepted; the comment is corrected and the case is in PHYS-53 (done).
2. Low: `put_joints` drops a joint silently if its static cannot be copied; `debug_assert` (done).

## B. A contact across a cut: accepted

Nothing is thrown (at most 1.25 m/s). After a long cut the crate does not recover, which is the known
limit PHYS-53 owns; no vehicle or destruction gate relies on a split group.

## C. PHYS-12b: accepted

- Tolerances of 0.05 rad held and 0.25 rad moving: a critically damped 12 Hz spring lags about 27 ms, so
  the measured 0.12 is what physics predicts. Do not widen them.
- 12 Hz by default: accepted, a ragdoll overrides it.
- 0.17 rad past a limit on a hard snap: a limit of the backend, carried to PHYS-12c with 0.05 (done).
- Nothing drives the root: accepted; ANIM-12 or the game owns balance (done).
- The drive has no torque limit: stated on `RagdollDrive` (done).

## D. PHYS-12a: accepted, self-collision off by default

- Layers closing faster than about twice the contact distance a tick pass through: stated (done).
- Two attachments on one place may be moved apart later and the last wins: stated (done).
- `bench_cloth_40` is listed in VER-20 (done).

## E. VEH-05 and VEH-07

- `clutch_torque_nm`: accepted; cooked descriptions are recooked.
- The clutch's band from idle to `downshift_rpm`, and leaving neutral with the throttle: accepted.
- The 15% shift gap is a hidden handling constant: now `GearboxDesc::shift_gap` (done).
- A gear asked for during a shift was lost: it now waits for the shift's end (done).
- Reduced and Magic Formula step costs miss their targets and are under the hard limits: accepted as
  missed, carried to VER-20 (done). VEH-06 stays under the hard limits with assists and aero added.
- A one-tick slowdown as a shift cuts the drive: accepted at up to 2 m/s2 for one tick; it has since
  come down to 0.40, and the test holds 0.5 for one tick a shift (done).
- Only `Impact` is declared: accepted.

## F. `done`, each on the full `xtask ci` with cargo-deny on the final commit

- PHYS-06d first. PHYS-06e after it, with the four crates' tests, determinism, the seam tests 20 times
  in a row and both full-size release tests.
- PHYS-12a: nothing more. PHYS-12b after PHYS-06e, with matching debug and release hashes.
- VEH-04, VEH-02, then VEH-03 (with a fresh review of the cornering fix), VEH-05, VEH-07.

## Handling feel

A Decision Maker approves handling feel on traces. The record reads "approved on traces; not driven by
a person". The P4 blind feel test (4 of 5) needs people and stays open as not run.

Method: design targets per example vehicle written before tuning; scripted manoeuvres at 60 Hz with a
fixed bot driver, on both tyre models, after PHYS-55; traces and a chase-camera video. Starting bounds
for the example car, changed only with a reason written before the result:

| Trace | Bound |
|---|---|
| Throttle, brake or steer to first response | 2 ticks |
| 0-100 and 100-0 km/h, skid-pad g | within 5% of target |
| ABS stop from 100 km/h | at most 1.05 v^2/(2 mu g); slip 0.05 to 0.25; under 0.3 m sideways |
| Launch with traction control | slip under 0.2 after 0.5 s |
| Step steer, 80 km/h to 0.4 g | 90% of yaw rate in 0.35 s; overshoot at most 15%; settled in 1 s |
| Understeer gradient | 1 to 4 degrees a g, no sign change below 0.8 g |
| Body roll | 2 to 6 degrees a g |
| Lift-off or braking in a 0.6 g turn | yaw rate rises at most 20%; sideslip under 8 degrees with stability assist; recovers in 1.5 s |
| Sine with dwell, 80 km/h | yaw rate at most 35% of peak after 1 s and 20% after 1.75 s; no rollover |
| 18 m slalom, 60 km/h | the bot completes it, no steering saturation |
| Straight at 130 km/h, 60 s | drift under 0.5 m, no growing yaw oscillation |
| 10 cm bump, 1 m jump | at most two visible bobs; settled in 1.5 s |
| Shifts | the cut equals `shift_time_s` within a tick; no up-and-down pair within 1.5 s |

Two checks over all of it: 10% of grip, 5% of speed and small steering noise each move a metric by at
most 10%; and with assists off, power or lift-off can still raise sideslip past 10 degrees and a
counter-steering bot catches it. Any miss is a fail, not a judgement call.
