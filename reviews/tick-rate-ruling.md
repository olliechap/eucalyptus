# A server at 30 Hz: ruling

Decision Maker (delegated), 2027-01-02. Covers NETC-64 and TRAN-54: **accepted with changes**. From reading the code; no
builds or engine tests were run by the ruling, and the figures are the author's. This is the reviewer's sign-off for both.

1. **The windows: accepted.** The input buffer and interpolation part of a view's age is counted in ticks, so equal
   milliseconds serve shorter round trips at 30 Hz, and three ticks match that. The formula beats asking games to raise the
   settings: `netcode.max_rewind_ms` is at its maximum by default. `physics.rewind_ticks` (48) covers the 14 needed.
   `netcode.cover_grace_ms` keeps its meaning. Late claims change verdicts, never damage. The cost: a target can be hit 83 ms
   later, and since a client that delays its acks raises its own measured ceiling, the window is the last bound on it.
   - Required: say in both settings' help and in the spec's table that 30 Hz adds three ticks; state the delayed-ack case in the WP.
   - Optional: print the real window in the error about `physics.rewind_ticks`, and name it in `visibility.rs`.
2. **The fire bucket: accepted.** The server's weapon step enforces the cooldown, so a client cannot spend the room. One shot
   and a tick's shots is the exact bound. At 60 Hz nothing changes up to 3,600 rpm. Optional: 30 in `tests/fire_bucket.rs`.
3. **The swing's window: accepted, at 60 Hz too.** Required: say that a window with equal times now hits for one tick.
4. **`server_tick_hz` and the refusal: accepted.** Failing at start with the fix named beats dropping datagrams in silence.
5. **Missed by the author.**
   - Required: nothing compared `AntiCheatServerConfig::tick_rate` with the kernel's. Left at 60 on a 30 Hz server, honest players
     measure at twice their speed. Refuse it in `install`, with a test, and add it to the guide.
   - Required: out-of-date help of `net.io_threads` and `online.small_mode_cap`; a doc comment that moved to the wrong test.
   - Optional: scale `AXIS_DECAY`, which is per tick. `BLOCKED_TICKS` (bots) becomes 1.5 s for 0.75.
   - Unsure: cars integrate at half the rate at 30 Hz. Test one, or say in the guide that they are untested.
6. **The known limit may ship.** 2.3% of claims too old, at the edge of the promised round trip under burst loss. Those shots are
   traced at the window's oldest tick, so the error favours the target. Do not widen the window for it. Optional: hold the
   test to one in twenty.

No second review is needed unless the window formula changes.

**Done by the author:** every required change, and the optional ones except `BLOCKED_TICKS` and a count of the soak's too-old
claims after its first ten seconds. Cars at 30 Hz are named as untested in the guide.
