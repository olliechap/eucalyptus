# LGT-72, a world's lamps at run time: review (2026-12-31)

From the Decision Maker, delegated by the project owner. Read: `git diff lines..lamps` at `a942154d` in
`/home/claude/pop31`: `lamps.rs`, all tests, `room_of`, the cook, the texts and the pictures. Nothing of the engine
was built or run.

**Verdict: approved, with two small changes (S1, S2). No second look is needed if they are done as written.** After
them the merge check, then a pull request of its own, after LGT-70's.

## Against the ruling

All eleven decisions are met. Three places I read closely, because a mistake there would not show in a picture:
- **A cell that goes and comes back between two syncs.** The old lamps' keys wait in `gone` and are removed before
  anything is set, and the new lamps start as not set. So neither an old lamp stays nor a new one is lost.
- **The index.** It is taken from the payload before area lamps are left out, so it is the bake's index.
- **The room.** `room_of` is the cook's rule unchanged. Only rooms that the cell hosts are asked, which gives the
  cook's answer.

## Your five points

1. **`sync` keeps what lighting has: right.** 0.03 ms is well under the aim. It still asks lighting for each lamp, so
   `clear_lights` heals itself.
2. **3.1 % over: right, and your reason holds.** I worked out the highlight for the default material (roughness 0.6)
   in that view: about 3 % of the diffuse light. So the lamp itself is right, and the line stays at 5 %.
3. **`flags: 1`: a package, not a warning.** An object that stops light in the bake and not in the game is wrong by
   default, and nobody guesses a bit in a number. A warning would be printed for nearly every world. I decide the
   default: an object casts a shadow when `flags` is left out, and `flags: 0` turns it off. That changes what every
   world cooks and draws, so it is not for this pull request. File WPART-51 with the text below. The guide's line
   stays until then.
4. **"An area lamp set too" not tried in the gate: accepted.** The gate's world has no area lamp, so the control would
   only have tested the test. `an_area_lamp_is_left_to_the_bake` holds it, on every tick.
5. **`Deactivating` keeps its lamps until told: right.** The walls stay as long, so the light has something to fall
   on.

## Pictures

The gate's room looks the same with `WorldLamps` as with the lamp set by hand, down to the table's shadow, and with
the scale at 0 only the direct light is gone. The room next door is plainly lit through the wall without a map and
black with one. The leak agrees with a sum by hand: 5.2 m from the lamp a white wall has 0.54 nits, and you measured
0.52.

## Changes

**S1. A comment on the wrong test.** In `static_lighting.rs` the line "The payload's bytes field by field, as the head
of this file lays them out." now stands over `a_light_is_in_the_smallest_room_round_it`. Move it back over
`the_bytes_are_the_layouts`.

**S2. The build spec.** Three lines under **Built** and **By hand** are 121 and 122 characters long; wrap them. File
WPART-51 in the world partition's build spec:

```markdown
### WPART-51 An object of a world file casts a shadow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | LGT-72 | todo |

**Scope.** Outline, filed by `reviews/lgt72-review.md`. In a world file an object casts a shadow only with `flags: 1`,
but the light bake counts every object. A room made without the flag lets a lamp or the sun through its walls while
the game runs. Decided: `flags` is 1 (`FLAG_CAST_SHADOW`) when it is left out; `flags: 0` turns the shadow off. To do:
the default in `world_command.rs` and its text; the tests and goldens that cook a world without the field; the guide's
line on `flags`; and a line in the change notes that says that a world must be cooked again and what it then draws. To
settle: whether the ground, as a very large caster, costs the shadow maps anything that shows; measure it.
```

## Note

- N1. `nearest` also finds a lamp whose room is not active. That is what a game wants when a shot goes through a
  window, and `WorldLamp::live` says the rest. Nothing to do.

## What next

S1, S2, the merge check, the pull request; then LGT-73 by `lgt73-ruling.md`, then WPART-51, then LGT-71.

## Not checked

Every figure, control and test result is yours. I saw no run in the browser and none on a real graphics card.
