# WTHR-06 review: the server's weather on every client (2026-12-28)

Decision Maker (delegated by the project owner). Read: `95aa883b` on `net-weather` against `reviews/next2-ruling.md`,
with replication's send path and the wetness model beside it. Nothing was built or run: every figure below that is not
arithmetic is the Built note's.

**Ruling: not yet. The design is right, and so are all the things that go beyond the ruling. Six faults in the code and
some stale text must be fixed first. Each fix is small. With them and their tests in, it can go in at `review`
without coming back to me, unless a fix needs another shape than the one described.**

## Must change

**1. A region can stay behind for a long time after a hold ends.** Two orders of events do it.

- **The decision comes due while the pop is on its way.** The server pops at game time T. A region under the hold is
  due at T + 2. Nothing was parked on the server, so nothing is touched, and it decides by itself. The client still
  has the hold at T + 2 and parks the region. Then `set_overrides` arrives and frees nothing, by design. The region
  keeps its old weather until its turn: up to 32 s at 256 regions, 21 minutes at 10,240 with the default clock. A
  client whose clock is ahead meets it as well. At 60 ms and 120 times real time the window is 7 game seconds. With a
  dwell of 2 to 6 hours, about one world-wide hold in eight ends with a region stuck, at 256 regions.
- **The chain comes a tick before the authored part.** Both go on `events`, which is ordered, and by net id. If a
  regions entity has the lower id and a lost packet parts them, the chain is parked again under a hold that is already
  over.

Fix both:
- `pop_override` touches every region that the popped hold covered and that no hold covers now, parked or not.
- `RegionsState` carries the low 32 bits of `authored_revision` at the time it was written. When the authored part
  changes, the client applies again the chains of each entity whose number is not older than that of the authored
  part, which carries it too. Compare with wrapping. If you find a simpler way that never decides from a chain older
  than the pop, take it.

Tests: a pop one game second before the region is due, over a late link; and the two components given to a client in
either order, a tick apart. Today's tests have the decision overdue by 10 minutes and by 2 hours, so they miss this.

**2. A new grid can keep the old one's fronts and overrides on every client for good.** `run_grid` sends the authored
part when the revision's number changed, or the fingerprint did. A game that makes a new grid for each match, from the
same description, and pushes one override into each has revision 1 both times. The second match's override is never
sent. Late joiners get the old one too. Even with another seed, up to a second passes before the fingerprint is looked
at, and new chains go out under the old one.

Fix: when `take_touched` gives every region, treat the grid as another one. `start` touches all, so a new grid always
shows itself. Work the fingerprint out then, and write everything. Test: the grid replaced by one of the same
description with one other override and one other front.

**3. Roofed ground starts again, and the clock steps back, when time slows.** Slack and limit are measured in the
client's present scale. At 120 a client may be 30 game seconds off and is left alone. The server then slows to 1. The
next message finds 30 s, over the limit of 5, and sets the clock, backwards if it was ahead. A set also reads
everything again and starts the ground under roofs anew. One lost packet at the change is enough: 100 ms is 12 game
seconds. `the_clock_follows` has a perfect link, so it cannot see this.

Setting the clock there is acceptable: at 1:1, waiting for 30 game seconds would take 30 real ones. Starting the ground
again is not. Fix: read everything again only for a new source, or when the set moves the clock further than
`REWIND_TOLERANCE_S` either way. For less, the grid keeps its chains, and they do not depend on the exact time. Apply
the authored part once more, so that the fronts stand right. Say in the spec and in the step's text that a clock may
step back a little when time slows. Test: from 120 to 1 with the client 20 game seconds ahead, and again behind: on time
within two messages, `off` still none, and the classes under roofs not started again.

**4. While it waits, a client shows weather of its own.** The ruling's D4 has it clear. `step` returns before `set_led`
until the authored part is there, and by then the grid has drawn its own first weather. A server without a grid leaves
it so for good: each client under another sky, at `ClockOnly`. When a server's grid goes away, the clients keep its
last weather.

Fix: the client side leads its grid from the first run on, and empties it when the server has none. Then the text of
`ClockOnly` is true. `begin` must no longer rest on `is_led` alone: a grid that the game puts in later still has to be
noticed. Test: clear in `Waiting` and in `ClockOnly`.

**5. A client can be stuck at `OtherGrid` with the right grid.** The fingerprint has the calendar of the grid's newest
update. A grid put in by a system that runs before `FOLLOW_WEATHER` has had no update, so it holds the default calendar.
In a world with another calendar the two differ, and `same_grid` is not asked again. Fix: `move_grid` before
`fingerprint` when following begins. Do the same on the server for a grid that has just been put in. Test: a calendar of
the game's own, and a grid put in by a system.

**6. The join with 10,240 regions was not measured at its worst.** The bench takes a server that is 120 ticks old, so no
chain has anything to catch up. In a real game a regions entity was written up to 1,280 s ago at the default clock,
which is 42 game hours, and the client then takes about five decisions for each region in the joining tick. At the
fastest clock the age is up to 73 hours. The 2.02 ms covers none of that.

Print the join again from a server that has gone round once, at 120 and at 1,440. Give the figures. If one is over
5 ms, spread it as the ruling says, or have more entities take their turn, so that none gets so old.

**7. Text that is not true.**

