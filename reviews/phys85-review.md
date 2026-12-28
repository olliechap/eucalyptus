# PHYS-85 review: a height field without its file form (2026-12-28)

Decision Maker (delegated by the project owner). Read: `c008dd45` on `collider-field`, with the sources around it.
Nothing was built or run: every figure below is the Built note's.

**Ruling: right as built. PHYS-85 stays at `review`. One sentence must be added to its Built note. The claim about
the handles holds, as far as reading can show it. TERR-03's new activation note is honest, and with it the bar that
`reviews/terr03-addendum-ruling.md` put before TERR-03's `done` is met in the container.**

## Must change

1. **Say what the shared check now refuses in files.** `canonical` calls `check_height_field`, so `encode` and `decode`
   use the new bounds check too. A field whose `scale[1]` is 0 and whose highest step overflows gives infinity times
   0, which is not a number. The old box ignored that value and let the field through; the new check refuses it.
   Refusing is right, and no such field can be a real tile. But the note reads as if nothing changed for a batch read
   from bytes. Add to **Built**: "The check also refuses, in files too, a flat-scaled field (`scale[1]` of 0) whose
   steps overflow. It passed before."

The tests of the crates that depend on `euc_physics_format`, `euc_physics` and `euc_terrain` must have finished and
passed before the PR. You said they were running.

## What you asked

**Can the two paths differ beyond the handles? Not in what a game can see.** Both make the backend shape with
`field_shape`, from heights of the same formula. Holes and cell materials take the same form. The caps, the region
check and everything after the shapes are one piece of code. The contact form is made by the same function from the
same heights, once, and is found again by the shape's address. The test compares rays and moving bodies bit for bit,
on the corner of four regions too, which is the right test. Three harmless differences remain:

- `memory_bytes` counts the arrays and not a file, so its number is another. It is an estimate in both.
- When a batch has two faults at once, the other one may be named first. Each fault alone has the same words.
- The same ground put into one world once from bytes and once from values is no longer refused as a clash, because
  the handles differ. The world would hold it twice. Nothing in the engine does that. One sentence in the docs of
  `prepare_height_field` would help a game that might.

**Are the refusals complete? Yes.** Each check that decoding made is either still made or cannot matter here:

| Check of the file form | Now |
|---|---|
| Counts, array lengths, finite numbers, step, holes, spare bits, bounds | `check_height_field` |
| Cell and triangle caps, finite origin and world origin, region bounds | The shared code, as before |
| Sample limit of the decoder | It is the side limit squared, so the side limit covers it |
| 256 MiB a batch, parts and shapes a batch | One field at the side limit is about 67 MB, and there is one part |
| Lengths, padding, payload hash, canonical order | There are no bytes |
| Layer in range | The type holds it |

The shortcut for the bounds is right. The step is never negative, so the lowest and highest quantised heights give
the ends, whichever way `scale[1]` points.

**Does the hash cover everything, without ambiguity? Yes.**

- The surface hash has a kind byte that no other form uses, then rows, columns, scale, lowest height and step, all of
  fixed size, then exactly rows times columns heights. What follows is no holes or exactly their words, so the
  length tells the two apart.
- The batch hash has its own opening string, the surface hash, the origin, layer, material and tag, all of fixed
  size, then no cell materials or exactly one a cell.
- Negative zero and a mask without holes are made one spelling before hashing, so equal ground has equal handles.
- The world origin and the grid are left out, as they are for a batch from bytes. The test shows it.
- A handle still keeps 63 bits, and a clash is still refused at the insert.

**Does nothing need the two paths' handles to be equal? I found nothing.** I looked for each way a handle could leave
its world:

- **Server and client.** Both prepare tile ground in `euc_terrain`, with the same function. Static colliders from
  `euc_world_cook` are prepared from bytes on both.
- **The wire.** Netcode sends the handles of pawns and movers only. `euc_gameplay_net` never sends the ground a pawn
  stands on; each side probes for it.
- **Replays.** They hold replicated components, and none has a static collider's handle.
- **Saves.** `CharacterMovement::ground_body` is cleared before it is written.
- **State hashes.** They walk the bodies made one by one, with and without a grid, and not the batches.
- **Physics snapshots.** Kept contact pairs name a collider by the backend's handle in its region.

What must hold instead is that one build makes the same handle on every machine, and the hash gives that. A build from
before this change and one from after it give a tile different handles, and nothing stored depends on that.

## TERR-03's note

It is honest. It gives the median as a range beside both the target and the limit, so a reader sees that the limit is
met and the target only at the best run. It keeps the old figure, the hero tile that no row covers, the browser, and
the words that the reference runner has measured none of it. The person check that remains is the right one. The
module spec and `progress.md` agree with it.

## Optional

- A case in `a_bad_field_is_refused_as_its_bytes_are` for the field in "Must change", so that the rule stays.
- The sentence about the same ground from both paths, above.

Neither needs another review.
