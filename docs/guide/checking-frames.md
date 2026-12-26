# Checking frames

An agent cannot look at a window, so a game should be checkable without one. The engine gives
five ways, from cheapest to most complete.

| Way | When | How |
|---|---|---|
| Test the simulation | Rules, movement, saves | The sim has no client or GPU type; step it in a `#[test]` and assert on its state |
| Draw offscreen in a test | The canvas, the UI and what the game draws | `Client::headless` with `desc.offscreen = true`, step the view, `render_2d`, then `Client::capture` for `(width, height, rgba)`; assert on pixels or save a PNG |
| Screenshots of the real program | A frame after playing, for a person or for review | `--shot PATH` (one settled frame), `--shot PATH@N` (frame N of an offscreen run, repeatable), with `--replay FILE.mrec` to reach a state |
| A film of the real program | An animation or a scripted run | `--film DIR@FROM-TO/EVERY`, alone or with `--replay`; the frames between are played and not drawn |
| Check a frame in the browser | The web build, where screenshots of WebGPU are blank | `ClientDesc::frame_checks = true` and `Client::check_frame(label, &[(name, [x, y])])`; the colours are logged as `euc: frame check ...` lines |

## Offscreen in a test

```rust
let mut desc = ClientDesc::new("Game", "game").two_d();
desc.width = 640;
desc.height = 360;
desc.offscreen = true;
desc.silent = true;
desc.input = View::input();
let mut client = Client::headless(desc)?;
let mut view = View::new(&mut client)?;
for _ in 0..120 { view.advance(&mut client, Vec2::new(1.0, 0.0), 1.0 / 60.0); }
client.features.canvas()?.submit(view.canvas_frame());
client.render_2d(None)?;
assert!(client.renderer.device().take_validation_errors().is_empty());
let (w, h, rgba) = client.capture()?;
```

`euc_renderer::canvas_to_window` turns a canvas pixel into the window pixel to read. On Linux
without a GPU, Mesa's lavapipe (`mesa-vulkan-drivers`) is enough. The starter's view tests and
`examples/tour.rs` are working examples.

## Screenshots after play

`ClientArgs` gives every game `--shot`, `--shot-at`, `--film`, `--record` and `--replay`
([games.md](../games.md#screenshots-after-play)):

```bash
cargo run -p my_game -- --record walk.mrec                 # play to the state you want
cargo run -p my_game -- --replay walk.mrec --shot start.png@0 --shot later.png@240
cargo run -p my_game -- --film walk@60-180/10            # 13 pictures, two seconds of play
```

Frames step 1/60 s apart, so the same frame shows the same thing every run, as long as the game
reads `client.time` or the tick and never the wall clock.

A film draws only each picture and the 8 frames before it. The game's `frame` still runs for
every frame: call `client.render` as usual, and skip costly drawing-only work when
`client.draws_this_frame()` is false. GPU particles move on only in drawn frames; add
`--shot-warm all` to film those.

## Hear a run

`--hear out.wav@10` plays the first ten seconds offscreen, with no sound card needed, and saves what the player
would hear. It goes with `--replay` and with `--shot PATH@N`.

## When a scene file is missing

In development a file that is not there is drawn as a magenta box, with a warning in the log. In tests use
`client.content.require_scene(path)?`, which fails with the path, or turn the boxes off for everything with
`client.content.set_placeholders(false)`.

## An isometric frame on the CPU

An `IsoFrame` is drawn on the CPU, so a test can draw one with no GPU and read
`IsoFrame::rgba()`, or save it with `IsoFrame::to_png(scale)` (euc_iso's `png` feature; `scale`
repeats each pixel so a small frame is easy to look at). Empty pixels take the paper colour when
`set_paper` was called. Any other RGBA8 buffer (a figure sheet, your own composite) saves the
same way with `euc_iso::png::encode(rgba, w, h, scale)`, which returns an error for
an empty size or a wrong length.
