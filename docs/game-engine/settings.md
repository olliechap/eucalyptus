# Module settings

| | |
|---|---|
| Created | 2026-10-16 |
| Author | Claude Code |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Built: the catalogue, its checks, the studio's Settings page and the `settings_*` tools. Each module makes its settings work as it is built |

Every engine module says what can be configured about it in one file beside its spec:
`docs/game-engine/modules/<group>/<module>.settings.ron`. The studio's Settings page, the engine
MCP server's `settings_*` tools and the engine crates all read those files, so a setting has one
name, one default, one range and one set of rules everywhere. This is README principle 8
("everything reflectable") for settings: [reflection](modules/core/reflection.md) owns the
format, in `mer_reflect::settings`.

A setting that the engine does not read yet is still declared. The studio shows it greyed out
with the phase it arrives in, and the tools refuse to change it, so the full set is visible from
the start and nothing pretends to work.

## 1. Where things live

| What | Where | Written by |
|---|---|---|
| What each module offers | `docs/game-engine/modules/<group>/<module>.settings.ron` | People and agents, reviewed like the spec |
| A game's values | `engine/games/<game>/config/<module>.ron`, only values that differ from the default | The studio, the `settings_set` tool, or by hand |
| Project values (tools, agents, builds) | `config/<module>.ron` at the project root | The same |
| A person's studio preferences | `.eucalyptus/studio.json` (not shared) | The studio |
| A player's choices | The player's machine and profile documents ([player settings](modules/gameplay/player-settings.md)) | The game's menu |

Value files are RON maps, one per module, so two people changing different modules do not touch
the same file:

```ron
// lighting-gi settings that differ from the engine's defaults.
{
    "r.gi.method": "sdf",
    "r.light.ray_tracing": false,
}
```

Per-platform overrides will sit in `config/<platform>/<module>.ron` when packaging needs them.

## 2. The file

```ron
(
    module: "lighting-gi",                   // the spec's file stem
    prefixes: ["r.light.", "r.shadow.", "r.gi."],
    settings: [
        (
            key: "r.gi.method",              // the cvar name, unique in the engine
            name: "Global illumination",     // a few words
            help: "How light that bounces off surfaces is found.",
            section: "Global illumination",  // a heading inside the module
            kind: Choice([
                (value: "baked", name: "Baked probes"),
                (value: "sdf", name: "Software ray tracing", phase: 4),
                (value: "hwrt", name: "Hardware ray tracing", phase: 5),
            ]),
            default: "hwrt",
            tiers: (low: "baked", medium: "sdf", high: "hwrt", ultra: "hwrt"),
            scope: Game,
            player: Machine,
            cost: [Gpu, Vram],
            phase: 2,
            spec: "What to build",           // the spec heading it comes from
        ),
    ],
    rules: [
        (
            when: In("r.gi.method", ["hwrt", "path_traced"]),
            then: On("r.light.ray_tracing"),
            why: "Ray-traced GI needs ray tracing on.",
        ),
    ],
)
```

| Field | Required | Meaning |
|---|---|---|
| `key` | yes | Lower-case words joined by dots. It must start with one of the module's `prefixes`, and no other module may own a longer prefix that matches it |
| `name`, `help` | yes | What a person reads. Help is one or two plain sentences: what it changes and what it costs |
| `section` | no | Groups settings inside the module card, such as `Shadows` or `Debugging` |
| `kind` | yes | `Toggle`, `Int(min, max)`, `Float(min, max)`, `Choice([...])` or `Text`. Text is never a secret |
| `default` | yes | The value with nothing saved. A setting with `tiers` defaults to its value at the default preset |
| `tiers` | no | The value at each quality preset, for settings that scale with quality |
| `unit` | no | `ms`, `Hz`, `m`, `MB`, `%`, `px` and so on |
| `scope` | yes | Where the value is kept: §3 |
| `player` | no | `Machine` or `Profile` when players may change it in the game's menu. The game's value is their default |
| `cost` | no | `Gpu`, `Cpu`, `Vram`, `Latency`, shown beside player rows |
| `restart` | no | The change takes effect at the next start |
| `phase` | yes | The roadmap phase (1 to 7) the spec brings the setting in. A choice may arrive later than its setting, with its own `phase` |
| `live` | no | True once the engine reads it: §6. A choice option with its own `phase` has its own `live` |
| `spec` | yes | The heading in the module spec that describes it, copied exactly, so a reader can check it |

