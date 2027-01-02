# Making a game on Eucalyptus

This guide is for people, and the agents working for them, who build a game on the engine. Each
page answers one "how do I…" question: what the engine already has for it, the calls to make,
a short example, and what is not built yet. It is generic: no game's names or content.

Before you write a system of your own, read the page for it. Games have rebuilt crisp UI, the
pointer in canvas pixels, walk-to-point, the follow camera and the web build, each of which the
engine already had. When a page does not cover what you need, look it up in
[What to use for X](../what-to-use.md), then in the crate table in
[`engine/README.md`](../../engine/README.md), then in the crate's own docs
(`cargo doc -p <crate> --open` in your game, or the source at your pinned revision). Only then
write it yourself, and file the gap (see [Engine feedback](engine-feedback.md)).

## Pages

| I want to… | Page |
|---|---|
| Start a game, run it, test it | [Start a game](start.md) |
| Start a 3D third-person game: a character, a follow camera, an enemy | [Start a 3D game](start-3d.md) |
| Draw menus, panels and text at screen resolution over a pixel canvas | [UI](ui.md) |
| Translate the game's text: plurals, numbers, language switching, the missing-key check | [UI](ui.md#translate-my-games-text) |
| Make menus readable by screen readers (labels, the audit) | [UI](ui.md#make-menus-readable-by-screen-readers) |
| Read menus aloud for players without a screen reader | [UI](ui.md#read-menus-aloud) |
| Read keys, pads, the mouse, clicks and touch | [Input](input.md) |
| Drive a car, a truck or a motorbike: controls, getting in and out, a brake that backs, engine and tyre sounds | [Driving](driving.md) |
| Fill the streets with cars that keep their distance and stop at signals | [Traffic](traffic.md) |
| Run a race with cars, bikes, riders or runners: a grid, a countdown, rules, back to the last gate, ghosts | [Races](races.md) |
| Watch a recorded match or race: go to any moment, follow anyone, fly round it | [Watching replays](replays.md) |
| Walk a character, collide, walk to a clicked point | [Movement](movement.md) |
| Make 3D ground slippery or slow; rivers, wind, bounce pads, knockback; swimming and diving | [Surfaces and pushes](surfaces.md) |
| Aim a character's arms, spine and head at a target | [Aiming](aiming.md) |
| Make a knife or a sword, and have it hit what the player sees online | [Stabs and swings](melee.md) |
| Run an online game's server at 30 ticks a second, for a larger crowd | [The server's tick rate](tick-rate.md) |
| Make many characters walk a navmesh, a horde chase the player, or enemies climb walls | [Crowds and hordes](crowds.md) |
| Make enemies fly: hover over the player, go round walls, swoop | [Flying enemies](flying.md) |
| Draw hundreds of 3D characters: a lighter mesh by distance | [Hordes](hordes.md) |
| Follow the player with the camera: top-down, isometric, or 3D with shake, kick and landing dip | [Camera](camera.md) |
| Fade what is close to the camera or hides the player, in 3D | [Camera](camera.md#3d-fade-what-gets-in-the-way) |
| Build props and maps from code, and draw them in a few draws | [Shapes from code](shapes.md) |
| Follow, aim, shake and cut the camera in 3D; first person; photo mode | [3D camera](camera-3d.md) |
| Load a 3D character, animate it, change how it walks, jumps and climbs | [3D characters](characters-3d.md) |
| Light a 3D scene; sky, fog, exposure, shadows | [3D lighting](lighting-3d.md) |
| Choose what moves the bodies, make lifts and fast things safe | [Bodies and the physics step](bodies.md) |
| Change the finished picture with a shader of my own; mark things for it | [3D lighting](lighting-3d.md#change-the-finished-picture) |
| Stand on streamed 3D ground, and make its trees and rocks solid; cut trees down | [Streamed 3D ground](ground-3d.md) |
| Path an enemy or a crowd round a 3D level | [3D navigation](navigation-3d.md) |
| Slow motion, a freeze on a big hit, a pause | [Slow motion and hit stop](time.md) |
| The same weather for everybody online | [Weather in a networked game](time.md#weather-in-a-networked-game) |
| Have several places or rooms and move between them | [Places and rooms](places.md) |
| Pick up, carry, equip and use items; roll loot | [Items, inventory and loot](items.md) |
| Save and load the game: autosaves without a hitch, a "saving" sign, quitting safely | [Saving](saving.md) |
| Give a character abilities with costs, cooldowns and timed steps | [Abilities](abilities.md) |
| Stream a 2D map larger than memory around the camera | [Stream a large 2D map](big-maps.md) |
| Shade an isometric pixel scene: ramps, dither, shadows, light, sway | [Isometric style](iso-style.md) |
| Run conversations with choices, barks and voice lines; cutscenes that switch data layers | [Dialogue and scenes](dialogue.md) |
| Draw hundreds of background people in 3D: looks, shadows, animation blends; textures on a modelled character | [Draw a crowd](draw-a-crowd.md) |
| Play music and sound effects | [Audio](audio.md) |
| Let players talk to each other, or one player to the whole server | [Live voice](voice.md) |
| Let players find a server, join friends, and get in with their Steam account alone | [Find and join a game](joining.md) |
| Give players a server they can host, with a settings file, bans and a package | [A server your players can host](hosted-server.md) |
| Draw a lake, a pool, a river or the sea, colour it, raise or drain it, put lamps in it, and ask where the water is for boats and swimming | [Water and waves](water.md) |
| Unlock achievements, save to the cloud, post scores, on Steam or without it | [Stores](stores.md) |
| Build for the browser and package a release | [Web build](web.md) |
| Check frames without a person looking: screenshots, replays, CPU frames | [Checking frames](checking-frames.md) |
| Tell the engine team what is missing | [Engine feedback](engine-feedback.md) |

The [2D starter's `examples/tour.rs`](https://github.com/olliechap/eucalyptus-2d-starter/blob/main/examples/tour.rs)
is a small game that uses most of these the way the pages describe: a pixel canvas, a `euc_ui`
pause menu, keys and click-to-walk, the follow camera, a chip sound and headless tests. Every game
made from the 2D top-down template gets a copy in its own `examples/`.

The 3D pages are written round [`third_person.rs`](../../engine/crates/core/euc_client/examples/third_person.rs),
a small 3D game in the engine repository: `cargo run --release -p euc_client --example third_person`
from `engine/`.

## Three rules

1. **Pin one engine revision.** Every engine line in the game's `Cargo.toml` names the same
   `rev`, and the game copies the engine's `Cargo.lock` at that revision ([Games in their own
   repositories](../games.md)). Read the docs and source at that revision, not at `main`: a page
   here says what `main` has, and the game has what its pin has.
   The second round of game feedback (touch, places, streamed regions, the shading and grass
   knobs, the bus echo and soft chip voices, the mono font, `--no-browser`) is on `main` from
   `e7c870d`; a pin before it has none of them, so move the pin first if you need them. They
   are marked done.
2. **Never fork an `euc_*` crate.** A game is a plugin crate in its own repository. What it
   needs from the engine goes in its `docs/engine-improvements.md` and to the engine team.
3. **Prefer the engine's way, even when your own is shorter today.** The engine's version gets
   the browser, settings, accessibility (reduced motion, UI scale), replays and headless checks
   for free; a game's own copy has to add each one.

## Keeping this guide right

A page names types and functions, not their signatures, and links to the crate for the rest.
When a work package changes what a page describes, update the page in the same change. A page's
"Not built yet" list names work packages by id: `cargo run -p xtask -- plan` (from `engine/`)
and [`progress.md`](../../progress.md) say where each one stands.
