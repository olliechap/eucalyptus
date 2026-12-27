# GAME-78 Weapons from a vehicle's seat: ruling

Decision Maker (delegated), 2026-12-27, on the plan, by reading: **approved with fourteen conditions.** Conditions 1, 4 and 5 replace parts of the plan. No second plan review if they are followed; the code goes to a networking review.

**The plan.** `MountSeat::shoot` says `Free` (the default: ridden animals and old rows), `Never`, or an arc of yaw and pitch in the mount's frame; `SeatFit` gives a vehicle's seats theirs. `may_shoot` closes the trigger, offline and online. A shot passes the shooter, what they sit on and who sits there too.
Online a driver shoots from the predicted vehicle; a passenger from the seat on the vehicle as drawn, which the server judges on the vehicle at the shot's view time.

1. Networked hulls hit_relevant on both sides, first (own package, P4m); also a game's own collider (euc_vehicles/src/plugin.rs:484). Reason: rewound views leave out moving bodies that are not hit-relevant (rewind.rs:1146); a client's hitscan sees only the view (weapon.rs:335), so no hull stops or is hit by it.
2. Riders recorded where the vehicle is at that tick (today a tick behind, ride.rs:443); recorded zone against seat on recorded hull within 2 cm.
3. `passes` goes by HitZoneCollider.owner (hit_owner), never resolve_hit; only RidePhase::Seated riders.
4. One arc on both sides, no 3 degrees; compare in the mount's frame, yaw wrapped at +-180.
5. The client keeps the passenger's vehicle frame per predicted tick and uses it in resimulation; first prediction reads the drawn pose inside the weapon step.
6. Sweep_skipping_in's limit of four excluded bodies: filter by predicate; the batched path sweeps again on any passed body.
7. Solve_aim_with's shoulder probe passes the same bodies (aim.rs:393).
8. A projectile stores its mount at launch, locally.
9. HitTrace carries the mount and its seated riders at the shot; late records too; los.rs:178-187 excludes them.
10. Driver or passenger by who owns the vehicle; a driver who may not predict (vehicle.rs:398) has no trigger; bots and host use the live vehicle, not counted as fallback.
11. The swapped WorldTransform covers the whole weapon step, put back on every path before physics.sync_in.
12. A solid that is not passed between the seat's point and the eye: no shot, both sides.
13. Safe clears on a seat only for seats that may shoot, only once fire was released.
14. Tests: absolute origins within 5 cm; wheel to passenger seat at 30 m/s; teleported vehicle; car close behind; fire held across the arc's edge; resimulated projectile launch; late claim after a co-rider left; hitscan hit on a networked car; on foot and ridden animals unchanged.

**Answers.** A Never for vehicle seats, MountSeat stays Free (correct driving.md:137). B no. C own package first, P4m: conditions 1, 2 and item 7. D hit-relevant hulls, no VehicleTrail; take the collider's local off pose_at; hull dropped at rewind_max_colliders: refuse the shot and count it. E offline then online, two commits, one PR. F projectiles without the vehicle's speed, said plainly; file inheriting it. G C's package now; GAME-78 after it and GAME-73. Size L. Code goes to a networking review by the Decision Maker.

**For the guide.** passing one's own hull is one-way; the game chooses seats and collider; co-riders cannot hurt each other with guns, enemies included.

**Not checked.** Nothing was run. The cost of hit-relevant hulls in a crowded world and in worlds split into regions; the offline order of `anim.mounts` against `gameplay.weapons`; the third-person reticle against the seat camera; boats and trailers; replays of seated shots.

## GAME-80

The package of its own that conditions 1 and 2 and answer C ask for, with item 7 of the plan (people in vehicles are hit where they are drawn). What the tests found beyond the ruling: a client had riders one to four ticks ahead of their hit zones, since a rider has no body and the vehicle and the zones do. `DrawnBodies` needed no change: a remote pawn has a `VisualOffset` of its own, so its zones were counted already.