A default the spec does not give is marked with a `//` comment in the file saying it is a
placeholder to review when the module is built.

## 3. Scopes

| Scope | Kept | Changed in |
|---|---|---|
| `Game` | With one game, shared through git | The studio's Settings page for that game; `settings_set` |
| `Project` | For the whole project, shared through git | The studio's Settings page; `settings_set` |
| `Studio` | One person's studio preferences | The studio only. Agents can read them |
| `Session` | Nowhere. Set in a running session and gone when it ends | Play and headless sessions, when they exist |

A `Game` setting with `player` set is also a row in the game's settings menu. The game's saved
value is what a new player starts with.

## 4. Quality presets

`settings.preset` (Low, Medium, High, Ultra) is a [player settings](modules/gameplay/player-settings.md)
row. Every setting that scales with quality gives a value per preset in `tiers`. A setting's
effective value is its default, replaced by its value at the preset in force, replaced by a
saved value. So a game can say "High, but no ray-traced shadows" by saving the preset and one
override.

The studio can preview any preset across every module without saving it.

## 5. Rules

Modules depend on each other. A rule says: whenever `when` holds, `then` must hold too.

| Condition | Holds when |
|---|---|
| `On("key")`, `Off("key")` | The toggle is on or off |
| `Is("key", value)` | The setting has that value |
| `In("key", [values])` | It has one of them |
| `AtLeast("key", n)`, `AtMost("key", n)` | The number is at least or at most `n` |
| `NoMoreThan("a", "b")` | The number `a` is at most the number `b` |
| `SameAs("a", "b")` | Both settings have the same value |
| `Not(cond)`, `All([...])`, `Any([...])` | As named |

A dependency is `when: Is("r.gi.method", "hwrt"), then: On("r.light.ray_tracing")`. A conflict is
`when: On("gameplay.competitive"), then: Off("r.post.framegen")`. A rule with no `when` always
applies: `then: NoMoreThan("net.mtu_floor", "net.mtu_max")` keeps a range in order, and
`then: SameAs("kernel.frames_in_flight", "rhi.max_frames_in_flight")` keeps two modules that
name the same value in step. Rules may name any module's settings; a rule lives in the file of
the module whose spec states it.

The studio shows a broken rule beside the setting, in words, with a button that makes the one
change that fixes it when there is one. `settings_get` lists broken rules for agents. The
checks below require every preset's defaults to break no rule, which is what keeps the modules'
presets consistent with each other.

`gameplay.competitive` is the setting competitive modes key off: the game mode turns it on, and
rendering, audio, input and networking rules say what it forces.

## 6. Live or not yet

`live: true` means the engine reads the setting today. Until then the studio draws its control
greyed out, with the phase it arrives in, and `settings_set` refuses it. A choice works the same
way option by option: `rhi.backend` can be live with wgpu while Vulkan, which arrives in phase 4,
stays greyed out until its option says `live: true`. To make a setting work:

1. Read it in the module's crate, by its key: through the catalogue's resolved values, or through
   a cvar registered under the same name.
2. Set `live: true` in the module's settings file.
3. Run the checks. The check fails if no source file of the module's crates names the key.

## 7. Checks

From `engine/`:

```bash
cargo run -p xtask -- check-settings            # every module
cargo run -p xtask -- check-settings rhi        # one module's problems
```

`cargo test -p mer_knowledge` runs the same check. It fails on a file that does not read, a
spec with no settings file, a duplicate key or prefix, a key outside its module's prefixes, a
default or tier value outside its kind, a rule naming a setting that does not exist, a `spec`
heading the spec does not have, a preset whose defaults break a rule, a live setting no crate
reads, and a saved value its declaration does not accept.

## 8. Who reads them

| Reader | What it does |
|---|---|
| Studio Settings page | Draws every module's settings from the files, in module groups, and the game's player menu; the game's saved values; the preset preview; broken rules with their fix. Greys out what is not live, and files a task to build it. [studio.md](../studio.md) |
| `settings_list`, `settings_get`, `settings_set` | Let any agent find a setting, read the effective values and broken rules for a game, and change a live setting. Changes need `asset.write` and are audited |
| Engine crates | Read their live settings by key from the game's resolved values |
| [Player settings](modules/gameplay/player-settings.md) | Builds the game's menu from the rows with `player` set |

