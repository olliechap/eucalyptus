# World

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

One scene, `skeleton-row`, built in the world editor. Metres, y up, x east, z south. A level is 3.2 m, so level forty's floor is at 128.0 m.

## Layout

| Piece | Where | Size and notes |
|---|---|---|
| Street | y = 0 | Runs north to south past both lots |
| Crane mast | x = 0, z = 0 | 2.2 m square lattice from the street to the slewing platform at 168 m; ladder inside, rest platforms every 9.6 m |
| Hoist | Mast's south face | Cage from the street to landings at 134.4 m (rounds one and two) and 147.2 m (three and night) |
| Slewing platform and cab | 168 m | Cab on the east side; a 3 m ladder up to the jib |
| Main jib | Along +x at 171 m | 62 m; the top chord is the walk; the trolley is parked at x = 32 (x = 36 on the night run) |
| Counter-jib | Along -x at 171 m | 22 m, counterweights at the end |
| Tower head | Above the mast | A-frame to 180 m with the jib pendants |
| Lot A | West of the mast | Bare frame to level eighteen (57.6 m), rebar on top |
| Sky Pool tower | x 14 to 44, z -15 to 15 | Bare frame to level thirty-nine, whose slab (124.8 m) covers the footprint |
| Lift core | x 14 to 20, z -4 to 4 | Concrete, roof at level forty-nine (156.8 m); a 1.2 m steel grating wraps it at level forty-four (140.8 m) |
| Lower tie-in | 140.8 m | Strut from the mast to the core's west face, 13 m |
| Upper tie-in | 156.8 m | Strut from the mast to the core roof, 13 m |
| Level forty deck | x 22 to 44, z -10 to 10 | Pale stone, 128.0 m |
| The pool | x 26 to 38, z -2.5 to 2.5 | 12 m by 5 m by 2.2 m deep; water at 127.7 m; infinity edge on the east side |
| Diving board | South edge of the deck at x = 32 | 3 m out over the drop |
| Lachie's unit | x 22 to 30, z 4 to 10 on the deck | No walls; furniture; the crowd gathers here |
| Neon Dirt | About 400 m south | A glowing sign and lit towers on the skyline |
| Skyline | All around | Instanced bare frames of several heights |

## Rounds on the map

| Round | Hoist to | Ladder to (checkpoint) | Walk | Jump from | Drop to water |
|---|---|---|---|---|---|
| Tier one | 134.4 m | 140.8 m, the lower tie-in | Lower tie-in, round the core's grating to its east side | Grating, x = 21.2 | 13 m, 5 to 17 m across |
| Tier two | 134.4 m | 156.8 m, the upper tie-in (22.4 m of ladder) | Upper tie-in and across the core roof | Roof's east edge, x = 20 | 29 m, 6 to 18 m across |
| Tier three | 147.2 m | 171 m, the jib root (23.8 m) | The jib to the trolley | Anywhere; above the pool at x = 32 | 43 m, straight down |
| Night run | 147.2 m | 171 m | The jib to the trolley at x = 36 | Anywhere | 43 m, slightly past the pool's centre |

The pool, the board and the slab are measured in the editor, and the traversal bot records the miss distance of every landing.

## The crowd

Day rounds: Lachie and two mates by the unit, holding score cards. Night run: about twenty-four people on the deck, milling on the deck's navmesh between the unit, the bar and the pool's edge, who turn to the pool when Troy jumps.
