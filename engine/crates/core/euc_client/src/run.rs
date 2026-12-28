//! The window's event loop: a game's frames, input and focus, until the player quits.

use euc_platform::time::Instant;
use euc_platform::{now_ns, raw_from_device_event, raw_from_window_event};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

use crate::client::{Client, ClientDesc};
use crate::loading::MakeStep;
#[cfg(not(target_arch = "wasm32"))]
use crate::loading::{LoadProgress, OPENING_SHARE};
#[cfg(not(target_arch = "wasm32"))]
use crate::making::LoadingPicture;
#[cfg(not(target_arch = "wasm32"))]
use crate::opening::{Opening, Polled, Told, POLL_EVERY};

/// A game in a client window. The client owns the window, the GPU, the renderer and its
/// features, the player's settings, input and sound; the game owns its world, its scene, its
/// camera and what it draws on top, and draws each frame with [`Client::render`].
pub trait Game {
    /// Called once the client has applied the player's settings, before the first frame:
    /// start where the command line asks, such as straight into a level.
    fn start(&mut self, client: &mut Client) -> Result<(), String> {
        let _ = client;
        Ok(())
    }

    /// One frame. A frame of play starts with [`Client::begin_frame`] and samples input with
    /// [`crate::Input::sample`]; it steps the world, submits the UI, and draws with
    /// [`Client::render`]. Return `Ok(false)` when the player quits. An error closes the
    /// window and [`run`] returns it.
    fn frame(&mut self, client: &mut Client) -> Result<bool, String>;

    /// The window gained or lost focus, such as to pause. The client has already told the
    /// audio engine, which mutes on focus loss as the player's settings say.
    fn focus(&mut self, client: &mut Client, focused: bool) {
        let _ = (client, focused);
    }
}

/// Opens a client window as `desc` says, makes the game in it with `make`, and runs it until
/// the player quits or closes the window. `make` builds the game's world and scene in the
/// client; the client then applies the player's settings and calls [`Game::start`].
///
/// With `desc.offscreen` (a `--shot` run), there is no event loop and no window: the game runs
/// on a headless GPU device ([`Client::headless`]), frame after frame, until it returns false,
/// so a screenshot works on a machine that cannot open a window. A run with frame shots
/// ([`ClientDesc::shots`]) ends once the last is saved, and fails when the game stops first or
/// a shot's frame ends without a draw.
///
/// ```no_run
/// use euc_client::{Camera, Client, ClientDesc, Game};
/// use euc_math::{DVec3, WorldPos};
///
/// struct Orbit;
///
/// impl Game for Orbit {
///     fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
///         client.begin_frame();
///         client.input.sample(false);
///         let t = client.time as f64 * 0.1;
///         let eye = WorldPos(DVec3::new(10.0 * t.cos(), 4.0, 10.0 * t.sin()));
///         client.render(&Camera::looking_at(eye, WorldPos::ORIGIN, 1.0), None)?;
///         Ok(true)
///     }
/// }
///
/// euc_client::run(ClientDesc::new("Orbit", "orbit"), |_client| Ok(Orbit)).unwrap();
/// ```
///
/// In a browser (wasm32) the page owns the event loop: `run` starts the game on the page's
/// canvas (the `<canvas id="euc-canvas">` when the page has one, else a new one appended to the
/// body) and returns at once, and the game runs from the browser's animation frames. A page has
/// no files, so a game with a content package ([`crate::content_source`]) has it fetched whole
/// first, its progress on the page's loading line (`<p id="euc-status">`), and starts on it in
/// memory; the line goes once the game has started (IO-16). The page's GPU device arrives
/// asynchronously, so the game is made once it has (RHI-33). An error, or a panic, goes to the
/// browser's console, and to the loading line before the game has started, and the game stops.
///
/// `make` runs on the window's thread, which answers nothing meanwhile: a game that takes long
/// to make is made in steps with [`run_in_steps`].
#[cfg(not(target_arch = "wasm32"))]
pub fn run<G, F>(desc: ClientDesc, make: F) -> Result<(), String>
where
    G: Game,
    F: FnOnce(&mut Client) -> Result<G, String>,
{
    if desc.offscreen {
        return run_offscreen(desc, make);
    }
    run_window(desc, in_one_step(make), 1.0)
}

