# Engine feedback 9 ruling: draws sorted by material, and short sounds in slow frames

Decision Maker (delegated), Claude Opus 5.6, 2026-12-27. Not the owner's. Made by reading the code; the tests and
measurements are the implementer's.

**1. REND-68** stands at `review` once four corrections are in: the sort is left out on a device without first instance
in indirect draws; the docs say that spawns and despawns remake the table; they say which pipeline named in code wins;
and they claim no more about pictures than was seen. `done` needs a frame time on a real graphics card.

**2. AUD-33** stands at `review`. A voice nobody has heard starts at its first sample, and waits up to 250 ms for a
voice that is fading out. Music stays on its clock. `done` needs a person to hear short sounds in slow frames on a real
device.

**3. `deferred` stays the default.** The game asked for `visbuffer` only until the draws were sorted, and now they are.
`visbuffer` needs more of a device, still draws masked materials the other way, and has not been compared on a real
graphics card. Changing the default needs that comparison and a new ruling. The spec's table now says `deferred`, as the
settings file does.

**4. Code wins over the saved `r.pipeline`,** with a log line when they differ. `Deferred` is the exception: it is the
starting value, so it takes a saved `visbuffer`. A saved value never turns a 3D client into a 2D one.

**5. The 4,000-draw warning is approved.** It is said once, from one frame in 256. It is a hint, not a budget: the count
is the most draws there can be, and it may be moved once a real computer has been measured.

**6. `engine/ci/web-storage-targets.ron`** (protected) may gain `materials.sort_bounds`, `materials.sort_place` and
`materials.sort_pack` through `xtask web-storage --update`, with the test targets and comment lines that follow from
them. Any other pipeline added, any pipeline or target removed, or a changed hash on an existing pipeline comes back for
a ruling.

The update as made is accepted: the three sort pipelines, 42 pipelines of `tests/sorted.rs`'s eight flat materials on two
layouts the file already had, and two `test:sorted` entries. Nothing was removed and no hash changed.

**After the ruling.** The implementer made the four corrections, and three of the optional ones: a test with two views,
no draws at all when nothing has a material, and log advice that fits a game already on `visbuffer`.