- **Module spec, wire form:** "Hard cap 2 KB a message with 32 fronts". The code's own bound is 20,699 bits, 2.6 KB:
  32 fronts that each have a profile of their own, and 16 overrides. I accept that size, since it is rare and sent
  once. Correct the wire form, the size row and the acceptance line, which says "each message under 2 KB".
- **Module spec, still describing what was replaced:** the clock paragraph ("corrected at 1 Hz"); `env.snapshot_hz` in
  the CVar table ("Plus an immediate send on ... strike"); "Replication registration of the snapshot resource"; the
  anti-pattern "Corrections blend (2 s clock, 10 s intensity)"; the risk "blended corrections"; "Human review
  required", whose accepted layout this ruling replaced; ENV-D4, which still says wetness is a pure function; ENV-D5.
  For the two decisions add "changed by `reviews/next2-ruling.md`" with what holds now. Do not delete them.
- **`environment.md`:** seven places still name `EnvironmentSnapshot`. Where it is that module's own extracted copy,
  say so once, since the type it pointed to is gone. The line that calls it time-weather's has to change.
- **Build spec, Built:** it says that the client reads everything again because messages can come in either order.
  That is so only after a set clock. Bring it in line with fix 1. Its "bit for bit" is right for kind, count and next
  decision; the module spec's acceptance line should say the same and not "the same regions, bit for bit".
- **Build spec, Built:** "10,240 regions at the fastest clock take 6 a turn". `per_turn` gives 7: 1,280 entities in
  210 turns is 6.1, rounded up.
- **Guide:** show the client's `install` too. It is the line that a reader will get wrong.

## What you asked

**1. Order in a tick.** Weather's tick, then publishing or following in the schedule, is right. A change made after the
publisher ran goes with the next tick, and its mark is kept. Taking the authored part first and then the chains is right
within a tick. Between ticks:

| Arrives first | What a client shows |
|---|---|
| Authored part, chain later (a pop) | The region's old weather for those ticks. Right after that |
| Chain, authored part later (a pop) | Stuck until the region's turn: fault 1 |
| Regions, clock later (a jump) | The look at the start of its ramp, then all is read again. Right |
| Clock, regions later (a jump) | Old chains brought on, then the new ones. Right |
| Regions, authored part later (a join) | Nothing until the authored part, then all. Right, with fault 4 fixed |

A hold that is pushed has the mirrored race, a client one decision ahead. It does no harm: the override hides it, and
the pop mends it once fix 1 is in.

**2. Did a number of an un-led grid move? No.** I followed each changed line of `update`, `start`, `decide`,
`move_fronts`, `pop_override` and `set_region`. With `led` false they draw, compare and drop as before. What is new only
marks. **A quiet tick writes nothing:** the server goes on only for a turn, a touch, a revision, or a clock that was
changed, and `write` leaves an equal value alone. A client returns before it takes the grid out. `take_touched` walks
one flag a region each tick, which is fine.

**3. Beyond the ruling: all accepted.**

- **`ground_at_s` and `set_region_from`.** Right, and a gap in my ruling: ground from up to an hour ago would be
  wrong. The model holds every value in range, so four long steps are safe. They use today's weather for the whole
  stretch, and the turn mends what that gets wrong.
- **`skip_to`.** Needed, or a set clock would integrate the jump.
- **`wetness_drivers`.** One rule in one place. Better than a second copy.
- **Derived wrappers around a hand-written state.** As `NetJournal` does it.
- **More entities a turn.** Right: without it a big fast world falls past `CATCH_UP_LIMIT_S`. Fix 6 may want more
  still.
- **`snapshot_hz`.** Right: it refuses what the engine cannot use, like the readers beside it.
- **`set_led(true)` empties the grid.** Right, and it serves fault 4.

**4. Damaged and hostile messages.** No panic and no endless loop that I can find. Counts are checked before they
index. Numbers that are not finite, too large, or negative where they may not be are refused. An id outside the grid
is dropped. The catch-up is bounded by `CATCH_UP_LIMIT_S` and the climate's least dwell. `ground` is reached with
`get_mut`. One gap, optional below: a look may hold numbers that are finite and absurd.

**5. The documents.** The settings file, `replication.md`, `progress.md` and `what-to-use.md` are true to the code. The
module spec, `environment.md` and the guide need what 7 lists.

**The slow test: yes, make it smaller.** 45 s in every run is too much for one rule. Test `per_turn` by itself over a
table of sizes, scales and rates: the time to get round is within half the limit. Then two turns of the big world,
about 130 ticks: exactly the next seven entities change each time. Nothing is lost by it.

## Optional

- Hold a look that arrives to the ranges that `WeatherState::cleaned` has, and its factors to something sane. For what
  an honest server sends it changes nothing. For a damaged replay it keeps fog of 1e9 out of the renderer.
- `at_rest` leaves out a ramp that is over on the server. A client that is behind skips the end of it. A margin of the
  slack, `CLOCK_SLACK_S` times the scale, would take that away.
- Run `the_clock_follows` over a bad link as well.

## Status

- WTHR-06 stays at `review`, after the fixes too. Add each fix's control to the list in **Built**: the mistake put back,
  and the test that fails.
- The bench figures are a container's, and the note says so. That is honest. The reference runner has yet to give
  `bench_snapshot`.
- Nothing protected changed, by the commit's list of files.
- GAME-79 may start now. It uses only the server side, and none of the fixes changes how that is installed.
