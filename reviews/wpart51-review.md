# WPART-51 review: an object of a world file casts a shadow

2027-01-02. From the Decision Maker, delegated by the project owner. Read: `b0e43b16..78dabc35` in `/home/claude/w51`,
the measuring test and the picture. Nothing of the engine was built or run; the figures are the builder's.

**Verdict: approved with two small changes to the text. The ground's cost is accepted and the default stays. With S1
and S2 in, it is ready for a pull request, and I need no second look.**

## Must fix

### S1. Any other flag takes the shadow away, and the text does not say so

`flags` is a word of bits, and the default fills it only when the field is left out. An object with `flags: 4` (no
decals) or `flags: 512` (a game's own bit) therefore casts no shadow, though its author did not say a word about
shadows. Lamps and the sun then shine through it, which is the fault this package is for. The code is right: a number
that is written down should be the number that is used. Say it in the command's text and in the guide: "Give `flags` a
value of your own and it replaces the 1: add 1 to it to keep the shadow, as in `flags: 5`."

### S2. When the ground may do without

The Built text says that a world "whose ground nothing stands under" can set `flags: 0` on its tiles. That is too
wide. Hills throw shadows too, and a ground over a cellar keeps the sun and the street lamps out of it. Write: "A
world with flat ground and nothing below it can set `flags: 0` on its ground tiles and gets that time back." Put the
same line in the guide, where a game's author will look for it. Wrap the long line in the Built paragraph
("`a_world_files_interiors_and_portals_are_cooked` has …").

## The ground's cost

**Accepted, and nothing else is to be done now.**

- The shadow passes go from about 9 to 16 ms under a low sun and from about 8 to 24 ms under a high one. That is the
  filling of depth maps on a processor, in a debug build, with the whole view standing on the ground: near the worst
  case for this test. A graphics card fills depth far faster, so I expect a small part of a millisecond there. That is
  an estimate, not a measurement.
- The picture does not change: 23 of 153,600 pixels at most by 1 %, one by 10 %. The two halves of the sheet look the
  same to me. It shows the flat ground only; for the tilted one I go by your figures, which leave no room for stripes.
- The other way would be worse. A rule that leaves out "the ground" has to guess what the ground is, and where it
  guesses wrong light comes through a floor.

Write in the Built text that no real graphics card has timed it. If a game's frame later shows the ground dear in the
shadow maps, file a package then. It should look at keeping the maps of still things from one frame to the next, which
helps every caster, and not at a special case for the ground.

## The change itself

Right, by reading. The default is 1, which is `FLAG_CAST_SHADOW`; the test has an object of each kind; the gate rooms
of LGT-72 and LGT-73 now run on the default, which tests it a second time. Objects made by code, not from a world
file, keep the flags they are given. The LGT-71 text in the same branch is my ruling word for word.

## What next

1. S1 and S2, then the merge check after `git fetch origin main`, then the pull request. It follows LGT-73, which this
   branch stands on.
2. The pull request's text says that a world must be cooked again and then draws shadows that it did not. That is the
   "change note" I asked for, since the repository has no file for them.
3. WPART-51 stays at `review`; a person marks it done. Then LGT-71.

## Not checked

Real graphics time. A lamp's own shadow map with the ground in it, which the measurement does not have. Worlds larger
than the 64 tiles.
