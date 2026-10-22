# Studio

The studio is the Eucalyptus desktop app. You describe what you want, an agent builds it, and you
review the result, all in one window. The studio never runs a model itself: agents such as Claude
Code work through the engine's MCP server ([agents.md](agents.md)) in a terminal the studio opens
for them, and the studio shows what they did. The design behind it is in
[gui/README.md](game-engine/gui/README.md).

## Open it

From `engine/`:

```bash
cargo run -p euc_editor                     # the project around this folder
cargo run -p euc_editor -- --root <folder>  # another project
```

It needs a GPU through Vulkan, Metal or DirectX 12. The root [README](../README.md) lists the
Linux packages.

## First steps

1. **Set your name.** Open Settings (`Ctrl ,`) and type your name under This studio. Tasks you
   file, notes you add and changes you approve carry it. Without a name they say `studio`, and
   work that needs a named person cannot be approved.
2. **Pick the game.** The game the studio shows is under the project name at the top of the
   sidebar. When the project has several games under `engine/games/`, click it to switch. Tasks,
   Content, Changes and Story follow the game you pick, and the studio remembers it for this
   project.

## How work flows

1. **Describe it.** Type on Home and press Enter. It becomes a task on the board, such as `#5`.
2. **Hand it to an agent.** Press **Run**. A terminal opens at the project with Claude Code
   working on the task. It builds the engine's tools first; the first build takes a few minutes.
   Run uses Claude Code, or else the first harness from [agents.md](agents.md) that is installed
   and set up. **Copy command** gives the command to run yourself for any set-up harness, such as
   `claude "Work on Eucalyptus task 5."`
3. **Watch.** The agent moves the task to In progress and adds notes. Each tool call it makes
   shows on Agents, in Home's activity list and in the sidebar footer.
4. **Review.** The agent moves the task to In review with the files it changed and the checks it
   ran. Review it file by file, then press **Approve** to finish it, or **Request changes** with a
   note to send it back.

Only a person can mark a task done.

## Let an agent work in the studio

