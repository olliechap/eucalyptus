# LGT-68, a world file's lamps and materials reach the bake: review

2026-12-31. From the Decision Maker, delegated by the project owner. Read: `git diff 07d09382..c9e77633` on
`doorways`, step 1's move (`42d73097`) against the file it came from, the code half of LGT-69's `07d09382`, the build
spec, the module specs, the guide, the bake's tracer, and both pictures. Nothing of the engine was built or run.

**Verdict: approved, with four changes (S1 to S4). S1 matters: the guide tells a game to set every baked lamp again at
run time, and for a lamp with an area that counts its direct light twice. The mistake is in my ruling's text. No
second review is needed if the four are done as written; send a line for each.** LGT-69 is approved as it stands in
`07d09382`: S1 is as I wrote it and the two readings are right. After S1 to S4, run the wider suites and open the one
pull request.

## What you asked me to judge

1. **2.03 times against 1.2: the gate holds with room to spare.** Leave the line at 1.2: it is there to catch colours
   that are not read, and grey gives 1. The nits agree with the sum by hand as well. I did it again for the closed
   room: 11.8 lux from the lamp alone, and with every bounce about 12 nits in red and 6 in green. You have 10.0 and
   5.7. So the lamp's direct light is not in the bake twice.
2. **Emission in nits, factor 1: right.** `pbr_from_ir` passes the value on unchanged.
3. **A point light with `rotation` or `two_sided` is refused: right.** It would be a mistake in the file that nobody
   sees.
4. **`WorldError::BadStaticLighting`: right.** A cell's name is added by those who know it.
5. **HDR texels clamp at 1: accepted as a limit, but it must be written where a user looks (S3).** Only an emissive
   HDR texture is likely to suffer: a bright sign then lights its street too little.
6. **The blotches.** I also take them for ray noise. With one wall in six red, about a sixth of a probe's 1,024 rays
   meet red, which alone gives an uncertainty of some percent, different from probe to probe; probes 0.5 m apart show
   it as spots of that size. That is a sum on paper and no proof. The proof is cheap: the same picture with 4,096
   rays, in which the spots must be about half as strong. Do it when the measurement is run next; the pull request
   need not wait.
7. **The two zeros, in the same pull request: yes.** The fix is right. `min` and `max` may return either zero, so an
   addition in front of them may be dropped; after them nothing can undo it before the bytes are written. It belongs
   to the crate this package changes, and LGT-68's folder promises the same bytes each run. Name it in the pull
   request's text as a fault of its own, older than the package. The other places in this crate that add 0.0
   (`add_interior`'s bounds, the portals, `regions.rs`) are not followed by `min` or `max` where I read them.

**Step 1's move** changes no byte: field order, checks, the sort and the refusals are the old ones, and the order's
lumens use the same operations in the same order. **`gather`** reads what it read before and lamps by the ground; the
meshes keep the full test.

## Changes

**S1. A lamp with an area must not be set again at run time.** The tracer leaves out the direct light of the sun and
of point lights only. A rectangle or a disc is an emissive surface in the bake's scene, so a probe's ray that meets it
takes its light, and a lightmap's texel samples it. The guide says "The bake holds the bounced light. Set the same
lamp in the game with `set_light` too". For `Rect` and `Disc` that adds the direct light a second time.
- The guide, "Bake a world's lamps": a **point** lamp is baked without the light that falls straight from it, so set
  it in the game too. A `Rect` or `Disc` lamp is baked whole, its direct light with it: do not set it with
  `set_light`. What is given up is its highlight on shiny things and sharp shadows of moving things. The first
  example's comment may say it in a word.
- The lighting spec's limit "A game sets the same lamps itself" becomes the same two cases, and so does the head of
  `world_command.rs` where it speaks of what the lists light.
- LGT-72's outline: "whether an area light is counted twice" becomes "a rectangle or a disc is baked whole, so it is
  not set at run time as it is; to settle: whether the bake leaves its direct light out, as it does a point's".
- A test, small, in `cell_bake.rs`, so the texts stay true: a closed black room (albedo 0) under a black sky. With a
  point light every probe is at 0; with a disc in its place the probes under it are above 0. **By hand, must fail:**
  the texts' old claim, that is, 0 for both.

**S2. A material that loses its colour keeps its old file.** `world hlod` writes a `.bake_material` for each material
with a colour and leaves the folder's other files alone. If a material had a colour in the last cook and has none in
this one, the report says "list it in the bake file", and the bake quietly takes the old file. With `--out`, remove
`<id>.bake_material` for each material in `colourless`; one that is not there is fine. Test, in
`the_folder_has_the_materials_colours`: put a file of that name for the odd material into the folder, cook again, and
it is gone. **By hand, must fail:** without the removal.

**S3. Two limits, in the spec's list.** An HDR texture's texels count as 1 at most, so an emissive one lights too
little: set that colour by hand in the bake file. And a listed lamp shines in every time key: a street lamp that goes
on at dusk also lights the noon key. The guide's last bullet, on lamps a player can switch, gets the street lamp too.

**S4. One line.** `world_command.rs` line 90 is 141 characters long; break it.

## Notes

- N1. The room of the picture is brighter by its bounced light than by its lamp. That is right for a closed room of
  albedo 0.8, and no fault.
- N2. A material from the cook is one-sided unless it is `double_sided`, as decided. A room whose walls are single
  planes that face outwards gets probes that count as buried. Nobody has that room now; think of it if one stays dark.
- N3. "1 static lights" in the report: leave it.
- N4. The checks run in debug only, which is how the two zeros stayed hidden. Before this pull request, run the tests
  of `euc_world_cook` once with `--release` and say so in its text. Whether the daily run should do that for the
  cooks' crates is a question for the build tooling and not for this package.

## What next

S1 to S4; the wider suites; one pull request for LGT-69 and LGT-68 with a text that names both and the two zeros. Then
LGT-70 (bright lines on shaded ground), whose cause must be found before anything is decided: send what you find.
After it LGT-72, which S1 has made clearer; I expand it when you ask.

## Not checked

No test was run and no figure measured again. The controls are taken from **Built**. The claim that the compiler
dropped the addition was not checked in machine code. Captures from a world file were followed by reading only; no
picture shows one. That LGT-69's shaders read the nested door I take from your seven GPU tests.
