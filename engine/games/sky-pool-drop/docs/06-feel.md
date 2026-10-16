# Feel

Status: Decided

Decided by Claude on 2026-10-16. Ollie, the project owner, handed every game decision for *Sky Pool Drop* to Claude. The source is [phase 2](../../../../docs/game-engine/roadmap/phase-2-sky-pool.md); this design fills what that page leaves open. It does not touch the bible in `docs/game/`, which stays Open.

## Camera

- **On foot, on the ladder and on the mast**: the follow camera from the phase page: 3.2 m behind, 0.55 m off the right shoulder, no rotational lag. The player orbits it freely; it never fights the stick.
- **On a beam**: it opens to 6.0 m behind and 1.5 m up, field of view 70° to 78°, so the pool and the drop are both in frame. It blends in over 0.6 s when Troy steps onto a beam.
- **In the fall**: it sits above and behind Troy, pitched down 50°, so the pool is always readable. It leads the drift slightly.
- **First person** is an option in settings, not the default.
- **The camera beat** at the top of tier three: a 4 s move from the slewing platform that shows the jib, the pool far below, the street and Neon Dirt's glow to the south, then hands back. It plays once; Jump skips it.

## Response

- Input to first motion 67 ms at most, 50 ms target at 60 fps.
- No move locks out input except the 0.4 s landing fade.
- Stopping the stick stops Troy within 0.1 s on footing.

## Wind you can feel

Wind speed drives the wind bed's volume and filter, a low rumble on the pad during gusts, a little camera sway on beams (never on the ladder), and Troy's loose clothes. A gust is announced by a rising whistle 0.5 s before it pushes.

## Landings you can feel

Water: a bright splash, a soft rumble, the crowd cheer, the score card. Slab: a dull thud, a hard short rumble, dust, the fade.