/// [`run`] for a game that takes long to make (KERN-61): `make` does a small piece of the work
/// each time it is called and gives [`MakeStep::NotYet`], with how far it is and a line of text,
/// until it gives [`MakeStep::Done`]. Between two calls the window answers and shows the loading
/// bar, which the client's opening filled halfway, with the line over it, and
/// [`ClientDesc::loading`] is told. A piece of up to about 30 ms keeps the bar smooth.
///
/// ```no_run
/// use euc_client::{Client, ClientDesc, Game, MakeStep};
///
/// struct Forest;
///
/// impl Game for Forest {
///     fn frame(&mut self, _client: &mut Client) -> Result<bool, String> {
///         Ok(true)
///     }
/// }
///
/// let mut grown = 0;
/// let make = move |_client: &mut Client| {
///     grown += 1; // grow a piece of the forest
///     Ok(match grown {
///         100 => MakeStep::Done(Forest),
///         _ => MakeStep::NotYet {
///             fraction: grown as f32 / 100.0,
///             line: "Growing the forest".into(),
///         },
///     })
/// };
/// euc_client::run_in_steps(ClientDesc::new("Forest", "forest"), make).unwrap();
/// ```
///
/// Work on threads of the game's own, or on [`Client::jobs`], fits too: start it at the first
/// call and give `NotYet` until it is done. The line is drawn in [`ClientDesc::loading_font`].
/// A game that draws a loading picture of its own turns [`ClientDesc::loading_bar`] off and calls
/// [`Client::render`] in its steps. Sound a step plays is heard; key presses, clicks and the
/// mouse are left out until the game is made. On a page a step runs on each animation frame, and
/// the line goes to the page's loading line. A screenshot run draws no loading picture.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_in_steps<G, F>(desc: ClientDesc, mut make: F) -> Result<(), String>
where
    G: Game,
    F: FnMut(&mut Client) -> Result<MakeStep<G>, String>,
{
    if desc.offscreen {
        return run_offscreen(desc, move |client| loop {
            if let MakeStep::Done(game) = make(client)? {
                return Ok(game);
            }
        });
    }
    run_window(desc, make, OPENING_SHARE)
}

/// `make` as the only step.
fn in_one_step<G, F>(make: F) -> impl FnMut(&mut Client) -> Result<MakeStep<G>, String>
where
    F: FnOnce(&mut Client) -> Result<G, String>,
{
    let mut make = Some(make);
    move |client| {
        let make = make.take().ok_or("the game is made once")?;
        make(client).map(MakeStep::Done)
    }
}

/// Runs the window's event loop. Opening the client is the first `share` of the loading bar.
#[cfg(not(target_arch = "wasm32"))]
fn run_window<G, F>(desc: ClientDesc, make: F, share: f32) -> Result<(), String>
where
    G: Game,
    F: FnMut(&mut Client) -> Result<MakeStep<G>, String>,
{
    let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut runner = Runner {
        start: Some((desc, make)),
        running: None,
        error: None,
        opening: None,
        making: None,
        share,
        focused: None,
    };
    event_loop
        .run_app(&mut runner)
        .map_err(|e| format!("event loop: {e}"))?;
    let result = match runner.error {
        Some(e) => {
            // The caller prints it; a player's log has it too (PLAT-49).
            euc_platform::report_unseen(&format!("stopped: {e}"));
            Err(e)
        }
        None => Ok(()),
    };
    match &mut runner.running {
        Some((client, _)) => client.finish_run(result),
        None => result,
    }
}

/// Opens the game on the page's canvas and hands the page's event loop the game, as [`run`]
/// says for a browser build. The player's settings and saves load from the page's IndexedDB
/// first ([`euc_platform::open_web_storage`]), without blocking the page, so the game's
/// storage reads stay synchronous; the game's frames start once that and the page's animation
/// frames are ready. An error after `run` returns goes to the console.
#[cfg(target_arch = "wasm32")]
pub fn run<G, F>(desc: ClientDesc, make: F) -> Result<(), String>
where
    G: Game + 'static,
    F: FnOnce(&mut Client) -> Result<G, String> + 'static,
{
    run_in_steps(desc, in_one_step(make))
}

