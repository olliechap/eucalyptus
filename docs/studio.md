# Studio

The studio is the Eucalyptus desktop app. You describe what you want, an agent builds it, and you
review the result, all in one window. The studio never runs a model itself: agents such as Claude
Code work through the engine's MCP server ([agents.md](agents.md)) in a terminal the studio opens
for them, and the studio shows what they did. The design behind it is in
[gui/README.md](game-engine/gui/README.md).

## Open it

From `engine/`:

```bash
cargo run -p mer_editor                     # the project around this folder
cargo run -p mer_editor -- --root <folder>  # another project
```

It needs a GPU through Vulkan, Metal or DirectX 12. The root [README](../README.md) lists the
Linux packages.

## How work flows

1. **Describe it.** Type on Home and press Enter. It becomes a task on the board, such as `#5`.
2. **Hand it to an agent.** Press **Run**. A terminal opens at the project with Claude Code
   working on the task. It builds the engine's tools first; the first build takes a few minutes.
   Run uses Claude Code, or else the first harness from [agents.md](agents.md) that is installed
   and set up. **Copy command** gives the command to run yourself, such as
   `claude "Work on Eucalyptus task 5."`
3. **Watch.** The agent moves the task to In progress and adds notes. Each tool call it makes
   shows on Agents and in Home's activity list.
4. **Review.** The agent moves the task to In review. Read the diff on Changes, then open the task
   and press **Approve** to finish it, or **Request changes** with a note to send it back.

Only a person can mark a task done.

## Pages

| Page | Use it to |
|---|---|
| Home `Ctrl 1` | File a task, see what waits for your review, and see recent agent activity. |
| Tasks `Ctrl 2` | Work the board: approve, send back, add notes, cancel, reopen. |
| World `Ctrl 3` | Look at a mesh from any angle. Drag to orbit, scroll to zoom, double-click to reset. |
| Content `Ctrl 4` | Browse every asset by kind and folder, with thumbnails and facts. |
| Changes `Ctrl 5` | Read what changed since the last commit, file by file. |
| Agents `Ctrl 6` | Set up and launch a harness, see every tool call, and try any tool yourself. |
| Engine `Ctrl 7` | See what each engine module has built and what is next, and file a task for it. |
| Settings `Ctrl ,` | Every module's settings, the game's player menu, and your own studio preferences. |

`Ctrl K` searches tasks, assets, modules, settings, changed files and actions. On a Mac, `Ctrl` is
`Cmd`.

| Keys | Does |
|---|---|
| `Ctrl K` | Search everything |
| `Ctrl N` | New task |
| `Ctrl B` | Show or hide the sidebar |
| `Ctrl 1` to `Ctrl 7` | Go to a page |
| `Ctrl ,` | Settings |
| `Enter`, `Shift Enter` | Add the task; new line in the composer |
| `Esc` | Close the detail panel or the search |
| `F5` | Look for changes on disk now |

## Settings

The Settings page draws every engine module's settings from the files beside the specs
([settings.md](game-engine/settings.md)), so it always matches what the engine declares.

| Place | Shows |
|---|---|
| This studio | Your preferences (theme, interface size, and the rest as the editor grows), the project's folders, shortcuts |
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

All of it is in `.eucalyptus/` at the project root, which git ignores.

| Path | Holds |
|---|---|
| `.eucalyptus/tasks/<id>.json` | One file per task, written by the studio and by agents |
| `.eucalyptus/audit.jsonl` | Every tool call, from agents and from the studio's tool playground |
| `.eucalyptus/studio.json` | Theme, interface size, and whether the sidebar is open |
| `.eucalyptus/launch/` | The scripts Run and Launch give the terminal. Safe to delete. |

The studio looks for changes every second, so a task an agent moves shows up on its own.

## Not built yet

Greyed-out controls are features the layout is ready for. Hover one to see what it waits on:
Play, levels and the transform tools, Import and Generate, Commit, switching projects,
collaboration, packaging, the high-contrast theme, and every setting the engine does not read yet. Run and Launch are greyed out only until a
harness is installed and set up.
[gui/README.md](game-engine/gui/README.md) says when each arrives.

## If something is wrong

- **The window does not open.** `wgpu` found no GPU. On Linux, install a Vulkan driver such as
  `mesa-vulkan-drivers`.
- **The text looks plain.** The studio uses the system font. It prefers SF Pro, Segoe UI or
  Inter; Settings shows which font it found.
- **Claude Code lists the `eucalyptus` server as failed.** The server was still compiling when
  Claude Code gave up waiting. Build it once (see [agents.md](agents.md)), then run `/mcp` in
  Claude Code to reconnect. Run builds it before it starts Claude Code, so this only happens when
  you start Claude Code yourself.
- **Run says the terminal did not open.** On macOS Run uses Terminal, and on Windows a new
  console window. On Linux it uses `$TERMINAL` if set, then the desktop's terminal. Set
  `TERMINAL` to your terminal's program, such as `TERMINAL=kitty`, before you open the studio.
