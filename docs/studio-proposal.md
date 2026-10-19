# Studio proposal: a studio for making whole games

Status: proposal, October 2026. Nothing here is decided. It is written for Ollie and the agents
who will build it, and it is grounded in the studio as it is (`engine/crates/editor/euc_editor`)
and in what building Pokered by hand taught us.

## The problem in one paragraph

The studio today is a very good **review and engine cockpit**: tasks, review, changes, agents,
goldens, settings and engine status are strong, and every page is honest about what waits on a
later phase. It is a weak **game-making tool**. Of its fourteen pages, only World, Content and
Graphs touch a game's content, and World is a 3D level editor. Pokered (a 2D RPG) was built
without opening the studio at all: its maps, species, moves, items, text, scripts and palettes
are RON files in a data pack that an importer writes, its story logic is Rust in `session.rs`,
and the only way to see any of it was to run the game. Sky Pool Drop used World and Content, but
its rounds, tuning, HUD and bot were all code and RON edited in a text editor. A small team plus
agents cannot make complete games this way: people cannot see or change the game's data without
an editor, and agents have no shared, typed place to put what they make.

## What I recommend, in short

1. **Make the studio game-centric.** The game is the unit, not the engine. Replace the flat
   page list with a **Game hub** per game and three workspaces: *Make* (the game's content),
   *Run* (play, tune, test), *Ship* (review, changes, goldens, builds). Engine status and the
   module map move out of the main path.
2. **Add four editors every complete game needs**, all over typed RON with schemas from
   `euc_reflect`: a **Data tables** editor, a **2D map** (tilemap) editor, a **Script and
   dialogue** editor with flags, and a **Quest flow** graph. Then a **Music tracker** for chip
   songs.
3. **Play inside the studio**, in a viewport tab, with **live tweaking** of data and tuning
   while the game runs, and a game-side inspector of its state (flags, party, position).
4. **Every feature is a task**, and every editor has an "Ask an agent" box that files a task
   with the open item attached, as Graphs already does. Agents write the same RON files the
   editors write; the editors show agents' changes as staged proposals.
5. **Remove or merge**: Engine and Live leave the sidebar; Story becomes Script and Quests;
   Reports and Goldens merge into one Verify page; Review and Tasks become one Work page.

The first thing to build is the **Data tables** editor plus the **Game hub**, because every
game has tables, the schema work they need (`euc_reflect` derive) unlocks every other editor,
and Pokered's 600 data files are the perfect first customer.

## Where we are: the current pages

| Page | What it does well | What a game maker misses |
|---|---|---|
| Home | Composer that files a task; waiting review; agent activity | Says nothing about the game: no build state, no what-to-do-next for the game |
| Tasks, Review | The board; risk-ranked batch review | Two pages for one job; not filtered to "this feature of this game" by default |
| Changes | Stage, lock, changelists, commit with trailers | Fine; it is a Ship tool |
| Agents | Harness setup, tool calls, let agents drive, content agents | Only content agents for 3D placement; no per-editor agents |
| Engine | Module map and maturity | An engine developer's page, not a game maker's |
| World | Docked 3D level editor with gizmos, prefabs, Play | Nothing for 2D: no tiles, layers, warps, NPCs, triggers |
| Story | Placeholder until P5 | Pokered needed it most: dialogue, scripts, flags |
| Content | Assets by kind and folder with thumbnails | No provenance, no external data packs, no "used by" |
| Graphs | Material, animation and script graphs, Ask an agent | Script graphs exist but are not tied to game events |
| Reports, Goldens | Verification results; golden approval | Two pages for one job |
| Builds, Live | Shape of P1 M5 and P6 | Rarely needed day to day |
| Settings | Every module's settings, player menu | Fine; game tuning that is not a module setting has no home |

What made Pokered hard, concretely:

- **Data with no editor.** `pack.rs` has typed `Species`, `Move`, `Items`, `TypeChart`,
  `MapData`, `Encounters`, `Palettes`. Each is RON. To check a base stat, or to see that every
  move a species learns exists, meant grepping files or writing a test.
- **Maps with no view.** Maps are `euc_tilemap` tilesets, blocks and cells, with warps, signs,
  objects, connections and ledges. None of it could be seen outside the game.
- **Scripts in Rust.** Oak stopping you at the grass, the starter pick and Mom's heal are code in
  `session.rs`. Every new event is a Rust change and a rebuild, and a designer cannot write one.
- **Flags nobody can see.** Story progress lives in `SaveData`; there is no list of flags, who
  sets them and who reads them.
- **Music as data, but no tool.** The original's songs are note commands for a sound chip; the
  engine has no chip synth yet (`engine-improvements.md`) and the studio no tracker.
- **Data from outside the repository.** The pack is the player's own; the studio did not know it
  existed until this change (Play's launch options).
- **Play only in a separate window, and Simulate meaningless** for a game whose headless plugin
  is empty.

## Principles

- **Files are the truth.** Every editor reads and writes plain RON (or PNG, WAV) in the game's
  folder or an external pack, one item per file where items are many, so git diffs, agents and
  people meet in the same place. No database the studio owns.
- **Schemas, not hand-written forms.** A table's columns, a map object's fields and a script
  node's arguments come from Rust types through `euc_reflect`. A game adds a type; the studio
  edits it with no studio code.
- **One undo, one review.** Every edit is a command on `euc_editor_core`'s dispatcher: undoable,
  journaled, available to agents as `editor_cmd_*`, and staged when an agent makes it.
- **The game is a guest.** The studio runs the game's code only as a child process (Play) or
  through data. It never links a game crate (EDSHELL-D12 stays).
- **Honest greys.** Keep today's rule: what is not built is visible, disabled, and says why.

## The new layout

### The frame

```text
+--------------------+------------------------------------------------------------+
| (leaf) Eucalyptus  |  Pokered  >  Data  >  Species  >  BULBASAUR      [> Play v] |
| [Pokered      v] > |------------------------------------------------------------|
|                    |                                                            |
| GAME               |                                                            |
|  Hub               |                       (workspace)                          |
|  Data              |                                                            |
|  Maps / World      |                                                            |
|  Script & Quests   |                                                            |
|  Assets            |                                                            |
|  Audio             |                                                            |
|  Graphs            |                                                            |
| RUN                |                                                            |
|  Play              |                                                            |
|  Tuning            |                                                            |
| SHIP               |                                                            |
|  Work (3)          |                                                            |
|  Changes (12)      |                                                            |
|  Verify (1)        |                                                            |
|  Builds            |                                                            |
|                    |------------------------------------------------------------|
| (o)(o) 2 agents    | Output | Problems (4) | Agent activity              [^]     |
| Settings           +------------------------------------------------------------+
+--------------------+
```

- The **game switcher** is the top of the sidebar and the breadcrumb starts with the game. The
  GAME group shows only the editors the game uses: a 2D game shows Maps, a 3D game World; a game
  with no dialogue hides Script until someone adds a script.
- **Play** is in the breadcrumb bar on every page (this change already put it beside the
  project name).
- A **bottom dock** (collapsible) holds Output log, Problems and Agent activity on every page,
  instead of only inside World.
- **Engine** moves to Settings > Engine modules (and the finder). **Live** stays reachable from
  the finder and Builds until P6.

### The Game hub (replaces Home as the landing page for a game)

```text
+-----------------------------------------------------------------------------------+
| POKERED  2D · top-down · 1 player                     [> Play]  [Launch options]  |
| An engine reimplementation of the Game Boy RPG ...                                |
|-----------------------------------------------------------------------------------|
| FEATURES                           state        tasks   last change               |
|  Overworld movement                done         -       2 days ago                |
|  Wild battles                      in progress  #212 #213   agent: claude-code    |
|  Trainers                          planned      #220                              |
|  Music and sound                   blocked      #230  needs: chip synth (audio)   |
|  [+ Feature]                                                                      |
|-----------------------------------------------------------------------------------|
| CONTENT                            | DATA SOURCES                                 |
|  151 species  165 moves  97 items  |  pokered-data (external pack, this machine)  |
|  248 maps     47 tilesets          |   C:\...\pokered-data   ok   built 19 Oct    |
|  1,204 texts  0 songs              |   made by pokered-import from pret/pokered   |
|  [Open Data]  [Open Maps]          |  game content/ (in repo)   12 files          |
|-----------------------------------------------------------------------------------|
| DESIGN NOTES (docs/)               | WAITING FOR YOU                              |
|  00 promise   Open                 |  #213 Catch rate formula      review         |
|  04 loop      Open                 |  2 goldens proposed                          |
|  11 open      3 questions          |                                              |
+-----------------------------------------------------------------------------------+
```

- **Features** are the unit a small team plans in: a named slice of the game ("Trainers") with
  its tasks, its files (a write set glob), its acceptance checks and its state. They are a thin
  layer over tasks: a `feature` field on tasks plus `engine/games/<game>/features.ron`. The
  board filters by feature; agents get "work on feature Trainers" as a prompt.
- **Data sources** list the game's content roots: its folder, the shared engine content, and
  external packs from `game.ron`'s `play.inputs` of kind `folder` (generalised into
  `content.sources`), with whether each is present on this machine and how it was made.
- Home stays for the project (all games, the composer), but a game opens on its hub.

### Data tables

The single most useful editor for an RPG, and useful for every game (Sky Pool Drop's rounds,
wind presets, tiers and scores are tables too).

```text
+-----------------------------------------------------------------------------------+
| Data  [Species v]  151 rows   search: type:grass hp>60       [+ Row] [Ask agent]  |
|-------------------------------------------------------------------------------- --|
| TABLES        | #  | name       | types         | hp | atk | def | spd | ... |    |
|  Species  151 | 1  | BULBASAUR  | GRASS POISON  | 45 | 49  | 49  | 45  |     |    |
|  Moves    165 | 2  | IVYSAUR    | GRASS POISON  | 60 | 62  | 63  | 60  |     |    |
|  Items     97 | 3  | VENUSAUR   | GRASS POISON  | 80 | 82  | 83  | 80  |     |    |
|  Types     15 | 4  | CHARMANDER | FIRE          | 39 | 52  | 43  | 65  |     |    |
|  Trainers  -- |  ...                                                              |
|  Encounters   |-------------------------------------------------------------------|
|               | BULBASAUR                          (species/001_bulbasaur.ron)    |
| PROBLEMS (2)  |  learnset: lvl 7 LEECH SEED   lvl 13 VINE WHIP  [+]               |
|  Move "SLAMM" |  evolves: IVYSAUR at 16                                           |
|  not found    |  sprite: [front.png] [back.png]   cry: --                         |
|               |  used by: 6 encounter tables, 2 trainers, Oak's lab script        |
+-----------------------------------------------------------------------------------+
```

- A **table** is a RON file of a list, or a folder of one RON file per row, declared in the
  game's `data.ron`: `(name: "Species", type: "pokered::pack::Species", source: "pack:species/",
  key: "name")`. The type's schema comes from `euc_reflect` (see Module changes).
- Columns are the schema's fields; a nested list (learnset) opens in the row panel. References
  between tables (`Move` names in a learnset) are typed as `Ref<Move>` in the schema, so the
  editor offers a picker, shows **used by**, and the **Problems** list catches dangling ones.
- Filters use the outliner's grammar (`type:`, `name:`), plus comparisons on numbers.
- **Bulk edit** a column across a selection (one undo step), import and export CSV for people
  who balance in a spreadsheet, and a **diff view** against git HEAD.
- A table from an external pack is read-only unless the pack is writable, with a banner saying
  where it comes from and how to regenerate it (`pokered-import`).
- **Ask agent** files a task with the table and the selected rows attached ("balance these
  five moves", "fill in Gen 1 trainers from the disassembly"); the agent writes the files, and
  the table shows the changed cells highlighted as a staged proposal.

### 2D maps (the World page grows a 2D mode)

```text
+-----------------------------------------------------------------------------------+
| Maps  PALLET_TOWN  20x18 blocks  tileset: OVERWORLD     [Paint][Fill][Pick][Obj]  |
|-----------------------------------------------------------------------------------|
| MAPS          |                                                 | TILESET          |
|  > Pallet     |      +----+----+----+                           | [##][~~][..][TT] |
|    Red's 1F   |      |####|....|TTTT|  (warp)  -> REDS_HOUSE_1F | [==][^^][::][  ] |
|    Red's 2F   |      |####|....|TTTT|  (sign)  "PALLET TOWN"    |------------------|
|    Oak's lab  |      +----+----+----+                           | LAYERS           |
|  > Route 1    |        o  (npc: GIRL, wander, text TEXT_1)      |  [x] ground      |
|  > Viridian   |                                                 |  [x] over sprite |
|               |   connections: N ROUTE_1                        |  [x] collision   |
| (world map)   |                                                 |  [x] objects     |
| [mini map]    |                                                 |------------------|
|               |                                                 | SELECTED: npc 3  |
|               |                                                 |  sprite GIRL     |
|               |                                                 |  move: wander    |
|               |                                                 |  speech: TEXT_1  |
+-----------------------------------------------------------------------------------+
```

- Built on `euc_tilemap` (tilesets, blocks, layers) and the existing World docking, outliner
  and inspector. A 2D game's World opens in this mode; the 3D tools stay for 3D games.
- Tools: paint blocks or tiles, fill, pick, rectangle, stamp; object mode places warps, signs,
  NPCs, items and triggers, each a typed object from the game's schema (`MapObject`, `Warp`,
  `Sign`), edited in the inspector.
- **Connections and warps are links you can follow**: double-click a warp to open its target
  map at the arrival point. A **world view** lays out connected maps.
- **Encounter zones** are painted regions bound to a Data table row.
- Collision and "draw over sprites" are layers (the tilemap item in Pokered's
  `engine-improvements.md`), visible as overlays.
- **Play from here** starts the game on this map at the clicked cell: a new `--pie-start` for
  2D (`map`, `x`, `y`), which a game honours or declines in its hello, as the camera start works.

### Script and dialogue, with flags (replaces Story)

```text
+-----------------------------------------------------------------------------------+
| Script  oaks_lab/choose_starter                   [Test from here]   [Ask agent]  |
|-----------------------------------------------------------------------------------|
| SCRIPTS        | when  player talks to OAK  and  not flag GOT_STARTER             |
|  pallet_town   |   say  OAK "Now, RED, which POKeMON do you want?"                 |
|   oak_stops_you|   choose                                                         |
|  oaks_lab      |     "BULBASAUR"  -> give_mon BULBASAUR 5 ; set GOT_STARTER        |
|   choose_starter|    "CHARMANDER" -> give_mon CHARMANDER 5 ; set GOT_STARTER      |
|  reds_house    |     "SQUIRTLE"   -> give_mon SQUIRTLE 5 ; set GOT_STARTER         |
|   mom_heals    |   give_item POKE_BALL 5                                          |
|                |   move OAK to (5, 3)                                             |
| FLAGS          |-----------------------------------------------------------------|
|  GOT_STARTER   | TEXT  OAK_CHOOSE  (text/oaks_lab.ron)       preview: [GB box]   |
|   set by 1     |  "Now, RED, which{n}POKeMON do you want?"                         |
|   read by 4    |  fits: 2 lines x 18 chars  ok                                     |
+-----------------------------------------------------------------------------------+
```

- A script is a list of steps (say, choose, give, set flag, if, move, warp, battle, wait,
  music), stored as RON, run by a small interpreter in `euc_narrative` (or the existing visual
  script graph domain for games that prefer graphs). Steps are typed by the game: a game
  registers its own steps (`give_mon`, `battle_trainer`) with schemas, as it registers data
  types.
- Text is edited with a **live preview in the game's text box** (Pokered's 2 lines by 18
  characters, its character map), so an overflow is caught at edit time, and localisation keys
  come from `euc_ui::loc`.
- **Flags and variables** are declared once (`flags.ron`) with who sets and reads each, like a
  symbol table: rename one and every script follows; an unused or never-set flag is a problem.
- **Test from here** plays the game with a save state that has the flags the script needs.

### Quest flow (story graph)

A graph domain in `euc_editor_graph` over the same flags: nodes are story beats (a script, a
battle, a map reached), edges are the flags that unlock them. It answers "can the player reach
the end?" and "what does a player who skipped X see?" by walking the graph, and agents can use
the same check as a gate. It is a view of the scripts, not a second source of truth: editing an
edge edits the script's condition.

### Music tracker

```text
+-----------------------------------------------------------------------------------+
| Audio  Song: PALLET_TOWN  tempo 144   channels: P1 P2 W N        [> Play] [Loop]  |
|-----------------------------------------------------------------------------------|
| row | Pulse 1      | Pulse 2      | Wave         | Noise   |  INSTRUMENT          |
| 00  | C-4 duty2 v12| E-3 duty1 v8 | C-2 wave1    | --      |   duty  [2]          |
| 01  | ---          | ---          | ---          | hat     |   envelope v12 -1/4  |
| 02  | D-4          | ---          | G-2          | --      |   sweep  off         |
| ... |                                                       |  SONGS               |
+-----------------------------------------------------------------------------------+
```

A tracker for chip songs over the sound-chip synth the audio module still needs (Pokered's
open audio row). Songs are RON note data, the format the importer would convert the
disassembly's music into. It plays in the studio through `euc_audio`. This is valuable to every
retro game and makes the studio's audio story concrete, but it waits on the synth, so it is
later in the roadmap.

### Assets with provenance and external packs (Content grows up)

- Every asset row shows **where it came from**: made in the studio, by an agent (task link),
  third-party with licence (Sky Pool Drop's CC0 sources), or **an external pack** (Pokered's,
  with the importer that made it). Provenance is already recorded beside Sky Pool Drop's files;
  the page reads it.
- **Used by**: which maps, tables and scripts refer to an asset, from the same reference index
  the Data editor builds.
- **Content sources** generalise this change's Play launch inputs: `game.ron`
  `content.sources: [(id: "pack", kind: external, input: "data")]` so the studio reads the pack
  the person pointed Play at, read-only, and never offers to commit it.

### Play in the viewport and live tweaking (Run workspace)

```text
+-----------------------------------------------------------------------------------+
| Play  Pokered  [Standalone|In studio]  [|| ] [>|] [Stop]   tick 18,233   60 Hz    |
|-----------------------------------------------------------------------------------|
|                                            | GAME STATE                           |
|          +------------------------+        |  map   ROUTE_1 (12, 30)              |
|          |                        |        |  flags GOT_STARTER  OAK_PARCEL? no   |
|          |     (game frame,       |        |  party BULBASAUR L7  hp 22/24        |
|          |      pixel-exact)      |        |------------------------------------- |
|          |                        |        | TWEAK (applies live)                 |
|          +------------------------+        |  encounter rate  [=====---] 1.0x     |
|                                            |  text speed      [fast v]            |
| [record replay]  [save state] [load state] |  species BULBASAUR atk [49]          |
+-----------------------------------------------------------------------------------+
```

- **In studio** draws the game's frames in a viewport tab (what `editor.pie.windowed` waits on).
  The game still runs as a child process; it shares its frames through a shared texture or, at
  first, a shared-memory image of the canvas (a 160 by 144 game is tiny), and takes input over
  the same stdin channel the Play protocol already uses.
- **Game state** is what the game reports in its status `detail` (already in the protocol), drawn
  as a tree, plus flags and save data when the game exposes them.
- **Tweak**: edits to a Data table row or a tuning value while the game runs are sent as
  `reload <path>` over the protocol; a game that honours it reloads that file. Everything else
  restarts the game from a save state. This makes balancing a battle a seconds-long loop.
- **Save states** and **replays**: the Play protocol gains `save-state` and `load-state`, so a
  script can be tested from the right moment, and goldens can start from a state.
- **Simulate** means what the game says it means (this change lets a game decline it): for
  Pokered it should run the bot headless once the plugin owns the session; for Sky Pool Drop it
  runs its traversal bot.

### Agent integration per feature

- Every editor has **Ask an agent** with the open item attached (table rows, a map region, a
  script, a song), filing a task on the item's feature. This exists on Graphs; it becomes a
  shared widget.
- Agents get **schemas and references**, not just files: new MCP tools `data_tables`,
  `data_get`, `data_set` (validated against the schema, staged when a studio serves),
  `map_get`, `map_paint`, `script_get`, `script_set`, `flags_list`, all thin wrappers on the
  same commands the editors use.
- **Agent results are staged in the editor**: a changed table shows changed cells, a map shows
  painted tiles tinted, a script shows a diff; accept or reject per item, as History does for
  levels today.
- A feature's **checks** (tests, bot runs, goldens) show on its hub row, so "is Trainers done?"
  has one answer.

### What to remove or merge

| Today | Proposal | Why |
|---|---|---|
| Tasks + Review | **Work**: one page, Board and Review tabs, filtered by game and feature | Same tasks, two pages; review is a view of the board |
| Reports + Goldens | **Verify**: Problems, Gates and trends, Goldens tabs | Both are "does the game still pass?" |
| Engine | Settings > Engine modules, and the finder | An engine developer's page |
| Live | Finder and Builds until P6 | Placeholder in the main path |
| Story | **Script & Quests** | Placeholder becomes the real editor |
| Home | Project home; a game opens on its **Hub** | Home knows tasks, not games |
| World's Preview and Map tabs | Assets (Preview) and the Maps world view | Keeps World about editing |

The sidebar goes from fourteen places to eleven, and the GAME group grows from four to seven
editors that are each a reason to open the studio.

## Roadmap

Each step is shippable on its own, lists why it comes where it does, and the module and spec
changes it needs. Sizes are rough: S is days, M a week or two, L several weeks with agents.

| # | Step | Size | Why now |
|---|---|---|---|
| 1 | Schemas from Rust types (`euc_reflect` derive) | M | Every editor below needs field types, ranges, references and docs from game types |
| 2 | Data tables editor + MCP data tools | L | Every game has tables; Pokered has 600 files of them; agents get a typed place to write |
| 3 | Game hub with features and data sources | M | Makes the studio game-centric; cheap once tables count content |
| 4 | 2D map editor in World | L | Pokered and any tile game; reuses tilemap, docking, inspector |
| 5 | Script and dialogue with flags | L | Moves game logic from Rust to data; the biggest designer unlock |
| 6 | Play in the viewport, game state, live reload, save states | L | Closes the edit-play loop; needs protocol additions |
| 7 | Sidebar regroup and page merges (Work, Verify) | S | Cheap, but after 2 to 5 so the new groups have content |
| 8 | Quest flow graph | M | Needs scripts and flags first |
| 9 | Music tracker | M | Needs the chip synth in audio |
| 10 | Asset provenance and "used by" everywhere | M | Uses the reference index from 2, 4 and 5 |

### 1. Schemas from Rust types

- **euc_reflect**: a `#[derive(Reflect)]` (in a new `euc_reflect_macros`) that produces a
  `TypeSchema`: fields with type, doc comment, default, range and unit attributes
  (`#[reflect(range = 0..=255)]`), enums with variants, `Option`, `Vec`, maps, and `Ref<T>` for
  a key into another table. JSON Schema export from it (the existing `json_schema` grows into
  this), so MCP tools validate with it.
- A `SchemaRegistry` a game fills from a small `schemas` program or a build step that writes
  `engine/games/<game>/schemas.ron`, so the studio reads schemas without linking the game
  (EDSHELL-D12). Pokered: derive on `pack.rs` types.
- **Spec**: `docs/game-engine/modules/core/reflection.md` (derive, schema, registry, export);
  a decision row for "schemas reach the studio as a generated file, not by linking".

### 2. Data tables

- **euc_editor**: `pages/data.rs` (table list, grid with virtual rows like the board, row panel
  through the existing inspector model, problems, CSV import/export, diff to HEAD); commands
  `data.set`, `data.add_row`, `data.remove_row`, `data.bulk_set` on the dispatcher.
- **New crate `euc_editor_data`** (toolkit-free, like `euc_editor_world`): table documents,
  reference index, validation, the commands. Tested headless.
- **euc_engine_mcp**: `data_*` tools, staged through `serve` when a studio serves.
- **Game**: `engine/games/<game>/data.ron` declares tables and sources.
- **Spec**: new `docs/game-engine/modules/editor/data-tables.md` with its settings file
  (`data_tables.settings.ron`: page size, CSV dialect); editor-shell's page list.

### 3. Game hub

- **euc_editor**: `pages/hub.rs`; `features.ron` read and written by `euc_knowledge`; a
  `feature` field on tasks in `euc_agents::TaskMeta` and in `tasks_*` tools.
- `game.ron` grows `content.sources` (generalising `play.inputs`).
- **Spec**: gui README's page table; agents.md's task fields; new-game flow writes an empty
  `features.ron` and a first feature per starter task.

### 4. 2D maps

- **euc_editor_world**: a `TileLevel` document over `euc_tilemap` (cells, layers, objects by
  schema), edits as `WorldEdit`-style commands, a 2D view (orthographic, pixel-exact, through
  the renderer's `Canvas2dFeature` so it looks like the game).
- **euc_tilemap**: multiple layers with draw priority (Pokered's open row), object layers, map
  connections as data.
- **euc_kernel::pie**: `PieStart::Map { map, x, y }`.
- **Spec**: world-editor spec gains a 2D section; tilemap spec gains layers and objects.

### 5. Script, dialogue and flags

- **euc_narrative**: a step interpreter (`ScriptRunner`) with built-in steps (say, choose, set,
  if, wait, warp, move) and game-registered steps with schemas; flags and variables as a typed
  store saved with the game's save data.
- **euc_editor**: `pages/script.rs` (script list, step editor, text box preview through the
  game's font map, flags with set-by and read-by); commands `script.*`.
- **Pokered**: move Oak's grass stop, the starter choice and Mom's heal from `session.rs` into
  scripts; the importer converts the disassembly's simple scripts.
- **Spec**: narrative-cinematics spec's dialogue section becomes scripts and flags; Story page
  entry in gui README.

### 6. Play in the viewport and live tweaking

- **euc_kernel::pie** (protocol 2): `frame` (shared-memory image or texture handle), `input`
  events, `reload <path>`, `save-state <name>`, `load-state <name>`; the hello lists which a game
  honours, as it does for pause and step.
- **euc_editor_core::pie**: the session carries frames and input; `euc_editor` gets a Play
  page with the viewport, game-state tree and tweak panel. `editor.pie.windowed` goes live.
- **euc_client**: a headless frame sink that publishes the canvas to the studio.
- **Spec**: editor-shell PIE section (Play in the viewport, live reload, save states),
  EDSHELL-D12 amended.

### 7. Regroup and merge

- **euc_editor**: `Page::SECTIONS` becomes GAME, RUN, SHIP; Tasks and Review become tabs of one
  page, Reports and Goldens of another; Engine moves under Settings. Shortcuts follow.
- **Spec**: gui README page table; studio.md.

### 8. Quest flow

- **euc_editor_graph_domains**: a `quest` domain whose nodes are scripts and beats and whose
  links are flag conditions, built from the scripts, writing back to them.
- A reachability check as an `euc_verify` gate.

### 9. Music tracker

- **euc_audio**: the chip synth and sequencer (Pokered's open row); a song format in RON.
- **euc_editor**: `pages/audio.rs` with the tracker grid and instrument panel; playback through
  the studio's audio device (the studio's audio playback is on today's not-built list).
- **Pokered importer**: convert the disassembly's music.

### 10. Provenance and used-by

- **euc_asset_db**: provenance records (source, licence, task, importer) read from the files
  beside assets; the reference index from tables, maps and scripts.
- **euc_editor**: Content shows both, and Changes shows a provenance warning for a third-party
  file with no licence record.

## Smaller fixes worth doing along the way

- **A headless page capture.** Tests already drive pages through `egui::Context::run_ui`; a
  `--shot <page> <png>` mode (or `editor_panel_capture`, already in the spec's to-do) that
  rasterises a frame would let agents and reviewers see layouts, and catch layout regressions as
  goldens.
- **Line endings.** The repository has no `.gitattributes` and Git for Windows checks text out
  with CRLF. The studio and loaders cope today, but a `* text=auto eol=lf` rule (with `*.cmd
  eol=crlf`) would make every checkout byte-identical to CI.
- **Stop during a build** kills cargo but not the rustc processes it started on Windows, so the
  next Play can wait on cargo's lock for a few seconds. A job object for the build (Windows) or
  a process group (Unix) would end them all.
- **Pokered's Simulate.** Once the plugin owns the session, Simulate can run the bot headless;
  then remove `modes: ["standalone"]` from its `game.ron`.

## What not to do

- Do not build a general-purpose spreadsheet, a DAW or Tiled. Each editor does the 80% a small
  team needs over the engine's own formats, and stays honest about the rest.
- Do not put game data in a studio database or in `studio.json`. Files in the game's folder or a
  declared pack, always.
- Do not link game crates into the studio to get their types. Generate schemas.
- Do not let agents write around the editors' commands when a studio serves: the staged review
  is what makes agent work safe to accept.