## 9. Adding a setting

1. Describe it in the module's spec, where the behaviour is described.
2. Add it to the module's `.settings.ron` with that heading as `spec`. Give it `tiers` if it
   should follow the quality preset, and a rule for each setting it needs or excludes.
3. Run `cargo run -p xtask -- check-settings`.
4. When the code reads it, set `live: true`.

## 10. What the specs leave open

Writing every module's settings file found places where specs disagree or say too little. Each
file chose a value so the catalogue is complete and its checks pass; these are the choices to
confirm or change. Defaults the specs do not give at all are marked with a placeholder comment in
their file (`grep -n -i placeholder docs/game-engine/modules/*/*.settings.ron`).

| Question | Specs | Chosen for now |
|---|---|---|
| One value named twice | runtime-kernel `kernel.frames_in_flight`, rhi `rhi.max_frames_in_flight` | Both declared; a rule keeps them equal |
| One value named twice | online-services `online.token_ttl_s`, transport `net.token_expiry_s` | Both declared; a rule keeps them equal |
| Layered toggles | platform `plat.mouse_raw` and input `input.mouse_raw`; rhi `rhi.async_compute` and renderer `r.async_compute` | Rules: input's raw mouse needs the platform's, the renderer's async compute needs the RHI's |
| Kernel tick | The code has 120 Hz and 8 catch-up ticks; the spec's cvar table 60 Hz and 4 | The spec's values |
| Time-scale nudge | runtime-kernel says 0.02; netcode NC-D2 asks for 0.05 | 0.02 |
| Input buffer | input says 250 ms in What to build and 0.15 s in its cvar | 0.15 s |
| Sound propagation default | audio-engine's cvar says portals; its High tier is baked probes | Baked, the High tier |
| Render scale floor | post-upscaling says 50 to 100%; player-settings offers Ultra Performance at 33% | 33% to 100% |
| Upscaler choices | post-upscaling has Automatic and an ML upscaler; player-settings' row has neither | post-upscaling's list |
| When rows arrive | player-settings shows motion blur and depth of field at P2, dynamic resolution at P3, HDR at P5; post-upscaling builds them at P4 | P4, when post builds them |
| Phases inside one spec | kernel job pool P2 to P3 or P4; memory frame arena P1, P2 or P4; weather competitive lock P4 or P6; MCP capability tokens P1 or later (EMCP-D10); Perforce-class backend P5 or P7; post-merge rollback P1 or P4 to P6; hitch and memory detectors P3 or P4; material cost gates P6 or P7 | The phase each file's comment names |
| Vehicle extrapolation | vehicles says 150 ms; netcode `netcode.extrapolate_cap_ms.vehicle` says 250 ms | 250 ms in netcode; vehicles declares none |
| Vehicle LOD distance | population runs minimal-tier vehicles kinematic from 150 m; vehicles keeps physics to 400 m | Each spec's own value |
| Animation LOD distances | animation and character rendering use 8, 25, 80 m; animation says they line up with population's 50, 150, 400 m | 8, 25, 80 m |
| Frame budgets | navigation, behaviour and population add to 5.7 ms of a 5 ms simulation budget; world-partition's hard limits add to 1.3 ms of 1.0 ms on the critical path | Each spec's own numbers |
| Competitive time of day | time-weather's cvar says time scale 0; What to build says 1:1 or frozen | A rule allows 0 or 1 |
| Studio preferences | editor-shell says 75 to 250% scale in `~/.meridian/prefs.ron`; the studio keeps 75 to 200% in `.eucalyptus/studio.json` | The studio's |
| Rows with no owner | player-settings lists anisotropy, texture quality, a frame cap and view distance, but no module spec describes them | Not declared |
| Brightness | player-settings' `settings.brightness` and post's `r.post.exposure_compensation` may be the same control | Both declared |
| Dynamic dialogue | narrative's `narrative.dynamic.enabled` is on, but behaviour's intent gate (`ai.intent.enabled`) is off until approved | No rule between them |
| Lists | LOD distance lists (`terrain.lod_ranges_m`, `r.char.lod_distances_m`) have no list kind; other lists became one setting per entry | Text for those two |

