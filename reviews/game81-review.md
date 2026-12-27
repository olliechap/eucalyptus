# GAME-81 Projectiles with the vehicle's velocity: code review

Decision Maker (delegated), 2026-12-27, by reading: **approved with fixes, no second review.** All are made:

1. A vehicle's sent velocity is its centre of mass's, and the recorded poses give its origin's. Both sides take the origin's now. Measured apart: 0.13 m/s before, 0.08 m/s after, with a car whose centre of mass is further out.
2. A speed above 250 m/s was the sign of a vehicle that was put elsewhere, which misses short moves. The rewind record knows (`RewindBuffer::put_at`). Without it, a car put 2 m aside gives a rocket 120 m/s: `a_passengers_rockets_have_no_velocity_from_a_car_put_elsewhere`.
3. `inherits` is refused outside 0 to 1.
4. This record.

**Accepted.** 0 as the default, so that shots go where the reticle is. The velocity from two recorded poses, which matches the client's blend. No running on past the newest state on the client.

**How it goes in.** As the fourth commit of PR 1202, with GAME-80 and GAME-78 (`reviews/game78-ruling.md`).

**Not checked by the review.** Worlds split into regions, boats, kinematic vehicles, degraded views, how often predicted projectiles are corrected.
