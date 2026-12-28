# Saving

Saves are a resource, `Saves` (`euc_gameplay`), that `GameplayPlugin` runs at the end of each tick.
What it saves is every entity marked `Persistent`: its place, movement, respawn point, inventory and
carried items. Anything else of yours goes in as a `SaveParticipant`.

## Set it up

```rust
let mut saves = Saves::new(DirSaveStorage::new(folder)); // MemorySaveStorage in a test
saves.game_version = env!("CARGO_PKG_VERSION").into();
saves.participants.push(Arc::new(MyProgress));           // your own state, as bytes with a version
world.insert_resource(saves);
persist(&mut world, player)?;                            // the player is in every save
```

It saves by itself every `autosave_interval_secs` (300; 0 turns that off) and at each checkpoint
(`checkpoint_saves`). The engine does not read the clock: set `timestamp_unix_secs` yourself if a
menu shows when a save was made.

A world that streams its cells also sets `saves.cells` to a `PartitionCells` (feature `world`).
When your saved state changes shape, give the codec your own schema number and steps:
`saves.codec = SaveCodec::default().with_game(1, steps)`.

## Save and load

| Need | Use |
|---|---|
| Save from the pause menu | `let ticket = saves.request_save("slot1", SaveKind::Manual)`, and run a tick |
| Load | `saves.request_load("slot1")` |
| Whether it worked | `saves.take_outcomes()`, one for each request, by `ticket`. It works while the game is paused |
| A "saving" sign | `saves.is_saving("slot1")` |
| Save or load here and now, in a tool or a test | `Saves::save_now(&world, slot, kind)`, `Saves::load_now(&mut world, slot)` |
| The file itself, for a slot menu or a cloud save | `saves.read_slot("slot1")` |

Load into a fresh level where you can: loading in place cannot bring back authored things that were
destroyed after the save.

## Save without a hitch

The tick only copies the state. A thread of the service's own encodes and writes the file, so an
autosave does not stop the picture while the disk is busy. This needs a `SimJobs` with workers. In a
browser, or without workers, the file is written in the tick that takes the save.

- An outcome can come some ticks later, and how many depends on the disk. Show it to the player, and
  decide nothing in the simulation by it: a replay would come out differently.
- A load, or a mission retry, waits for a save of its slot that is still being written.
- Keep `SaveParticipant::save` quick. It runs on the tick; copy your state and no more.

## Quit safely

Dropping the world finishes the saves that wait. `std::process::exit` does not, and loses them, so
call `finish` first:

```rust
world.resource_mut::<Saves>().unwrap().finish();
```

A request that no tick has run yet is not saved by either: run one more tick, or use `save_now`.

## Not built yet

- In a large streamed world, a save's copy still grows with every cell the player ever changed
  (GAME-83).
- No thumbnail in a save. No items of streamed entities, nor dropped ones (GAME-82).
