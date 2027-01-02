---
name: make-a-game
description: Use when building or changing a game on the Eucalyptus engine (a game repository that depends on euc_* crates), before writing any UI, input, camera, movement, 3D character, animation, lighting, pathfinding, surfaces, aiming, places, items or loot, abilities, dialogue, streamed-map, shading, audio, web build or frame-check code, and when writing engine feedback.
---

# Making a game on Eucalyptus

The engine already has most of what a game needs. Games have lost days rebuilding crisp UI, the
pointer in canvas pixels, walk-to-point, the follow camera and the web build. This skill is the
order of work; the API lives in the guide, not here.

## 1. Read the guide first

The guide is `docs/guide/` in the engine repository (`olliechap/eucalyptus`), starting at
`docs/guide/README.md`. Read the page for the task before writing code. Then, if it is not
covered, `docs/what-to-use.md`, the crate table in `engine/README.md`, and the crate's docs.

Read them at the game's pinned revision, not at `main`: the game has what its pin has.
`git show <rev>:docs/guide/<page>.md` in an engine checkout, or the files in cargo's checkout
of the engine (`~/.cargo/git/checkouts/eucalyptus-*/<short rev>/`), or the GitHub tree at `<rev>`.

For a 3D game, start with `start-3d.md` and copy from its example,
`engine/crates/core/euc_client/examples/third_person.rs`; `camera-3d.md` (photo mode too), `characters-3d.md`,
`lighting-3d.md` and `navigation-3d.md` go further, `ground-3d.md` is for large streamed worlds (solid ground, trees
and rocks), `driving.md` puts the player in a vehicle, `traffic.md`
fills the streets, `races.md` runs a race, `replays.md` plays one back, `melee.md` is for
knives and swords, `tick-rate.md` for an online server with a large crowd, `voice.md` for players who talk to each other, `joining.md` for finding and joining servers through Steam, `hosted-server.md` for a server that players run themselves. `camera.md` and `movement.md` are for 2D and
isometric games only.

## 2. Check before you write

Before writing any system of your own (UI, input handling, a camera, pathing, scene or place
handling, a shading or post pass, lakes, pools, rivers or a sea (guide page `water.md`), sound, a page or
build script, a screenshot tool):

1. Search the guide and `what-to-use.md` for it.
2. Search the engine's crates at the pin: `grep -rn "pub fn\|pub struct" <checkout>/engine/crates/<area>/`.
3. Check the build plan for a work package that covers it
   (`<checkout>/docs/game-engine/build/`, or `cargo run -p xtask -- plan` in `engine/`). If one
   is being built, say so to the person and keep your own version small, in one place.

Only then write it, and add a row to the game's `docs/engine-improvements.md` saying what the
engine lacked and where the workaround lives.

## 3. Pin one revision

Every engine line in the game's `Cargo.toml` names the same `rev`. Move it only on purpose:
change every line together, copy the engine's `engine/Cargo.lock` at the new `rev`, build, and
run the game's checks. Never run a bare `cargo update`, and never fork or patch an `euc_*`
crate. `docs/games.md` in the engine has the details.

## 4. Check frames without a person

Test the simulation alone, draw offscreen in tests (`Client::headless`), and use `--shot`,
`--film`, `--replay` and `--record` for screenshots (guide page `checking-frames.md`). Show the person a
screenshot when the change is visual.

If the game has player-facing text, keep it in `strings/<locale>/` tables and run the engine's
`cargo run -p xtask -- loc-check --strings <game>/strings --rust <game>/src` among the game's
checks (guide page `ui.md`, "Translate my game's text"); never write UI text as literals. For a build that ships, run
`xtask -- loc-cook` into the game's `content/loc` before `eucalyptus-cook`, and load languages with
`LocaleSet::switch`; do not commit the cooked files.

For each UI screen, a test asserts `euc_ui::a11y_audit(&ui.accessibility_tree())` is empty, so
icon-only buttons, meters and meaningful images carry a screen-reader name (guide page `ui.md`,
"Make menus readable by screen readers"), and give each screen a name, which menu narration says
as it opens ("Read menus aloud").

If the game began with `TextSource::Raw`, `xtask -- loc-lift` moves that text to the tables. Check sound with
`--hear FILE.wav@SECONDS`, and load scenes in tests with `Content::require_scene`, which fails on a missing
file. Achievements, cloud files and scores go through `PlatformServices` (guide page `stores.md`), never a store's
library of your own.

For the browser, use `xtask web` (guide page `web.md`): `--smoke`, or `--smoke --no-browser`
where there is no Chromium. If the game keeps a page of its own, check it with `--page <file>`
too, not with a script of your own. For a release add `--package <dir>` and, when the game has a
content package, `--key <file>`, which signs the package and makes the game refuse any other. The
key file stays outside every repository; a person makes and keeps the release key (guide page
`web.md`, "Sign the content").

For 3D on phones, leave the Phone preset and automatic quality on, and give the engine the game's own
steps (`Client::set_quality_ladder`) where it can draw less, such as a smaller crowd (guide page
`web.md`, "3D on a phone").

## 5. Hold the tick on a streamed map

A game whose map streams (a `.tilechunks` map and `StreamedTileMap`, guide page `big-maps.md`)
checks `ready(area)` before every fixed tick, for the area the tick's `StreamedRegions` can load
(its load radius plus the tick's largest move, snapped out to whole regions), and passes that
area to `update` as a view. While `ready` is false it holds the tick and does not run it. Load
timing may change only what is drawn; never let the simulation read a chunk that is not in.

If the game changes the map while it runs, write each cell with `set_tile` or `set_value`, and
the same cell in the collision world with `set_cell`; put `save_edits` in the save.

## 6. File engine feedback in rounds

When the person asks for engine feedback, or a round is due, write
`engine-feedback-round<N>.md` in the format of the guide's `engine-feedback.md`: numbered items,
each with the crate, a priority, what the engine has, what the game did instead and a proposed
change; a section on moving to the last answer's revision; the filed tickets still open; and
what was removed. Check each item against the engine at the pin first. No game content, assets
or secrets in it.
