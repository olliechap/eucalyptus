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
format, in `euc_reflect::settings`, and the reader and writer of the files, in
`euc_reflect::settings::files` behind its `project-files` feature (REFL-09).

A setting that the engine does not read yet is still declared. The studio shows it greyed out
with the phase it arrives in, and the tools refuse to change it, so the full set is visible from
the start and nothing pretends to work.

## 1. Where things live

| What | Where | Written by |
|---|---|---|
| What each module offers | `docs/game-engine/modules/<group>/<module>.settings.ron` | People and agents, reviewed like the spec |
| A game's values | `engine/games/<game>/config/<module>.ron`, only values that differ from the default | The studio, the `settings_set` tool, or by hand |
| Project values (tools, agents, builds) | `config/<module>.ron` at the project root | The same |
| A person's studio preferences | `studio.json` in the person's user settings folder, the same in every project (not shared; see the studio's repository) | The studio |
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
| `phone` | no | The value at the Phone preset. Without it a setting takes its Low value there, else its default, so give one only where that is still too much for a phone |
| `unit` | no | `ms`, `Hz`, `m`, `MB`, `%`, `px` and so on |
| `scope` | yes | Where the value is kept: §3 |
| `player` | no | `Machine` or `Profile` when players may change it in the game's menu. The game's value is their default |
| `cost` | no | `Gpu`, `Cpu`, `Vram`, `Latency`, shown beside player rows |
| `restart` | no | The change takes effect at the next start |
| `phase` | yes | The roadmap phase (1 to 7) the spec brings the setting in. A choice may arrive later than its setting, with its own `phase` |
| `live` | no | True once the engine reads it: §6. A choice option with its own `phase` has its own `live` |
| `spec` | yes | The heading in the module spec that describes it, copied exactly, so a reader can check it |
| `first_launch` | no | A value written into the profile when the game starts with neither settings file present (a true first launch, never after a file was set aside). It is written without a roaming stamp, so a profile from another device replaces it. Reset, a lost file and a missing row all give `default` |

A `Choice` option may say `offered: false`: the menu shows it only while it is the value in force
and never offers it, and no menu, tool, game or project value can set it. Only `first_launch`
writes it.

When the spec gives no default or range, the file chooses one and a `//` comment above the
setting says so and why. A later change to that value is a normal settings change.

## 3. Scopes

| Scope | Kept | Changed in |
|---|---|---|
| `Game` | With one game, shared through git | The studio's Settings page for that game; `settings_set` |
| `Project` | For the whole project, shared through git | The studio's Settings page; `settings_set` |
| `Studio` | One person's studio preferences | The studio only. Agents can read them |
| `Session` | Nowhere. Set in a running session and gone when it ends | The session's values: what Play or `session_open` opens it with, and `session_set` while it runs |

A `Game` setting with `player` set is also a row in the game's settings menu. The game's saved
value is what a new player starts with.

## 4. Quality presets

`settings.preset` (Phone, Low, Medium, High, Ultra) is a [player settings](modules/gameplay/player-settings.md)
row. Every setting that scales with quality gives a value for Low to Ultra in `tiers`; Phone, which
phones and tablets start on, takes the Low value unless the setting gives one in `phone`. A setting's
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

1. Read it by its key: through the catalogue's resolved values, or through a cvar registered
   under the same name. Usually the module's own crate reads it, but any engine crate may:
   `gameplay.competitive` is the gameplay framework's, and the RHI and terrain ground cover read
   it.
2. Set `live: true` in the module's settings file.
3. Run the checks. The check fails if no source file of any engine crate
   (`engine/crates/<group>/<crate>/src/`) names the key as a string literal, `"r.shadow.method"`.
   It names the crates that read a setting only from outside its module (SET-13).

A `Session` setting is never saved. It takes its value from the session: the values a session opens
with (the studio's Play, `session_open`'s `settings`, a test, or a server's launch arguments), or
`session_set` while it runs. A `Session` setting with `restart` is fixed when the session opens.
Like any other setting it is `live` once a crate reads it, from the session's resolved values.

A setting that weakens security (accepting dev tokens, skipping validation) is a `Session` setting
with `restart`. Its crate reads it only in builds with the `tools` feature, never from saved or
remote values, and has a test that a build without `tools` ignores it; telemetry's `LOCKED_CVARS`
lists it.

In code, `euc_reflect::settings::SessionValues` holds a session's values (REFL-10). It checks each
one against the catalogue (the key exists, it is a `Session` setting, it is live, the value fits
its kind), refuses a change to a `restart` setting once the session is open, and layers the values
last over the resolved values, as `Source::Session`. It writes no file.

## 7. Checks

From `engine/`:

```bash
cargo run -p xtask -- check-settings            # every module
cargo run -p xtask -- check-settings rhi        # one module's problems
```

`cargo test -p euc_knowledge` runs the same check. It fails on a file that does not read, a
spec with no settings file, a duplicate key or prefix, a key outside its module's prefixes, a
default or tier value outside its kind, a rule naming a setting that does not exist, a `spec`
heading the spec does not have, a preset whose defaults break a rule, a live setting no engine
crate reads, a setting constant whose key no settings file declares (a `&str` constant whose doc
comment opens with its own value, `` /// `foliage.groundcover_distance_m` (live): … ``, under a
module's prefix), a saved value its declaration does not accept, a value file holding a `Session` key
(reported as a key of another scope), a saved value that is not offered, and a
`first_launch` that is not an option of a player profile choice.

It also checks `docs/game-engine/new-game.ron`, the questions a new game is made from: every
module and key it names exists, every value fits its setting and is a game setting, each question
has a recommended answer that can be picked today, every answer set picks one template, and no
answer set that can be picked today breaks a rule at any preset. A new game saves an answer's
value in `config/<module>.ron` only when the setting is live; the others wait in its `game.ron`.

## 8. Who reads them

| Reader | What it does |
|---|---|
| Studio Settings page | Draws every module's settings from the files, in module groups, and the game's player menu; the game's saved values; the preset preview; broken rules with their fix. Greys out what is not live, and files a task to build it (the studio is in its own repository) |
| `settings_list`, `settings_get`, `settings_set` | Let any agent find a setting, read the effective values and broken rules for a game, and change a live setting. Changes need `asset.write` and are audited |
| Engine crates | Read their live settings by key from the game's resolved values |
| [Player settings](modules/gameplay/player-settings.md) | Builds the game's menu from the rows with `player` set |

## 9. Adding a setting

1. Describe it in the module's spec, where the behaviour is described.
2. Add it to the module's `.settings.ron` with that heading as `spec`. Give it `tiers` if it
   should follow the quality preset, and a rule for each setting it needs or excludes.
3. Run `cargo run -p xtask -- check-settings`.
4. When the code reads it, set `live: true`.

### What stays a constant

Resolution (delegated review, 2026-11-14; reviews/onln16-pr428-review.md, "Settings or
constants"). Not every number in the code is a setting:

- **A setting** is a value that someone other than the engine's developers is expected to
  choose: a game designer (party size, mint rates) or an operator, for what depends on the
  deployment (capacity, timeouts, the proxy in front, a beacon's global rate). It goes in
  `<module>.settings.ron`, and is live only when the code reads it by key.
- **A named constant** is a value that is part of a protocol, an SDK contract or a safety rule
  a review set: wire sizes, how the handshake limiter keys a source and its bucket count (its rate
  and burst became settings by `reviews/crowd-ruling.md`), a bucket that must sit above the SDK's own
  poll cadence, the invite anti-harassment bucket. Changing it is an engine change that needs
  review, not a deployment choice. Its doc says why it is not a setting, and a test ties it to
  what it protects.

"Never in a constant of its own" in AGENTS.md is about tunables; a constant of the second kind
does not break it.

## 10. Where the specs disagreed

Writing every module's settings file found places where specs disagreed or said too little. These
were decided on 2026-10-16, and the specs now agree with the files. Where a spec gives no default
or range, its settings file chose one and its comment says why.

| Question | Decision |
|---|---|
| One value named twice: runtime-kernel `kernel.frames_in_flight` and rhi `rhi.max_frames_in_flight` | Both declared; a rule keeps them equal, and each spec says so |
| One value named twice: online-services `online.token_ttl_s` and transport `net.token_expiry_s` | Both declared; a rule keeps them equal, and each spec says so |
| Layered toggles: `plat.mouse_raw` and `input.mouse_raw`; `rhi.async_compute` and `r.async_compute` | Rules: input's raw mouse needs the platform's, the renderer's async compute needs the RHI's |
| Kernel tick: the code and the phase 1 plan say 120 Hz and 8 catch-up ticks; the kernel's cvar table said 60 Hz and 4 | 120 Hz and 8, the same 66 ms catch-up window. A networked session runs at the server's `netcode.tick_hz` from connect, so no rule ties the two |
| Input buffer: 250 ms in What to build, 0.15 s in the cvar | 0.15 s |
| Sound propagation default: the cvar said portals; the High tier is baked probes | By tier: direct, portals, baked, baked |
| Render scale floor: post-upscaling said 50 to 100%; player settings offers Ultra Performance at 33% | 33% to 100%. Dynamic resolution keeps its own 50% floor |
| Upscaler choices: post-upscaling has Automatic and an ML upscaler; player settings had neither | Post-upscaling's list. Automatic is the default; the ML upscaler needs a person's approval |
| When rows arrive: player settings showed motion blur and depth of field at P2, dynamic resolution at P3, HDR at P5 | P4, when post builds them |
| Phases inside one spec: kernel job pool, memory frame arena, weather competitive lock, MCP capability tokens, a Perforce-class backend, post-merge rollback, hitch and memory detectors, material cost gates | The phase in the settings file |
| Vehicle extrapolation: vehicles said 150 ms; netcode's vehicle cap is 250 ms | 250 ms, netcode's |
| Vehicle LOD distance: population runs Minimal-tier traffic kinematic; vehicles keeps physics to 400 m | Each spec's own value |
| Animation LOD distances: 8, 25 and 80 m, said to line up with population's tiers | 8, 25 and 80 m; a Minimal pedestrian is PhaseOnly at any distance |
| Competitive time of day: the cvar said 0; What to build said 1:1 or frozen | 0 or 1, kept by a rule |
| Studio preferences: the spec said 75 to 250% in `~/.meridian/prefs.ron` | 75 to 200% in `studio.json` in the user settings folder, as the studio does |
| Rows with no owner: anisotropy, texture quality, a frame cap and view distance | Not declared until a module spec owns them |
| Brightness: `settings.brightness` and `r.post.exposure_compensation` | Both declared |
| Dynamic dialogue: `narrative.dynamic.enabled` is on; behaviour's `ai.intent.enabled` is off until approved | No rule between them |
| Lists: `terrain.lod_ranges_m` and `r.char.lod_distances_m` | Text, until the format has a list kind |
| Play modes: editor-shell put dedicated-server Play at v2 (P5); phase 3 M1 needs it, and phase 1 M4 needs Play | `editor.pie.default_mode` arrives at P1 with standalone; simulate only at P2; listen server and dedicated server at P3, with phase 3 M1's transport and replication (listen server was P2 until Play v1 showed it needs them) |

Two questions stay open. They are on the module review's list for a person to decide, and each
settings file holds its spec's current value until then.

| Question | Specs | In the files |
|---|---|---|
| Time-scale nudge | runtime-kernel said 0.02, which settles in about 2.5 s against a 2 s target; netcode NC-D2 asks for 0.05 | 0.05 (see the resolution below) |
| Frame budgets | navigation, behaviour and population add to 5.7 ms of a 5 ms simulation budget; world-partition's hard limits add to 1.3 ms of 1.0 ms on the critical path | Each spec's own numbers |

Time-scale nudge. Resolution (delegated review, 2026-11-06): 0.05 by the Decision Maker under Ollie's delegation of person-only calls; reasoning in reviews/netc01-expansion-review.md Q1. `kernel.max_time_scale_nudge` and `DEFAULT_MAX_TIME_SCALE_NUDGE` are 0.05 from NETC-01. Ollie may override it.
