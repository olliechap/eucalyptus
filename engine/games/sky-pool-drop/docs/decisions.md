# Decisions

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

| Date | Decision | Why |
|---|---|---|
| 2026-10-16 | Four rounds jump from three different heights: the lower tie-in (13 m drop), the upper tie-in and core roof (29 m) and the jib (43 m) | Each round is higher and windier, and the jump read grows with it |
| 2026-10-16 | Checkpoint at the top of each tier's ladder; a slab respawns there in under 3 s | "Land it or slab it" needs fast retries; phase 2 asks for checkpoints at each tier and a 3 s restart |
| 2026-10-16 | Falling off a beam is not a failure | The hands are honest: a fall is a jump you did not plan, and you can still steer for the water |
| 2026-10-16 | Score out of ten from line, speed and tilt; 9.5 and up is a ten | A clean landing is the score; the three parts can each be read and practised |
| 2026-10-16 | The day rounds have a crowd of three, the night run about twenty-four | Behaviour S scores landings in every round; the night run's party is the payoff |
| 2026-10-16 | Lachie's line is a subtitle | Dialogue is limited to the call and his one line, and no voice is approved yet |
| 2026-10-16 | Third-party content is CC0 only (fonts SIL OFL 1.1), listed in `content/CREDITS.md` | It ships in the game and the repo; the list keeps provenance, and OFL fonts ship with their licence |
