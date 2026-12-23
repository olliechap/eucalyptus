# Start a game

## Make the repository

Use the engine's `games_create` tool (the engine MCP server, [agents.md](../agents.md)) or the
studio's New game page. For a 2D game pick the `2d_top_down` template: the game starts as a copy
of [eucalyptus-2d-starter](https://github.com/olliechap/eucalyptus-2d-starter), pinned to the
engine commit the starter pins, with its `Cargo.lock`, the lean client features and a working
window, test and screenshot. Read the starter's README for what each file does. For a 3D game, read
this page and then [Start a 3D game](start-3d.md).

Making the repository by hand is in [Games in their own repositories](../games.md): one `rev` on
every engine line, the engine's `Cargo.lock` and toolchain at that `rev`, `default-features =
false` on `euc_client` for a 2D game.

## The shape of a game

| Part | What it is | Engine API |
|---|---|---|
| Simulation | The game's state, stepped on the fixed tick, with no client or GPU type, so it tests alone and replays the same | `euc_kernel::TickClock`, `App::step_ticks`; `euc_math::Rng` for randomness |
| Plugin | Owns the sim and steps it on the kernel's `Tick` phase, so the window, Play's Simulate and headless sessions run the same game | `euc_kernel::App`, `AppDesc` |
| View | Implements `euc_client::Game`: each `frame` reads input, steps the ticks that are due, draws, renders | `Client::begin_frame`, `client.input.sample`, `Client::play_ticks`, `Client::render_2d` |
| Program | `main.rs`: parses `ClientArgs` (`--shot`, `--size`, `--silent`, `--replay`, `--record`), takes Play's `--pie` flags, calls `euc_client::run` | `ClientArgs::take`, `ClientDesc::two_d`, `euc_client::run` |

A frame of a 2D view, as the starter writes it:

```rust
fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
    let dt = client.begin_frame();
    client.input.sample(false);              // true while a menu has the input
    let due = self.clock.advance(f64::from(dt));
    self.app.step_ticks(client.play_ticks(due)); // Play may pause or step
    let canvas = client.features.canvas()?.clone();
    canvas.submit(self.canvas_frame());      // a CanvasFrame of CanvasQuads
    client.render_2d(None)?;
    Ok(true)                                 // false quits
}
```

Draw between ticks: keep the position before the last tick and lerp by `TickClock::alpha`, as the
starter's `Sim::presented` does. Read time from `client.time` or the tick, never the wall clock,
or `--replay` and screenshots stop repeating.

A game that keeps its state in an `euc_ecs::World` gives every system it adds a place in the
order: a world runs Deterministic by default, and it refuses to run a schedule where two systems
write the same thing (or one writes what the other reads) with nothing ordering them, naming
each pair. Order a system with `add_system_before`, `add_system_after` or `add_system_between`,
or pin several with `world.chain(ScheduleLabel::Tick, &[..])` (names a world lacks are skipped).
Use `world.allow_ambiguity(a, b)` only where the order really does not matter.
`world.check_schedule(label)` gives the same error without running. The engine's own gameplay
systems run in the order in `euc_gameplay`'s plugin doc.

A game made before the engine had content keys adds one line where it makes its `ClientDesc`:

```rust
desc.content_key = euc_client::content_key!();
```

It changes nothing when the game runs from cargo. In a packaged build the game then loads only
content signed with the key it was packed with ([Web](web.md), "Sign the content"), and a shipping
desktop pack that holds a content package is refused without it.

## Test without a window

`Client::headless` with `desc.offscreen = true` gives a client with a GPU device and no window
(Mesa's lavapipe on a machine without a GPU). Make the view, step it, render, and read the frame
back with `Client::capture`. The starter's `the_view_draws_offscreen` test is the pattern.
[Checking frames](checking-frames.md) has the rest.

## Moving to a newer engine

Change every `rev` together, copy the engine's `engine/Cargo.lock` at the new commit, build, and
read `progress.md` and the build specs of the modules you use ([games.md](../games.md)). Never
run a bare `cargo update`.