/// [`run`] for a game made in steps, one on each of the page's animation frames, with each
/// [`MakeStep::NotYet`]'s line on the page's loading line (KERN-61).
#[cfg(target_arch = "wasm32")]
pub fn run_in_steps<G, F>(desc: ClientDesc, make: F) -> Result<(), String>
where
    G: Game + 'static,
    F: FnMut(&mut Client) -> Result<MakeStep<G>, String> + 'static,
{
    use winit::platform::web::EventLoopExtWebSys;
    crate::web::install_panic_hook();
    if desc.offscreen {
        return Err("a browser build has no offscreen runs".into());
    }
    // Saves load from IndexedDB first (PLAT-27), then the game's content package is fetched,
    // since a page has no files (IO-16); the event loop starts once both are in memory.
    euc_platform::open_web_storage(move |storage| {
        if let euc_platform::WebStorage::LocalStorage { reason } = storage {
            crate::web::warn(&format!(
                "saves stay in local storage, which holds a few MiB: {reason}"
            ));
        }
        let started = crate::web::with_content(desc, move |desc| {
            let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
            event_loop.set_control_flow(ControlFlow::Wait);
            let wake = event_loop.create_proxy();
            event_loop.spawn_app(Runner {
                start: Some((desc, make)),
                running: None,
                error: None,
                opening: None,
                making: None,
                shown: false,
                wake,
            });
            Ok(())
        });
        if let Err(e) = started {
            crate::web::fail(&e);
        }
    });
    Ok(())
}

/// Where the page's device task leaves the opened client for the runner (RHI-33).
#[cfg(target_arch = "wasm32")]
type Opened = std::rc::Rc<std::cell::RefCell<Option<Result<Client, String>>>>;

