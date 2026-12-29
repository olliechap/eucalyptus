# POP-17: how still a new vehicle stands (2026-12-28)

Decision Maker (delegated by the project owner). Read: the uncommitted work in `euc_vehicles` on `trees`, over
`c564e403`. Nothing was built or run. The measurements are the coordinator's.

**Ruling: my 1 mm was wrong. Leave `settled` as it is. The limits below replace mine. The handbrake is right, but full
brakes only for a vehicle with wheels and no hull: a held brake drives a boat astern.**

## Why not `settled`

`place`, `lod` and `follow` share it, and so do races and the change from a path to a body. `place_vehicle` allows 20 mm
on level ground today, and nobody can see 9 mm at 80 m. I wrote 1 mm without looking at what the step does with a tick's
gravity.

## Limits

| Test | Limit | Measured |
|---|---|---|
| `a_new_vehicle_stands_at_once`, level, 3 s | **12 mm**, all | 9.2 at most (SUV). Your 10 leaves 8 % |
| The same on 10 degrees, 3 s | **40 mm**, the truck **70 mm** | 34; 61 |
| The same, how far it turns, both slopes | **2 degrees**, the truck **3** | Not measured. Send me the number if it does not hold |
| `they_stand_and_sleep`, level | within **12 mm** of where it was set down until it sleeps; **0.1 mm** from there once asleep | |

Hold it over the 3 s you measured, not over the first second. The test prints far too much as it stands: keep one line
for each vehicle, and only when it fails.

**The control.** "Without the wheels" may well stay under 12 mm, and then it shows nothing. So the test also asks,
before the first tick, that the loads of the wheels add up to the weight within 10 %, on level ground. Without the
wheels that sum is 0, so this must fail. Give both numbers with the review.

**"Still ours" (step 7 of POP-17)** stays 0.25 m and 3 degrees from where the car was set down. If a model that parks
turns by more than 1.5 degrees while it settles, measure from where it stands 3 s after it came, and until then from
where it was set down.

## Your two additions

1. **Handbrake: yes**, with these three rules.
   - Full brakes if no axle has a handbrake *and it has wheels and no hull*.
     With a hull the brake runs the propeller astern
     (`wheels.rs` 1118), so a new boat would drive off backwards. A boat gets no input. Test: a boat from
     `spawn_standing_vehicle` on still water is within 0.1 m after 10 s. It must fail with the brake held.
   - A two-wheeler also gets `assists_override: Some(AssistMask::ALL)`. `VehicleInput` says that a parked one keeps
     `balance` on as its stand. Without it one falls over where `vehicles.assists_default.balance` is off. Test: the
     motorbike with that setting off still stands after 3 s.
   - The function's comment says what it leaves in `VehicleInput`, and that whoever takes the vehicle writes the whole
     input. The guide says the same where it tells how to let a player take a parked car.
2. **The second spawn with the hatchback only: yes.** Say in the function's comment that something under 0.5 m high
   counts as ground, as for `place_vehicle`, and put it among POP-17's limits: a parked car may be set on top of a very
   low vehicle that was left in its spot. No work package for it.

## Unchanged

The 5 cm and 1 degree between the list and the entity, on level ground and on a slope of 5 %. That covers an entity
that goes after it has settled, too. If that one does not hold, send me the number.

POP-17's text: replace "it moves less than 1 mm in its first second, on 0 and 10 degrees" and "none moves by 5 mm" with
the table above, and name this ruling in "Built".
