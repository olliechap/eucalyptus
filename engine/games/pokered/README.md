# Pokered

An engine reimplementation of the Game Boy RPG from the [pret/pokered](https://github.com/pret/pokered) disassembly, as a side game outside the roadmap's phases. The engine and the code in this folder are ours. The game's content (graphics, maps, text, names and data) belongs to its owners and is **not in this repository**: each player makes a data pack from their own pokered clone with `pokered-import`, and the game reads it from wherever they keep it. Never commit a pack, or anything from one, here.

Made with the studio's New game flow on 2026-10-19 (2D, top-down, one player, several levels).

## What plays

A vertical slice, built so the rest of the game can follow on the same code:

- A new game upstairs at home. Downstairs, Mom heals your party once you have one.
- Pallet Town, with its signs and people. Walking into the grass at the north edge without a creature has Oak stop you and take you to the lab.
- Oak's lab: pick one of the three starters (yes or no), which comes with five Poké Balls and a Potion so Route 1 can be played. (The original's parcel errand is not built.)
- Route 1: wild encounters in the grass, from the map's own encounter table.
- Battles by the first generation's rules (`src/fight.rs`, `src/moves.rs`, `src/battle.rs`): FIGHT, PKMN, ITEM and RUN; stats from base stats, hidden values and effort; the damage formula with its byte scaling and cap, STAB, the type chart row by row, critical hits from base speed, the random factor; accuracy with accuracy and evasion stages; turn order with Quick Attack and Counter; catching (with the ball's shakes); running; Struggle when every move is out of PP.
- Every move effect the move table uses, as data-driven handlers: sleep (with its counter), poison, Toxic (growing damage, and the count Leech Seed shares), burn (halved attack), freezing (thawed only by fire), paralysis (a quarter of the speed, a quarter of turns lost), confusion, flinching, the side-effect chances, two-to-five and double hits, Twineedle, one-hit KOs, high critical-hit moves, recoil, draining and Dream Eater, Leech Seed, two-turn moves (Solar Beam, Razor Wind, Skull Bash, Sky Attack; Fly and Dig out of reach), Hyper Beam's recharge (none after a knockout), trapping moves, Thrash and Petal Dance, Rage, Bide, Counter, Seismic Toss and Night Shade, Sonic Boom, Dragon Rage, Super Fang, Psywave, Mist, Light Screen and Reflect, Focus Energy (a quarter of the critical chance, as the original's bug), Haze, Rest, Recover and Softboiled (failing 255 short, as the original), Substitute, Disable, Mimic (the player picks the move before the turn), Metronome, Mirror Move, Conversion, Transform, Splash, Teleport, Whirlwind and Roar (escape in the wild), Explosion and Self-Destruct, Pay Day, Jump Kick's crash, and the stat stages. Battle messages are the pack's texts by label; the stat messages are our own.
- Trainers (`src/trainer.rs`): talking to a trainer on a map (`OPP_<CLASS>, <n>`) who has not been beaten shows their battle text and starts the battle: the trainer's picture, each creature sent out in turn (with the original's offer to switch first), the trainer AI's move choice modifications and each class's item or switch routine (gym leaders and the Elite Four too), no running or catching, their end text, and prize money. A beaten trainer is recorded (by map and object) and their event flag set, so they say their after-battle text instead. Gym leaders get their signature moves.
- After battles: experience and effort split among the creatures that fought (boosted for a trainer's creature or one from another trainer), levelling up, learning a move with four known (forget one, or give up), evolution by level after the battle (B stops it), and blacking out (home, healed, half the money gone).
- The start menu: POKéDEX (once the story's `got_pokedex` flag is set), POKéMON, ITEM, your card, SAVE and EXIT. The party screen shows each creature's summary (stats, types, ID and trainer; experience and moves) and switches the order. The Pokédex marks species seen and caught, lists them, and shows each caught one's kind, height, weight and entry text.
- Every other map in the pack can be walked: connections, doors, stairs and mats, signs, people who wander, items on the ground, ledges, and the grass of every route. Scripted events beyond the ones above are not built; a scripted person says the first plain line of their script.

Not built yet: sound and music, the rival's battles and trainers walking up when they see you (the story layer starts them), marts and the PC, naming, the options screen, field moves, EXP.ALL, choosing which creature a potion is for in battle, link battles, and the story's scripts. `docs/engine-improvements.md` lists what the engine still needs for them.

### For the story layer

- `Session::start_trainer_battle(TrainerFight { class, party, key, event, end_text, win_text })` starts a trainer battle (with the flashes first); `defeat_key(map, object)` makes the key, `Session::is_defeated(map, object)` and `Session::record_defeat(key)` read and write the record, and `Battle::trainer(data, class, party, &party, rival, seed)` builds one directly.
- `Session::evolve_with_item(index, item)`, `Session::evolve(index, into)` and `evolution::{level_evolution, item_evolution, trade_evolution, evolve}` for evolution; `Session::teach(index, move)` for machines (it asks which move to forget when needed).
- `Session::mark_seen(species)`, `Session::mark_caught(species)` and `Session::add_to_party(mon)` for the Pokédex; set the `got_pokedex` flag to show it in the start menu.

## Make the data pack

You need your own clone of the disassembly. From `engine/`:

```bash
git clone https://github.com/pret/pokered.git ../../pokered          # anywhere outside this repo
cargo run --release -p pokered --bin pokered-import -- ../../pokered ../../pokered-data --zip ../../pokered-data.zip
```

`pokered-import SOURCE OUT [--zip FILE]` reads the clone's data tables and PNG graphics and writes the pack in the engine's formats: PNG images, `euc_tilemap` tilesets, and RON files of the types in `src/pack.rs` (maps, text, species, moves, types, items, palettes, trainers, Pokédex entries). It replaces `OUT` if it exists. It needs no assembler or ROM. A pack is about 730 files and 2 MB. Pack format 2 adds trainer classes, parties and pictures (`trainers.ron`, `trainers/`), each map trainer's header (its event and texts), and the Pokédex entries (`dex.ron`); a pack of format 1 must be made again.

## Play

```bash
cargo run --release -p pokered -- --data ../../pokered-data
```

`--data` is remembered in the game's save folder, so later runs (and the studio's Play) find the pack on their own; `POKERED_DATA` names it too, and a folder called `pokered-data` beside the program is found without either. If the zip is all you have, unzip it: it holds one folder, `pokered-data`.

| Button | Keyboard | Pad |
|---|---|---|
| D-pad | Arrows or WASD | D-pad |
| A | Z, Space or J | South (A / Cross) |
| B | X, Backspace or K | East (B / Circle) |
| Start | Enter | Start |
| Select | Right Shift | Select |
| Quit | Escape | |

The window opens at four times the Game Boy's 160 by 144 and scales by whole pixels. `--size WxH` picks another size, `--shot PATH` starts a new game and saves one screenshot, and `--bot-shots DIR` lets the bot play the slice and saves a screenshot at each step. Saves go to the game's save folder (`save.msav`).

## Tests

```bash
cargo test -p pokered
POKERED_DATA=../../pokered-data cargo test -p pokered --test slice
```

The unit tests need no pack: the move effects, statuses, damage, the trainer AI, evolution, move learning and the experience split are tested on small fixtures. `tests/slice.rs` has the bot play from the bed to the end of a wild battle on Route 1, through the party and Pokédex screens to a trainer battle on Route 3, a fifth move and an evolution; it also talks to a trainer twice, builds every trainer party, checks every move effect is handled, runs random fights with every move, and checks a save round trip, on a real pack. Without `POKERED_DATA` those tests pass with a note, because the pack is not in the repository. The bot's `Setup` goals stand in for story the slice lacks (the Pokédex, levels for Route 3).

## Layout

| Path | What |
|---|---|
| `src/import/` | `pokered-import`: the disassembly's assembly data tables (`asm.rs`), text macros and character map (`text.rs`), and the pack writer (`mod.rs`) |
| `src/pack.rs` | The pack's types and paths |
| `src/data.rs` | The pack, loaded: maps on demand, palettes by map |
| `src/overworld.rs` | Maps, neighbours, warps, people, signs, ledges, grass, drawing |
| `src/battle.rs` | Battles: menus, turn order, trainers, catching, experience, the battle screen |
| `src/fight.rs`, `src/moves.rs` | The turn logic and every move effect; the effect table and its arithmetic |
| `src/trainer.rs` | Trainer parties, prize money and the trainer AI |
| `src/mon.rs`, `src/evolution.rs`, `src/learn.rs` | Creatures, experience, evolution, learning a fifth move |
| `src/party.rs`, `src/dex.rs` | The party screen and summary, the Pokédex |
| `src/session.rs` | Title, scenes, scripts, start menu, saves |
| `src/gfx.rs`, `src/input.rs`, `src/client.rs` | Palettes and text on the canvas, the pad, the window |
| `src/bot.rs` | The bot that plays the slice |

## Design

The design notes in `docs/` are all Open. Do not invent past them, and do not mark a section Decided; a person does that.
