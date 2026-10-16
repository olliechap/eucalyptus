# Loop

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

## A round

1. **Start** at the crane's base, in the hoist cage. Press Interact and the hoist clanks up the mast to the round's landing. The camera opens up as you rise. After a round has been landed once, holding Interact runs the hoist at double speed.
2. **Climb** the mast ladder from the landing to the tier's platform at 1.5 m/s. Stamina drains while climbing; empty means Troy hangs until a quarter of it is back.
3. **Checkpoint** at the top of the ladder. A slab respawns you here.
4. **Walk out** along the round's beam (a tie-in strut in tiers one and two, the main jib in tier three and the night run) with the wind pushing sideways. Crouch to halve the push. Walking off the side is not a failure: you are falling, and you can still steer for the water.
5. **Jump** whenever you choose. The camera opens so the pool and the slab are both in frame.
6. **Fall and steer.** Steer the drift, hold Jump to tuck (fall faster, drift less), hold Crouch to spread (fall slower, steer harder).
7. **Land.** In the water: splash, the crowd holds up their cards, the score card shows the score and why. Anywhere else: thud, dust, a short fade, and you are back at the checkpoint within three seconds.

## Rounds and progress

Landing a round (any score) unlocks the next. Rounds can be replayed from round select for a better score. The game is finished when you land the night run. Best score per round is saved.

## Score

The deck scores out of ten, to one decimal: 10, less up to 4 for distance from the pool's centre line, up to 3 for horizontal speed at entry, and up to 3 for body tilt from upright at entry. 9.5 or more is a ten. On the night run a ten gets the crowd's "TEN!" call.
