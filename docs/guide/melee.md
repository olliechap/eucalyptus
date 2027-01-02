# Stabs and swings

How do I make a knife, a sword or a club, and have it hit what the player sees online?

A melee weapon is a weapon def whose delivery is `Melee`. It fires, belongs to a slot, takes skills and damage, and is
networked as a gun is.

```ron
(
    name: "knife",
    fire_mode: Single,
    rpm: 90.0,
    delivery: Melee(
        reach_m: 1.8,            // from the eye, along the look
        radius_m: 0.2,           // how wide the blade sweeps
        swing_secs: 0.4,
        window_s: (0.08, 0.16),  // when in the swing it can hit
        max_targets: 1,          // 1 to 16; 4 when left out
    ),
    damage: (base: 50.0, damage_type: "Damage.Stab", falloff: [], impulse: 0.0),
    mag_size: 1,
    reload_secs: 0.0,
)
```

- **A press starts a swing.** Holding the button does not start the next.
- **Who it hits.** While the window is open a ball is swept from the eye along the look, every tick. Each
  target is hit once a swing, nearest first. `max_targets: 1` is a stab that stops in the first; a larger number goes
  on through a crowd. A wall, or anything that takes no damage, stops the blade for that tick; while the
  window is open the next tick tries again.
  A window shorter than a tick, or with both times the same, is open for one tick.
- **The animation can time it.** With `melee.open` and `melee.close` notifies on the swing's clip, those open and
  close the window and `window_s` is not used.
- **An over-the-shoulder camera** looks past the shoulder, and the blade still goes along the look from the eye. At a
  metre that is a hand's width or more to the side of the reticle, so give the blade some radius.

## Online

There is nothing to add beside `make_networked_weapon`. The server sweeps the blade through the world as the attacker's own
screen showed it, so a stab at somebody running past hits them with a slow connection too. It looks back no further than
`netcode.server_rewind_ms`, and somebody who has been behind a wall for longer than `netcode.cover_grace_ms` is not hurt.

Play the sound and the blood from the client's own guess, and the hit marker from the server's answer:

```rust
// On the attacker's client, the moment the blade meets something. It hurt nobody yet.
for hit in world.read_events::<ShotImpact>() {
    if let Some(met) = hit.hit.entity { thud(met, hit.hit.position); }
}
// About a round trip later: the server says whether it counted.
if let Some(inbox) = world.resource_mut::<HitConfirmInbox>() {
    for confirm in inbox.drain() { if confirm.hits > 0 { hit_marker(); } }
}
```

The two agree nearly always between people with room to move. In a tight crush, where players push each other about, about one
hit in seven that was shown does not count, so never take health off on a client.

## Not built yet

Blades that follow the animated weapon through the air, blocks and parries, and swings from a vehicle's seat.
