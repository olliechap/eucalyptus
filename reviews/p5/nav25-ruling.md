# NAV-25 climb links and knock-offs: ruling (Decision Maker, delegated, 2026-12-23)

Delegated ruling for the owner, made by a Decision Maker subagent (an Opus model at high effort; its
exact version was not visible to the session that ran it). This is a record of what it decided,
condensed by the implementer, not its full text.

**Asked.** Game feedback: enemies cannot climb a wall and be shot off it. Links are straight slides,
which cut the corner of a tall wall, and only a teleport stops an agent half way.

1. **Scope.** NAV-25 (P5, M, depends on NAV-04 and NAV-24), its own pull request, `review`.
2. **Kind.** `Climb` takes the last code; custom kinds go up to 22 and a higher one is refused, not
   wrapped. `.mnav` version 3 still reads version 2. Climb has its own cost entry. Every filter
   allows climbs unless told not to; the docs say so.
3. **Lip.** `lip_m`, for climbs only. `NavLink::climb` sets the cost, so authored and baked climbs
   cost the same.
4. **Shape.** Climbs and ladders go in legs; other kinds slide exactly as before. The sideways offset
   on a climb is capped by the agent's and the link's radius and gone at the top; a ladder has none.
   Two faults that long climbs expose are fixed: a path or target that came in on a link changed the
   agent's state, and an agent could finish a link it was not on.
5. **Speed.** Per agent, outside the filter, on every leg, 0 to hold; negative and non-finite refused.
6. **`link_motion`.** The leg, what is left of it, and the way to face: at the wall when going up or
   down.
7. **Knock-off.** A climber falls to an end of its link, never to whatever mesh is under the wall's
   top. Off the top, the push picks the side, and the agent comes clear of the wall first. Jumps and
   custom kinds look for floor below. Upward pushes are ignored. The fall is exact at any tick rate.
   An agent on a given path keeps it if it lands where the link began, else gets `PathFailed`.
8. **Bake.** Climbs run as a second pass with spacing of their own that counts height; a tile's
   border grows to see past a wall on a tile line, with climbs on only. Fences on slopes can be
   crossed both ways. Eaves and tall openings refuse.
9. **Settings.** None. 10. **Left open** as in the work package. 11. **Gates** as in its tests.