An agent can also work in the studio you have open, while you watch. Open a level in World, then
turn on **Let agents drive this studio** on the Agents page. Agents connected to the project get
the studio's editor tools: they read the open level and place, move and light things. Each change
is the agent's and is staged: you see it in the level, a toast tells you, and Edit history lists
it as one group per agent run, which you accept or reject. Your own `Ctrl Z` never takes back an
agent's change. The Agents page shows whether the studio is serving, the agents connected and
their recent calls; **Stop serving** ends it at once. The studio opens no network port for this:
the agent's MCP server and the studio pass calls through files in `.eucalyptus/studio/`
([agents.md](agents.md#drive-a-running-studio)).

**Content agents** on the same page file a task for a placement, dressing or lighting
suggestion, with your words, the open level and your selection. **File and run** starts a harness
on it. The agent leaves its suggestion staged and moves the task to review.

## Review

Open a task in review from Home, the board or the Review page. Its detail shows:

- **Evidence**: the files the agent changed, the checks it ran (gates, tests, replays, goldens)
  with pass or fail and a link to each report, its runs, and anything attached.
- **Files**: accept or reject each file on its own, with a note. A batch of sprites or sounds
  can be mostly accepted: the task stays in review until every file is decided, and the rejected
  ones go back to the agent with your notes.
- **Who approves**: the people or roles the task names, plus the owners of any protected area
  its files touch. If you are not one of them, Approve is greyed out and its tooltip says who can.

The **Review** page (`Ctrl 3`) shows everything waiting, grouped by what it was for (game,
milestone, area or chapter) with the riskiest work first: protected areas, work that needs a
named person, failing checks and relaxed gates. Approve a group of low-risk tasks at once, and
look at the spot-check sample the page draws from work that went through without review.

**Changes** (`Ctrl 4`) shows the same files grouped by the task that claims them, by changelist
or by folder, with images before and after side by side and a lock badge on files in a protected
area. Tick a file's box to stage it; right-click it to lock it or move it to a changelist. The
commit box under the list commits the staged files or one changelist: Check runs the pre-submit
checks, and Commit runs them again and commits when nothing blocks it. Pick a done task there and
the button reads Land task, with the task's trailers under the message. Turn on Push to send the
commit straight after. The header has the branch picker, Sync and Push; History shows past
commits with their trailers and files.

Binary files that match `collab.hard_lock_patterns` need a lock to commit, and the studio will not
save over one someone else has locked. Locks are Git LFS locks when the remote offers them, and a
record on this machine otherwise; the chip at the right of the toolbar says which. Sync, Push and
LFS locks are the only things that use the network, and only when you press them.

## Approve goldens

A screenshot gate compares each shot with its golden, the approved image for that test on one
platform, GPU class and build config. Agents propose new goldens on a task; only a person
approves them, and only after marking that task done.

1. Open **Goldens** in the sidebar, under Ship. Its badge counts the proposals waiting.
2. Each proposal shows the proposed image, the approved golden it would replace (if there is
   one) and the difference between them as a heatmap, with its test, variant, platform, GPU
   class, config and task. Click a picture to see it large.
3. **Reject** any that look wrong, with a note saying what. The golden stays as it was.
4. Press **Approve task** on the task above them. It marks the task done under your name, as
   Approve on Tasks does.
5. Press **Approve all**, or **Approve** on each. Every approved image becomes the golden, with
   your name, the time, its task and the goldens it replaced written beside it in `goldens/`.

Approving needs your name in Settings, and the role that owns `goldens` in
`agents/protected-areas.ron` (`qa-lead`) once someone holds it.
Approved goldens are files in the project: commit them with the change they belong to.

## Roles

Two files in the project, shared through git, say who may approve what:

| File | Holds |
|---|---|
| `agents/people.ron` | Roles and the people in them, such as `"network-lead": ["your-name"]` |
| `agents/protected-areas.ron` | Paths only certain roles may approve, such as the netcode crates for the network lead, with why |

Settings shows the roles your name holds and says if either file does not load. The repository
root has commented examples. A task can also name its own approvers. This is not a login: it keeps
honest people from approving what is not theirs, and the history shows who did what.

## Pages

| Page | Use it to |
|---|---|
| Home `Ctrl 1` | File a task, see what waits for you, and see recent agent activity. |
| Tasks `Ctrl 2` | Work the board: filter by kind, game, milestone, area or chapter; review, approve, send back, add notes, cancel, reopen. |
| Review `Ctrl 3` | Review everything waiting, grouped and riskiest first, and approve low-risk work in batches. |
| Changes `Ctrl 4` | Review what changed, stage, lock, commit, sync and push, and read the history. |
| Agents `Ctrl 5` | Set up and launch a harness, see every agent working and every tool call, let agents drive this studio, file content agents' tasks, and try any tool yourself. |
| Engine `Ctrl 6` | See what each engine module has built, how mature it is, what is next, and file a task for it. |
| World `Ctrl 7` | Build levels. Pick a level in the viewport's list or start one with **New level**; the GPU viewport draws it lit, unlit, in wireframe or with colliders. Right drag and WASD fly, Alt drag orbits, F frames the selection. The header picks Select, Move, Rotate, Scale and Place: drag a gizmo handle (type a number while dragging), click or paint shapes and meshes onto surfaces, or drag a mesh or prefab in from Content. The outliner searches with `name:`, `type:` and `tag:`, and hides, locks and isolates. The inspector edits the selected actors together, and makes, edits in place, applies and breaks prefabs. The lighting button previews a time of day or night. **Play** plays the game (see Play below). **Preview** shows any mesh at its real size. The page is docked: drag a panel's tab to move it, split beside another, or close it. **Panels** reopens a closed panel and resets the layout. |
| Story `Ctrl 8` | Chapters, missions, dialogue and the cast. Arrives in phase 5. |
| Content `Ctrl 9` | Browse every asset by kind and folder, with thumbnails and facts. |
| Graphs | Edit material, animation and visual-script graphs, opened from Content. |
| Reports | See problems, soak and matrix trends, replays, captures and crash reports. |
| Goldens | Look at proposed goldens beside the approved ones and approve or reject them (see Approve goldens). |
| Builds | See each platform's package and its certification checklist. |
| Live | See what players run, by environment and region. Arrives in phase 6. |
| Settings `Ctrl ,` | Your name and preferences, every module's settings, and the game's player menu. |

`Ctrl K` searches tasks, assets, modules, settings, changed files and actions. On a Mac, `Ctrl` is
`Cmd`.

### Graphs

Open a material or script graph (`.mgraph`) or an animation graph (`.magraph`) from Content, or
pick one on Graphs. Each open graph is a tab. Right click, `Tab` or `Space` opens the palette at the pointer;
drag from a pin to connect, and pins that fit light up while you drag. A link that cannot work is
refused with the reason, and where the graph allows it a conversion node goes between. Problems
show on their nodes and in the list on the left. The detail panel previews the graph (the
material on a sphere, plane or cube; the animation on a test skeleton you can drive with its
parameters) and edits the selected node. Double-click a state machine node to open it, and a wire
to put a reroute point on it. **Changes** draws what changed since the file was saved. **Lay out**
arranges the graph, or the selection when more than two nodes are selected. Every edit is one undo
step; `Ctrl S` saves. Saving keeps the comments written in the file, each by the node, link or
section it was written next to.

| Keys | Does |
|---|---|
| `Tab`, `Space`, right click | Add a node |
| `Delete`, `Backspace` | Delete the selection |
| `Ctrl C`, `Ctrl V`, `Ctrl D` | Copy, paste, duplicate (pasted nodes get new ids) |
| `Ctrl A`, `Esc` | Select all, select none |
| `C` | Put the selection in a comment box |
| `F`, `Home` | Frame the selection or the whole graph |

**Ask an agent** in the detail panel files a task for your own agent with the graph attached; the
studio calls no model. Explain asks for an explanation as a note on the task. Generate asks for a
changed graph. When your agent writes it back, **Review** opens it as a proposal drawn as changes
to your graph. Nothing changes until you press **Apply**, which is one undo step and keeps edits
you made since, or **Discard**.

### Play

**Play** in World's header plays the game the studio shows, and **Stop** brings you back to the
level as you left it. The arrow beside Play picks a way to play:

- **Standalone** opens the game in its own window, as a player sees it. Close the window or press
  Stop to come back.
- **Simulate** runs the game with no window and no player. Pause, step one tick and resume it
  from the header, and the header shows the tick and what the game reports. A game with no window simulates in Standalone too
  and says so. A game New game makes opens its window in Standalone, with the engine's empty lit
  scene until it draws its own.
- **Start from** picks the player start or the editor camera. A game that cannot start from the
  camera starts at its own start and says so.

Play saves the open level first, builds the game with cargo and runs it as its own program, so
the first Play takes a while; later ones build only what changed. The header says Building with
the seconds so far, then the game's state. The game's lines and the build's are in the Output
log. When the build fails or the game stops early, a message says why, and Play failed stays on
the header until the next Play: hover it for the reason. A level in the game's folder plays in
the game; another level stays in the editor and the game starts at its own. A game's window does not take
pause or step from the studio yet.

Play also sits beside the project name at the top of the sidebar, so a game plays from any
page; a 2D game such as Pokered never needs World open. Stop is in the same place while it runs.

**Launch options** in Play's menu hold what the game needs on this machine. A game lists them in
the `play` block of its `game.ron`: values such as a data pack folder kept outside the
repository, which Play passes to the game as an argument or an environment variable, and the
ways to play it takes. Type each value (a relative path is from the project folder); the window
checks it at once, says how the game gets it, and shows the command Play will run. **More
arguments** are added after the game's own, for you only, such as `--size 640x576`. The values
stay on this machine, in `.eucalyptus/studio-project.json`. While a value the game needs is
missing or wrong, Play says why and opens the options instead of playing. A way to play the game
does not take is greyed out with the game's reason: Pokered plays in its window only, so with
Simulate as your default it opens its window and says so.

```ron
play: (
    args: ["--root", "{game}"],          // for everyone; {project} and {game} are folders
    env: {"GAME_LOG": "{project}/logs"},
    modes: ["standalone"],               // leave out to take Standalone and Simulate
    modes_note: "the game lives in its window.",
    inputs: [
        (id: "data", label: "Data pack", kind: folder, arg: Some("--data"),
         env: Some("POKERED_DATA"), optional: true, expect: Some("pack.ron"),
         help: "The folder pokered-import made."),
    ],
),
```

`kind` is `text`, `folder` or `file`. An `optional` input may stay empty when the game finds the
value itself (Pokered remembers its pack from an earlier `--data`).

The default way to play, where Play starts and how it builds (like the studio, debug or
optimised) are in Settings, under Play in editor. The server modes, network conditions and
replays are greyed out until phases 3 and 6.

### New game

Pick New game in the game switcher under the project name, on Home, or in `Ctrl K`. It asks one
short question per step: the name, 2D or 3D, the camera, who plays, how big the world is, the
systems it needs, the machines and platforms it should run on, and an optional sentence about it.
Each answer says what it does; answers from a later phase are greyed out with the phase. The
Systems step is optional: tick wind and weather, people who walk around and react, or camera moves
and cutscenes, and each adds its engine modules (`time-weather`; `navigation` and `behavior`;
`narrative-cinematics`) to the game. Leave them all unticked if it needs none; a module can be
added later. The last step lists the modules the game uses and leaves out, every setting value that
differs from the engine's (hover a name for its key), the quality preset, the files and the starter
tasks. Nothing is written until Create. Create makes `engine/games/<name>/` as a plugin crate in
the workspace with `game.ron`, `config/`, `content/` and design notes that are all Open, files the
starter tasks, and shows the new game. The crate has a small program, named after the folder, so
the new game runs from Play straight away: until it has a window, Standalone and Simulate both run
it with no window, and you can pause, step and stop it. Values the engine does not read yet wait in `game.ron`. The
questions are data in `docs/game-engine/new-game.ron`, and agents get the same flow from the
`games_*` tools. The new game's README says it has no gameplay code and that its design notes are
all Open. Once the game has code or a note is marked Decided,
`cargo run -p xtask -- check-settings` reports those lines, and
`euc_knowledge::new_game::refresh_readme` drops them.

| Keys | Does |
|---|---|
| `Ctrl K` | Search everything |
| `Ctrl N` | New task |
| `Ctrl B` | Show or hide the sidebar |
| `Ctrl 1` to `Ctrl 9` | Home, Tasks, Review, Changes, Agents, Engine, World, Story, Content |
| `Ctrl ,` | Settings |
| `Enter`, `Shift Enter` | Add the task; new line in the composer |
| `Tab`, `Space` | Move between controls; press the focused one |
| `Esc` | Close the detail panel or the search; in World, clear the selection, then close an open prefab |
| Drag the detail's edge | Resize the detail. Left and Right, once the edge is focused, move it by a step. Home and End jump to its widest and narrowest. Double-click restores the usual width |
| `Q` `W` `E` `R` `P` | World: Select, Move, Rotate, Scale and Place |
| `Ctrl S`, `Ctrl D`, `Delete` | World: save the level, duplicate, delete |
| Arrow keys, `Page Up`, `Page Down` | World: nudge the selection one grid step |
| `F5` | Look for changes on disk now |
| `Alt P`, `Shift F5`, `F10` | Play, Stop, and step one tick while Simulate runs |

## Undo and the edit history

Settings changes, inspector edits, cvar switches and level edits are edits: `Ctrl Z` takes back your last one,
and `Ctrl Shift Z` or `Ctrl Y` does it again. Undo only takes back your own edits, never a
collaborator's or an agent's. Edits made close together on one slider are one step. **Edit
history** on the World page lists every edit with who made it and when; an agent's edits wait
there for you to accept or reject while the project asks for review. The inspector edits several
selected settings of one kind at once, and refuses a value outside a setting's range with the
reason. **Output log** shows the studio's log, filtered by level and searched by text.

## Settings

The Settings page draws every engine module's settings from the files beside the specs
([settings.md](game-engine/settings.md)), so it always matches what the engine declares.

| Place | Shows |
|---|---|
| This studio | Your name and its roles, your preferences (theme, interface size, and the rest as the editor grows), the project's folders, shortcuts |
| Player menu | Every row a player can change in the game's own menu, split into what is kept per machine and per player |
| A module group | Every setting of Rendering, Audio, Networking and the rest, one card per module |

- **Greyed out** means the engine does not read the setting yet. Hover it to see the phase that
  brings it, or open it and press **File a task** to have an agent build it. Theme and interface
  size work today.
- **Preset** shows every module at Low, Medium, High or Ultra without saving anything. Ray tracing,
  for example, is on at High and Ultra and off below.
- **Rules** say how modules depend on each other, such as hardware ray-traced GI needing ray
  tracing on. A broken rule is listed at the top of the page with the change that fixes it.
- Click a setting for its detail: its value and where it came from, its value at each preset, its
  options and the phase each arrives in, its rules, and the spec heading it comes from.

Game settings are saved in `engine/games/<game>/config/` and project settings in `config/`, one
file per module with only the values that differ from the default. Agents change the same files
with the `settings_set` tool.

## Where it keeps things

Your own preferences (name, theme, interface size, the sidebar, panel layouts) are the same in every project.
They live in `studio.json` in your user settings folder:

| System | Folder |
|---|---|
| Any, when set | `$EUCALYPTUS_CONFIG_DIR` |
| Linux | `$XDG_CONFIG_HOME/eucalyptus`, else `~/.config/eucalyptus` |
| Windows | `%APPDATA%\Eucalyptus` |
| macOS | `~/.config/eucalyptus` |

Settings shows the exact path. Everything else is in `.eucalyptus/` at the project root, which git
ignores, apart from the roles files in `agents/`.

| Path | Holds |
|---|---|
| `.eucalyptus/tasks/<id>.json` | One file per task, written by the studio and by agents |
| `.eucalyptus/audit.jsonl` | Every tool call, from agents and from the studio's tool playground. Older calls roll into `audit.1.jsonl` to `audit.7.jsonl` |
| `.eucalyptus/studio-project.json` | The game you picked for this project, and each game's launch options on this machine |
| `.eucalyptus/changelists/` | Your changelists, one file each (studios before the rename kept them in `.meridian/changelists/`, which moves here on its own) |
| `.eucalyptus/journal/` | Every edit of each studio session, newest 20 sessions kept. The studio does not read it back yet |
| `.eucalyptus/launch/` | The scripts Run and Launch give the terminal. Safe to delete. |
| `.eucalyptus/studio/` | While the studio lets agents drive it: who is at it, its editor tools, and agents' calls and results. Gone when it stops, apart from the empty folders |
| `.eucalyptus/graph_usage.ron` | Your favourite and most used graph nodes, for the palette |
| `.eucalyptus/graph-requests/` | One folder per Explain or Generate request: the graph as it was, the request, and the proposal your agent writes back |
| `agents/people.ron`, `agents/protected-areas.ron` | Roles and protected areas, shared through git |
| `goldens/` | Approved goldens: each image by its hash in `objects/`, and in `index/` a record per test, variant, platform, GPU class and config of who approved it, when, on which task, and what it replaced. Shared through git |
| `verify/golden-proposals/` | Proposed goldens, one folder each with the image and where it stands, and, when it would replace a golden, that golden and the heatmap. Shared through git |

The studio looks for changes every second, so a task an agent moves shows up on its own.

## Not built yet

Greyed-out controls are features the layout is ready for. Hover one to see what it waits on and
the phase it arrives in: Play's server modes and Play in the viewport, network conditions, Measure, the world and city maps, audio playback, Import and Generate, Commit, the merge
queue, landing an approved task, stopping or pausing agents and their cost, packaging and
certification, roll back and drain region, the Story and Live pages, switching projects, the
high-contrast theme, and every setting the engine does not read yet. Run and Launch are greyed out
only until a harness is installed and set up. [gui/README.md](game-engine/gui/README.md) says when
each arrives. [studio-proposal.md](studio-proposal.md) proposes where the studio goes next for
making whole games: a game hub, data tables, 2D maps, scripts with flags and Play in the
viewport.

## If something is wrong

- **The window does not open.** `wgpu` found no GPU. On Linux, install a Vulkan driver such as
  `mesa-vulkan-drivers`.
- **The text looks plain.** The studio uses the system font. It prefers SF Pro, Segoe UI or
  Inter; Settings shows which font it found.
- **Approve is greyed out.** Hover it. The task needs a named person (set your name in
  Settings) or a role someone else holds (`agents/people.ron`). A role nobody holds yet lets
  anyone with a name approve.
- **Claude Code lists the `eucalyptus` server as failed.** The server was still compiling when
  Claude Code gave up waiting. Build it once (see [agents.md](agents.md)), then run `/mcp` in
  Claude Code to reconnect. Run builds it before it starts Claude Code, so this only happens when
  you start Claude Code yourself.
- **An agent says no studio is serving.** Turn on **Let agents drive this studio** on Agents.
  If it says another studio is serving, close the other studio on this project; this one starts
  serving within a few seconds of the other stopping.
- **Play says the build needs a download.** Play builds offline, because the studio uses the
  network only when you press Sync, Push or a lock. Run `cargo fetch` in `engine/` once, then
  press Play again.
- **Play is greyed out.** Hover it. The project has no game under `engine/games/`, or a game is
  already running: Stop it first.
- **Play opens Launch options instead of playing.** The game needs a value on this machine, such
  as Pokered's data pack folder, and it is missing or wrong. The window says which and why.
- **The game says it cannot find its data.** Set the folder in Play's Launch options, or check
  the path the window shows under Play runs.
- **Run says the terminal did not open.** On macOS Run uses Terminal, and on Windows a new
  console window. On Linux it uses `$TERMINAL` if set, then the desktop's terminal. Set
  `TERMINAL` to your terminal's program, such as `TERMINAL=kitty`, before you open the studio.