**Code review.** Decision Maker (delegated), 2026-12-27, by reading: **approved with fixes, no second review.** All are made:

1. `carry_recorded` searched every collider of the world for each hit zone. It goes by the body's own list.
2. With `netcode.cover_grace_ms` on, a car with its middle behind a pillar could not be hit at its bonnet, as the rule looks at the middle of a collider. A networked vehicle is never in cover (`a_car_with_its_middle_in_cover_is_hit_at_its_bonnet`, rifle and rocket).
3. A client puts nobody on a seat who has no gameplay components yet.
4. Networked vehicles no longer block sight for anti-cheat's visibility culling, which errs on the side of showing. The anti-cheat spec says so.
5. Tests: half-tick views over a seam, a passenger and a pawn that nobody owns, a hull that stops a shot at somebody behind it, a rocket at a vehicle.

**Not checked by the review.** Boats, trailers, vehicles with child colliders.

## GAME-78

How the conditions are met, as the author states it:

1. to 3. GAME-80; `ShotPasses` goes by `HitZoneCollider.owner` and by `RidePhase::Seated`.
4. `ShootArc::holds`, the same on both sides, in the mount's frame.
5. `SeenFrom`, a ring of 32 ticks on the client's own pawn.
6. A predicate; past the filter's four bodies, each body along the way is swept by itself.
7. The shoulder probe and the camera pass the same bodies.
8. `ProjectileShot::passes`.
9. `HitTrace::through`, in late records too. More than the vehicle and seven others gives no trace to sample.
10. By `Owner`. A driver whose client does not predict the vehicle predicts no shots; the server cannot know that and fires them.
11. `Seated::enter` and `Seated::leave` around the weapon's step.
12. `eye_is_cut_off`. Bodies that a server rewinds do not cut it off, as a client has them elsewhere.
13. `NetSeat::safe` ends on a seat that may shoot, with the trigger let go.
14. `tests/seats.rs` and `tests/seat_shots.rs`. The wheel is left for a passenger's seat at 15 m/s, not at 30.

Beyond the ruling: no melee from a vehicle's seat; a weapon that is not the one in hand ends its burst there. Filed: GAME-81, projectiles with the vehicle's speed (answer F).

**Code review.** Decision Maker (delegated), 2026-12-27, by reading: **approved with fixes, no second review.** All are made:

1. A co-rider who had just got out was shot where they had sat: `Riding` is gone, and the rewound view still has them there. `LeftSeat` and `ShotPasses::seen`; amends condition 3. Test: `a_shot_passes_who_has_just_jumped_out`, rifle and rocket. It fails without the change.
2. `colliders_of` searched every collider, each tick for each armed passenger. It goes by the body's own list, and the server poses nothing without a trigger, an aim or a burst.
3. `through` walked every entity. It asks for those who ride.
4. A server's bot on something that is not networked goes by its seat's rule as well.
5. A test for what anti-cheat passes over: `what_a_shot_from_a_seat_went_through_does_not_block`.
6. The place that shots leave from: at most two of a test's shots over 5 cm apart, and none over 1 m.
7. The guide says where `may_shoot` differs online.

Accepted: a driver whose client cannot predict the vehicle (amends condition 10; in the guide), and no trace with more than eight on board, which is counted now.

**Not checked by the review.** Vehicles with several colliders, boats, trailers, worlds split into regions, replays.

**How it goes in.** Decision Maker (delegated), 2026-12-27, replacing answer G's order: GAME-80, GAME-78 and GAME-81 may go in as one pull request, once, on the grounds of GAME-73's exception. It holds four commits (GAME-80; GAME-78 offline; GAME-78 online; GAME-81, added the same day before the merge check began), each of which builds and passes its crates' tests, and goes in with a merge commit, never squashed. A revert goes newest first. If the check finds a fault in GAME-81 alone that is not quickly fixed, that commit is dropped.
