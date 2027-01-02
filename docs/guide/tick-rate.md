# The server's tick rate

How do I run an online game's server at 30 ticks a second, and when should I?

A server simulates 60 times a second. At 30 it does half as many ticks, so it has more room for a large crowd.

| | 60 Hz (the default) | 30 Hz |
|---|---|---|
| A server with 100 players in one place (four-core cloud machine) | 6.4 ms a tick, 384 ms of each second | 7.0 ms a tick, 211 ms of each second |
| Updates the send budget puts off, each player and tick | 120 | 9 |
| From each player | 4.4 KB/s | 2.2 KB/s |
| A press reaches the server's simulation | the trip, and about 45 ms | about 30 ms later than that |
| Other players are drawn | the trip, and about 30 ms, back | 25 to 45 ms further back than that |

A player's own moves and shots still show at once at either rate. What gets later is what players see of each other, and how
far back the server looks for a shot: a player can be hit a little longer after stepping behind a wall. So keep 60 for a few
players, and for fast duels. Take 30 when the crowd matters more than the last hundredth of a second, or when the
server can't keep up at 60.

## Set the rate

The rate belongs to the match, and both sides run at it. Set it in these places, all from one constant:

```rust
const TICK_HZ: u32 = 30;                                    // 30 or 60

// The server and the client:
let app = AppDesc { tick_rate: TICK_HZ, ..AppDesc::default() };
let physics = PhysicsWorldDesc { tick_hz: TICK_HZ, ..PhysicsWorldDesc::default() };
let netcode = NetcodeConfig::at_tick_hz(TICK_HZ);

// The server's endpoint too:
endpoint_desc.config.server_tick_hz = TICK_HZ;              // room for what arrives in a tick

// And its anti-cheat, where it has one:
let anticheat = AntiCheatServerConfig::from_settings(match_id, TICK_HZ, settings, accepted);
```

A server or client where these differ doesn't start, and the error names the two.

## When a client runs at another rate

A client whose world runs at another rate than the server's is refused when it connects.
`ReplicationClient::setting_mismatch` then names `physics.tick_hz` with both values, and
`ReplicationClient::server_tick_rate` gives the server's rate. To join servers of both rates, make the client's world from
that number and connect again with a fresh token. If you know the rate before (from your own match or server list), make the
world at it in the first place.

## Write a game that doesn't mind

- Give times in seconds and turn them into ticks with the clock (`GameplayClock::ticks_for`), never as a number of ticks.
- A swing whose hit window is shorter than a tick still gets one tick, at either rate.
- A weapon that fires faster than the server ticks fires several shots in a tick.
- Cars have not been tried at 30: `vehicles.substeps` is per tick and its default suits 60 Hz. Test yours, and raise it if they shake.
- Motorbikes need 60: at 30 they lean too far and fall when braking in a turn.
- Use `Setup { tick_hz: 30, .. }` in the harness of `euc_gameplay_net` to run a test at it.
