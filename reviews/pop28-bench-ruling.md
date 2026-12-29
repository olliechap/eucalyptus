# POP-28: what bench_traffic_vehicles measures (2026-12-29)

Decision Maker (delegated by the project owner). Read: the uncommitted POP-28 in the worktree. I ran nothing; the
numbers are the coordinator's.

**Ruling: (a). `bench_traffic_vehicles` runs with `max_bodies` 0 and stays compared with 0.117 ms, within 5 %. The cost
of bodies belongs to `bench_traffic_bodies` alone. No exception to the 5 % rule is needed.**

- **Why.** The bench has meant "signals, cars, paths and tiers" since POP-13. At 0.1139 to 0.1157 ms that has not become
  dearer. `bench_traffic_bodies` times the whole tick of both towns, so it holds the 0.008 ms that population loses
  beside the bodies. A second record would count them twice, and (b) would move the mark a second time in two packages.
- **The drawback.** After the record, `bench_traffic_vehicles` puts `max_bodies` back to 64, lets the bodies come, and
  prints population's tick as a game has it. Printed, not recorded. It asserts `bodies() == 0` while it records.
- **Write down** in the build spec's "Built": 0.122 to 0.129 ms with the default 64, 0.114 to 0.118 before; 0.75 %
  more instructions; that the memory cache is the rest is inferred, not measured. The module spec's row gets "without
  bodies". POP-29 is compared in the same way.
- **The new budget row is tighter than I approved.** My estimate was several times too high, and a limit eleven times
  the measured value would catch nothing. `bench_traffic_bodies`: **target 0.06 ms, limit 0.12 ms** (0.00006 and
  0.00012 s in the baseline entry), "about 30 of 150 cars". This replaces 0.2 and 0.4 in `next6-ruling.md`. If the
  spread of the record does not fit under the target, send me the numbers.

## The rest

- **Looking every second tick is accepted.** That is 60 bodies a second. As I read it, every fourth fails only while a
  town full of cars gets its first bodies: two a look are then 30 a second. No car waits for its turn otherwise.
- **The followed body with its centre of mass is accepted**, for network clients too: the server sends the velocity of
  the centre of mass, so a body without it was wrong there as well. Conditions: all vehicle tests of `euc_gameplay_net`
  and `tests/external.rs` of `euc_vehicles` pass with their limits as they are. If one fails, send me the number. Say it
  in the vehicles spec, for it changes more than traffic.
- **Two sources in the bench are accepted.** Write them into the spec's text.
- **25 m/s is a limit.** Write: "At 20 m/s somebody in the way is pushed; at 25 m/s the car goes through them." It
  replaces "about 23 m/s", which was arithmetic. It concerns only those whom the game does not name in `RoadUsers`, or
  who come too late for the car to brake.