/// Runs a game offscreen, as [`run`] does for `desc.offscreen`: no winit type is made here.
#[cfg(not(target_arch = "wasm32"))]
fn run_offscreen<G, F>(desc: ClientDesc, make: F) -> Result<(), String>
where
    G: Game,
    F: FnOnce(&mut Client) -> Result<G, String>,
{
    let (mut client, mut game) = start_game(Client::headless(desc)?, make)?;
    let result = loop {
        match frame(&mut client, &mut game) {
            Ok(true) if let Some(e) = client.take_hear_error() => break Err(e),
            Ok(true) if client.frame_shots_done() => break Ok(()),
            // A shot's frame went by without a draw: fail rather than spin, or shoot a later
            // frame than the one asked for.
            Ok(true) if let Some(shot) = client.missed_shot() => {
                break Err(format!(
                    "frame {} was not drawn (shot {})",
                    shot.frame,
                    shot.path.display()
                ));
            }
            Ok(true) => {}
            Ok(false) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    let result = match (result, client.pending_shot()) {
        (Ok(()), Some(shot)) => Err(format!(
            "the game stopped at frame {} before the shot at frame {} ({})",
            client.frame_index(),
            shot.frame,
            shot.path.display()
        )),
        (result, _) => result,
    };
    let result = match (result, client.pending_hear()) {
        (Ok(()), Some(hear)) => Err(format!(
            "the game stopped at frame {} before {} s of sound were heard ({})",
            client.frame_index(),
            hear.seconds,
            hear.path.display()
        )),
        (result, _) => result,
    };
    client.finish_run(result)
}

/// Makes the game in a new client: `make`, the player's settings, then [`Game::start`].
pub fn start_game<G, F>(mut client: Client, make: F) -> Result<(Client, G), String>
where
    G: Game,
    F: FnOnce(&mut Client) -> Result<G, String>,
{
    let game = make(&mut client)?;
    start_made(client, game)
}

/// The rest of [`start_game`] once the game is made.
fn start_made<G: Game>(mut client: Client, mut game: G) -> Result<(Client, G), String> {
    client.apply_settings();
    game.start(&mut client)?;
    client.restart_clock();
    Ok((client, game))
}

/// Runs one frame of `game`, as the window does: the game's frame, then the frame's sound
/// when there is no device. Returns whether the game goes on: not once the player quits, nor
/// once the studio's Play says stop.
pub fn frame<G: Game>(client: &mut Client, game: &mut G) -> Result<bool, String> {
    let going = game.frame(client);
    client.end_frame();
    Ok(going? && !client.play_stopped())
}

/// The window gained or lost focus.
fn focus_changed<G: Game>(client: &mut Client, game: &mut G, focused: bool) {
    client.input.raw.set_window_focused(focused);
    #[cfg(not(target_arch = "wasm32"))]
    if focused {
        client.focus_gained();
    }
    if !focused {
        client.stop_narration();
    }
    if let Some(audio) = &mut client.audio {
        audio.engine.set_focused(focused);
    }
    game.focus(client, focused);
}

/// A game that is being made in its open client.
struct Making<F> {
    client: Client,
    make: F,
    /// When the last step ended, for the sound between two.
    stepped: Instant,
    #[cfg(not(target_arch = "wasm32"))]
    told: Told,
    #[cfg(not(target_arch = "wasm32"))]
    picture: Option<LoadingPicture>,
}

struct Runner<G, F> {
    start: Option<(ClientDesc, F)>,
    running: Option<(Client, G)>,
    error: Option<String>,
    /// On a page, the game's maker and the slot its device task fills, while the GPU device is
    /// on its way (RHI-33).
    #[cfg(target_arch = "wasm32")]
    opening: Option<(F, Opened)>,
    /// The game's maker and its client, while that is opening (KERN-59).
    #[cfg(not(target_arch = "wasm32"))]
    opening: Option<(F, Opening)>,
    /// The game, while it is made in steps (KERN-61).
    making: Option<Making<F>>,
    /// How much of the loading bar the client's opening is.
    #[cfg(not(target_arch = "wasm32"))]
    share: f32,
    /// Whether the window has focus, when that changed while the client was opening: the game
    /// and its sound are told once they are there.
    #[cfg(not(target_arch = "wasm32"))]
    focused: Option<bool>,
    /// On a page, whether the loading line has gone: at the first frame drawn once the
    /// renderer's pipelines have settled (REND-47), not when the game is made.
    #[cfg(target_arch = "wasm32")]
    shown: bool,
    /// On a page, wakes the loop for the page's hidden and shown events (PLAT-38), which come
    /// while no frame runs.
    #[cfg(target_arch = "wasm32")]
    wake: winit::event_loop::EventLoopProxy<()>,
}

impl<G, F> Runner<G, F>
where
    G: Game,
    F: FnMut(&mut Client) -> Result<MakeStep<G>, String>,
{
    /// Stops the loop with `error`, before the game runs.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        #[cfg(target_arch = "wasm32")]
        crate::web::fail(&error);
        self.error = Some(error);
        event_loop.exit();
    }

    /// Makes the next piece of the game, and starts it once it is whole.
    fn make_step(&mut self, event_loop: &ActiveEventLoop) {
        let Some(mut making) = self.making.take() else {
            return;
        };
        let game = match (making.make)(&mut making.client) {
            Ok(MakeStep::Done(game)) => game,
            Ok(MakeStep::NotYet { fraction, line }) => {
                let dt = making.stepped.elapsed().as_secs_f32();
                making.stepped = Instant::now();
                making.client.between_steps(dt);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let now = making.told.tell(LoadProgress::game(fraction));
                    if let Some(picture) = &mut making.picture {
                        picture.show(&mut making.client, now.fraction, &line);
                    }
                    event_loop.set_control_flow(ControlFlow::Poll);
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = fraction;
                    if !line.is_empty() {
                        crate::web::set_status(&line);
                    }
                    making.client.request_redraw();
                }
                self.making = Some(making);
                return;
            }
            Err(e) => return self.fail(event_loop, e),
        };
        match start_made(making.client, game) {
            // On a page the loading line stays until the first frame is drawn (REND-47).
            Ok(running) => self.running = Some(running),
            Err(e) => return self.fail(event_loop, e),
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(focused) = self.focused.take()
            && let Some((client, game)) = &mut self.running
        {
            focus_changed(client, game, focused);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((client, _)) = &mut self.running {
            let wake = self.wake.clone();
            client.watch_page(move || {
                let _ = wake.send_event(());
            });
        }
    }

    /// Takes the client that is opening a step on, and makes the game once it is open.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_opening(&mut self, event_loop: &ActiveEventLoop) {
        let Some((make, opening)) = self.opening.take() else {
            return;
        };
        match opening.poll() {
            Ok(Polled::Waiting(rest)) => {
                self.opening = Some((make, *rest));
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL_EVERY));
            }
            Ok(Polled::Open(client, told)) => {
                event_loop.set_control_flow(ControlFlow::Poll);
                let picture = client.loading_picture(told.began);
                self.making = Some(Making {
                    client: *client,
                    make,
                    stepped: Instant::now(),
                    told,
                    picture,
                });
                self.make_step(event_loop);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    /// On a page, makes the game once its device task has opened the client.
    #[cfg(target_arch = "wasm32")]
    fn take_opened(&mut self, event_loop: &ActiveEventLoop) {
        let Some(opened) = self
            .opening
            .as_ref()
            .and_then(|(_, slot)| slot.borrow_mut().take())
        else {
            return;
        };
        let Some((make, _)) = self.opening.take() else {
            return;
        };
        match opened {
            Ok(client) => {
                self.making = Some(Making {
                    client,
                    make,
                    stepped: Instant::now(),
                });
                self.make_step(event_loop);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }
}

impl<G, F> ApplicationHandler for Runner<G, F>
where
    G: Game,
    F: FnMut(&mut Client) -> Result<MakeStep<G>, String>,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() {
            return;
        }
        let Some((desc, make)) = self.start.take() else {
            return;
        };
        // A page's GPU device arrives asynchronously: the window opens now, a task awaits the
        // device and opens the client on it, and the game is made once it lands (RHI-33).
        #[cfg(target_arch = "wasm32")]
        match Client::open_window(event_loop, desc) {
            Ok(open) => {
                let slot = Opened::default();
                let landed = std::rc::Rc::clone(&slot);
                let window = std::sync::Arc::clone(&open.window);
                wasm_bindgen_futures::spawn_local(async move {
                    let opened = open.open_on_page().await;
                    *landed.borrow_mut() = Some(opened);
                    // Wakes the page's loop, which waits for an event.
                    window.request_redraw();
                });
                self.opening = Some((make, slot));
            }
            Err(e) => self.fail(event_loop, e),
        }
        // Natively the client opens from `about_to_wait`, so the window answers meanwhile.
        #[cfg(not(target_arch = "wasm32"))]
        match Client::start_opening(event_loop, desc) {
            Ok(opening) => self.opening = Some((make, opening.sharing(self.share))),
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        #[cfg(target_arch = "wasm32")]
        self.take_opened(event_loop);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((_, opening)) = &mut self.opening {
            opening.screen_reader_event(&event);
            match event {
                WindowEvent::CloseRequested => {
                    self.opening = None;
                    event_loop.exit();
                }
                WindowEvent::Resized(_) => opening.resize(),
                WindowEvent::Focused(focused) => self.focused = Some(focused),
                _ => {}
            }
            return;
        }
        if let Some(making) = &mut self.making {
            making.client.screen_reader_event(&event);
            match event {
                WindowEvent::CloseRequested => {
                    self.making = None;
                    event_loop.exit();
                }
                WindowEvent::Resized(size) => making.client.resize(size.width, size.height),
                #[cfg(not(target_arch = "wasm32"))]
                WindowEvent::Focused(focused) => self.focused = Some(focused),
                #[cfg(target_arch = "wasm32")]
                WindowEvent::RedrawRequested => self.make_step(event_loop),
                _ => {}
            }
            return;
        }
        let Some((client, game)) = self.running.as_mut() else {
            return;
        };
        client.screen_reader_event(&event);
        // While the raw input thread owns the mouse, its buttons and wheel come from there.
        let raw_mouse = client.input.raw.raw_mouse_owns_mouse()
            && matches!(
                event,
                WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }
            );
        if !raw_mouse && let Some(raw) = raw_from_window_event(&event, now_ns()) {
            client.push_input(raw);
        }
        // A browser enters fullscreen and locks the pointer only while a gesture is handled.
        #[cfg(target_arch = "wasm32")]
        if crate::web::is_gesture(&event) {
            client.page_gesture();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(
            event,
            WindowEvent::MouseInput {
                state: winit::event::ElementState::Pressed,
                ..
            }
        ) {
            client.retry_capture();
        }
        match event {
            // A touch's end lets a browser's sound start, as a key press or click does.
            WindowEvent::Touch(touch) if touch.phase == TouchPhase::Ended => {
                if let Some(audio) = &mut client.audio {
                    audio.gesture();
                }
            }
            WindowEvent::CursorLeft { .. } => client.cursor_left(),
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => client.resize(size.width, size.height),
            WindowEvent::Focused(focused) => focus_changed(client, game, focused),
            // While a page waits for the device that replaces a lost one, the game is not
            // stepped and nothing is drawn; the recovery task's redraw request finishes it
            // (RHI-34).
            #[cfg(target_arch = "wasm32")]
            WindowEvent::RedrawRequested if client.recovering() => {
                if let Err(e) = client.poll_recovery() {
                    crate::web::fail(&e);
                    self.error = Some(e);
                    event_loop.exit();
                }
            }
            // The browser asks for frames as fast as the display shows them. While the GPU is still
            // busy with the last ones, drawing another only makes a queue the player waits
            // behind, so this one is left out and the next request tries again (RHI-46).
            #[cfg(target_arch = "wasm32")]
            WindowEvent::RedrawRequested if !client.frame_room() => {}
            WindowEvent::RedrawRequested => match frame(client, game) {
                Ok(true) => {
                    // The game draws from the first frame its renderer is ready for (REND-47).
                    #[cfg(target_arch = "wasm32")]
                    if !self.shown && client.renderer.settled() {
                        crate::web::started();
                        crate::web::info(&client.first_frame_line());
                        self.shown = true;
                    }
                }
                Ok(false) => event_loop.exit(),
                Err(e) => {
                    #[cfg(target_arch = "wasm32")]
                    crate::web::error(&e);
                    self.error = Some(e);
                    event_loop.exit();
                }
            },
            _ => {}
        }
    }

    /// The page was hidden or shown (PLAT-38): the client pauses or resumes now, since a hidden
    /// page runs no frames.
    #[cfg(target_arch = "wasm32")]
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        if let Some((client, _)) = self.running.as_mut() {
            client.poll_page();
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        let Some((client, _)) = self.running.as_mut() else {
            return;
        };
        // Raw mouse motion is for mouse look, so it counts only while the cursor is captured,
        // and only when the raw input thread is not reading it already.
        if client.cursor_captured()
            && !client.input.raw.raw_mouse_owns_mouse()
            && let Some(raw) = raw_from_device_event(&event, now_ns())
        {
            client.input.push(raw);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_arch = "wasm32")]
        self.take_opened(event_loop);
        #[cfg(not(target_arch = "wasm32"))]
        if self.making.is_some() {
            self.make_step(event_loop);
        } else {
            self.poll_opening(event_loop);
        }
        if let Some((client, _)) = &self.running {
            // A page recovering from a lost device waits for its task's redraw request.
            if client.recovering() {
                event_loop.set_control_flow(ControlFlow::Wait);
                return;
            }
            // The driver may still build what the first pictures use, and drawing the next one
            // would wait for it, with the window answering nothing (KERN-61).
            #[cfg(not(target_arch = "wasm32"))]
            if client.first_pictures_wait() {
                client.check_in();
                let next = Instant::now() + POLL_EVERY;
                event_loop.set_control_flow(ControlFlow::WaitUntil(next));
                return;
            }
            // A frame cap waits for the next frame's start; otherwise the display paces them.
            let wait = client.until_next_frame();
            if wait.is_zero() {
                // A browser draws on its animation frames, which a redraw request waits for, so
                // the page's loop waits rather than spins.
                event_loop.set_control_flow(if cfg!(target_arch = "wasm32") {
                    ControlFlow::Wait
                } else {
                    ControlFlow::Poll
                });
                // Before the frame is asked for: in Wine its message hides the input behind it.
                euc_platform::fetch_input();
                client.request_redraw();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + wait));
            }
        }
    }
}
