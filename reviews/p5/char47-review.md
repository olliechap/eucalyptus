# CHAR-47 review: a look for each part of an entity's character (2026-12-27)

Decision Maker (delegated by the project owner). Read: commit `d8223eba` on `char41`, against the CHAR-47 section of
`docs/game-engine/build/rendering/character-rendering.md`, and all of `sync_ecs`. I built and ran nothing; that the
tests pass is the builder's report.

**Ruling: accepted, with one required fix to two sentences, F1.** Both points raised are accepted. CHAR-44's F1 is
accepted too.

## What I checked

- **Unchanged costs a pointer compare.** `same_parts` compares pointers first. An equal list at another address is
  compared by value, applied to nothing, and its pointer kept for the next frame.
- **Every way in and out.** At spawn, on a change, a shorter list, a removal, and a change of the character's own
  material. A part that `new` does not list goes back to the character's material, with no maps, coverage or sheen.
- **The crowd look wins, in the right order.** The entity's looks come off before the crowd's materials and coverage
  go on, sheen included, and go back on after those have come off. The coverage epoch reaches only characters that
  wear a crowd look, so it cannot overwrite an entity's own.
- **Bad input.** Each bad field is dropped by itself and the good ones stay. Looks past the mesh's parts do nothing.
- **Without the component** no part instance is made, neither at spawn nor by a change of material.
- **The tests** are the plan's six. They compare every G-buffer target with a character dressed through the handle.
- **The guide** replaces the old limit with the steps.

## The two points

1. **Only an id the scene never gave out falls back: accepted.** The scene does not say which ids are free, and once
   an id is given out again nobody could tell. `SkinnedCharacter`'s own material has the same limit. No new call on
   the scene for this. See F1 for the wording.
2. **A change of the character's material now reaches the later parts: accepted.** It mends a fault, and it belongs
   here because this package's removal depends on it. An entity's `CharacterId` is never given out, so no game can
   have set those parts itself and lose them. A character with no part instances gets one material, as before.

## Required

- **F1. Say all of what a removed material does.** "Built" says it draws as the default material. That holds only until
  the scene gives the id to the next material added; then the part draws in that one. Say so there and in the doc of
  `PartLook::material`: do not insert a look that names a material the scene has removed. (The scene refuses to
  remove one that a part is drawn with, so this happens only to looks inserted later, or waiting under a crowd look.)

## Before the merge

- `cargo test -p euc_char_render -p euc_client` and the merge check, which have not run on this commit.

## Suggestion

- S1. The guide's "Give it a cape" says the material must be two-sided. It could point to `PartLook::material` for how
  the cape gets one of its own.

## CHAR-44, F1

Accepted. In `/tmp/sheen2/sheen_bloom.png`, at 0.8, black and red have a soft dark area with no point in it, as in my
own drawing. It reads as thick felt. The look is now accepted over the whole range.
