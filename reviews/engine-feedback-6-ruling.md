# Engine feedback 6 ruling: a horde shooter's entries 21 to 29

Decision Maker (delegated), Claude Opus 5.6, 2026-12-26. Not Ollie's. By reading the code, the work packages and the
pictures named below. The rulings built and ran nothing.

## Direct3D 12's compiled shaders (entry 25)

File it as a package of its own, RHI-54, and call entry 25 partly built. The method, the key, the file, the fallback
and the tests on a real Windows computer are in RHI-54. A changed `wgpu` is no way round it, since a game would not get
the patch.

## The look under render scale (entry 28, POST-39)

1. **Falloff 1.5: signed off** for still pictures at 0.5 and 0.67. The dotted rows on table legs, the table top and
   rails are gone at normal size, and only faint traces show enlarged. 1.2 removes little more that can be seen, is
   softer, and makes thin wires at 0.67 worse than before. No moving pictures were looked at: motion rests on the FLIP
   and ghosting figures, measured on Mesa's software Vulkan.
2. **Bounds: tighten only, never loosen.** At 0.67 the wires stay at 0.020 and the pan goes to 0.034; at 0.5 they go to
   0.030 and 0.037; at 0.33 to 0.032 and 0.047. The dots test takes 0.0072 at 0.5 and 0.000 66 at 0.67, both of which
   the old shader fails. A person still confirms them on a real GPU (VER-23).

## The packages

1. **Accept at `review`:** AUD-29, AUD-30, AUD-31, RHI-52, RHI-53, KERN-59, PLAT-48, PLAT-49, POST-39 and POST-40, with
   the fixes below. RHI-54 stays `todo`. None is `done`.
2. **POST-40: accept** a default of 0, a player's setting, holding the short side, the interface at the held size,
   blending between pixels, and no value for the Phone preset.
3. **PLAT-49: accept** a log file by default, written only once something is reported, of 4 MB at most.
4. **PLAT-48: accept** SDL's hint over a close request: builds with and without gamepads then behave alike.

**Must fix, all done after the ruling:** keep the window's focus while a client opens and tell the game, its sound and
the screen reader; leave stream refills to the engine's thread, so a job stuck behind a long load does not stop music;
keep what a game asked for when a device that has gone refuses to resume; place the text box and the screen reader's
bounds in window pixels when the picture is smaller; keep the loading fraction from going back when an adapter fails;
name `Audio::idle`; say what `<program>.previous.log` is; add this file.

**Limits, not blockers:** while no device exists, looking for one runs on the game's thread once a second; a game that
starts with no device stays silent until it is started again. AUD-30 says both.

Before merge, `xtask ci --affected --test-jobs 4` passes on the final tree, after `git fetch origin main`.

## Follow-up: a protected file, same day

`ci/code-pins/allow.ron`: approved by reading. Two pending rows go with the items they named, so the cap falls from 201
to 199. Fourteen rows come in: the audio engine's output host and stream are pinned through their own `code_pin`, the
batch and loading functions keep no closure, the game binary sets `ClientDesc::loading`, and the report hook is
`euc_platform`'s own static in each library. The check does not see `ClientDesc::log_hook`, and it needs no row.
