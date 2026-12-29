# POP-22 and the POP-16 fault F1: review (2026-12-28)

Decision Maker (delegated by the project owner). Read: `0721ec18` and `355222d4`, their diff from `7e640d3b`, and the
two strips of pictures. Nothing was built or run. Numbers are the builder's.

**Ruling: F1 passes. POP-22 passes once one thing is done: a rare lock between two cars of one arm (M1). No second
look is needed if its test comes out as told. The safety argument holds, with your change to it. No protected edit.**

## Must be done

**M1. Two lanes of one arm that join can still lock the junction.** The proof says a car waits only for cars that
crossed before it. The join rule breaks that for cars of *one* arm: there the one further from the join still follows
the nearer one, also when the nearer one has a stop inside. Take one arm with two lanes that join one lane behind the
junction, and a car X that crosses both ways:
1. A crosses its line, on the first lane, and is slow, or is slowed down by the street ahead.
2. X crosses its line after A. It must wait inside for A.
3. C crosses its line after X, on the second lane beside A. It must wait inside for X. It stands nearer to the join
   than A.
4. A is further from the join, so it follows C, and stops.

A waits for C, C for X, X for A. Nobody inside draws another way and nobody has patience there, so it is for ever. It
needs an odd moment, and no town test has it: the grid has few such joins. Before POP-22 it could not happen, since C
was never let in while X was inside. I found it by reading; I have not seen it happen.

*Fix, at the line and not inside.* In `gives_way`, before a stop is noted for X: if a car of C's own arm, from another
lane, that goes to the same lane (`claim.to`) is inside and crossed before X, C is held. When A or X is gone C may go.
Nothing can turn up later that brings the ring back, because no new car that conflicts with C can cross once C has
been let in. Do not change the join rule instead: a car of one's own arm has nothing else that keeps it apart at the
join.

*Test*: `two_that_join_wait_for_the_one_between`, a unit test like `a_car_that_waits_inside_is_not_followed`: an arm
of two lanes that join, A 3 m over its line, X over its line one tick later on a way that crosses both, C standing at
its line. C is held while A and X are both inside, and all three are through in 30 s. *By hand*: without the rule C is
not held. If you can also show the lock itself, by setting C inside by hand, say so in "Built"; I do not ask for it.

Then the towns, the touch tests and `bench_minimal_traffic` once more.

## The safety argument, checked

I went through it from the code.
- *Two that are both before their lines*: at most one is let in, as in POP-16. A claim of a car that has not crossed
  holds fully (`claim.inside` is none).
- *One that crossed, one that asks*: the later one gets its stop in the tick in which it is let in, and from
  `keep_clear` in every tick after it can no longer stop at its line. There is no tick without it.
- *A new car it must wait for* cannot turn up once it has been let in: that car would have had a claim, or been held
  by one.
- *The stop itself*: the cap is that of a car that brakes at 3 m/s², and `MAX_DECEL_MPS2` is 8, so a tick's rounding
  is caught up. The half metre is far more than that rounding.
- *The rear* only moves forward, so a place that has been passed stays passed.
- *Who was first* is noted in `advance`, and goes with the connector into `covers`. Right also for a car that passes a
  line and a whole connector in one tick.
- *Following across arms*: of two cars of different arms that join, the later one always has a stop, since such ways
  never part. So dropping cars with a stop loses nothing.

## The five points

**1. The spare distance only for a car that was held: approved.** Your argument is right. A car that asks, was not
held and is not in has `to_line_m >= stopping_m(v)`, by the definition of `is_in`. The stop is `to_line_m + start -
0.5`, and a start of half a metre or less is refused before that, so the stop is further off than the line. The one
case where `is_in` is false although the car is too near is a car that was held in the last tick, and that is just the
one from which you still ask the spare distance. My rule was too strict for a car that is moving.

**2. The control with 3 m: enough.** The margin is 1.2 m between a body of 1.8 m and the distance of 3 m, half a metre
of slack, and up to a cut of 0.9 m. So 3 m is about where it runs out, and 4 m touches, as it should.
`wherever_the_first_one_stops_it_is_not_hit` is a better test than the one I asked for. That no town fails without the
stop means that the guess is good, not that the stop is not needed.

**3. The join rule tested by hand-set state: accepted.** The unit test is the right place.

**4. `standing_inside` counts fronts: accepted.** That is what the number is for: cars that the guess made wait. A car
with its nose in the street and its tail in the junction is a matter of room. The comment says so.

**5. Pictures: approved.** At the middle junction two or three vehicles are now on the move in most frames, and the
next one starts while the lorry is still leaving (1920). At the light the turner goes close behind the last oncoming
car (2160 to 2280), and more get through in one green than before. Nobody looks as if about to be hit.

## The numbers

- 1.32 times without lights and 1.16 with them; the least and the longest stand are better in every row but one (250
  cars with lights, 97 s and not 93). That is well over the gate.
- F1 alone gave 8 % and took the longest stand from 158 to 33 s. It was a real fault, and mine to have found in the
  POP-16 review.
- S2 stays out: it helps with lights and costs without. That is settled now.
- Benches: accepted, no baseline changes. The two high single ticks (1.06 and 1.57 ms) came once each and the
  allocation test is clean, so I take them for the machine. When you measure again after M1, run each bench three
  times. If one comes back, find it before the merge.

## Small, no need to wait for them

- `two_arms_at_once_move_more` still asks for 1.2 with turns drawn; it is 1.51 now. Ask for 1.4, so that the gain
  cannot get lost.
- Some lines in the module spec and "Built" are over 120 characters. Wrap the ones this package wrote.
- Add to the limits: a car beside another one that joins its lane waits at its line while a third is between them (M1).

## Before the merge

M1 and what it asks to run again, the rebase onto main, then the pre-merge check on the whole branch. After the
rebase, compare the hashes or the town numbers with those before it: 3,712 and 2,141, or what M1 makes of them. If
they differ, something from main reached the traffic. Statuses stay `review`; a person sets `done`. File this as
`reviews/pop22-review.md`.

## What I did not check

I ran nothing. M1 is an argument from the code. I did not read `AGENT.md` or the three whole frames, and I did not
review the other packages of the joint PR here; their own reviews stand.
