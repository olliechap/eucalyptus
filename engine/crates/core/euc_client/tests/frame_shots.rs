//! KERN-20 and KERN-51: shots at given frames of an offscreen run, several in one run, a film of
//! many that draws only near them, and a recorded input session replayed from frame 0, on a
//! headless GPU device. The game is a 2D canvas, so this runs in both builds.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_client::{run, Client, ClientArgs, ClientDesc, Game, InputDesc, PLAYER};
use euc_input::{
    Binding, Control, InputAction, InputContext, InputRecording, RecordedSample, Trigger,
};
use euc_platform::{DeviceId, KeyCode, RawInputEvent, RawInputKind};
use euc_renderer::{CanvasFrame, CanvasQuad, CanvasTexture};

const JUMP: InputAction = InputAction::button("jump");
const FRAME_NS: u64 = 16_666_667;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_client_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn desc(args: &[&str]) -> ClientDesc {
    let mut desc = ClientDesc::new("Frame Shots", "frame-shots").two_d();
    desc.width = 320;
    desc.height = 180;
    desc.input = InputDesc {
        actions: vec![JUMP],
        contexts: vec![InputContext::new("play", 10).bind(Binding::new(
            JUMP.id,
            Control::Key(KeyCode::Space),
            Trigger::Down,
        ))],
    };
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (args, rest) = ClientArgs::take(args).unwrap();
    assert!(rest.is_empty());
    args.apply(&mut desc);
    desc
}

/// Each frame's index, time and whether jump was pressed.
type Frames = Vec<(u64, f32, bool)>;
type Log = Arc<Mutex<Frames>>;

/// A white square that moves 4 canvas pixels right a frame, so a shot shows which frame it is,
/// and a log of each frame's index, time and whether jump was pressed. It never quits.
struct Walker {
    square: CanvasTexture,
    log: Log,
    /// A frame the game does not draw, as a game idle on that frame would.
    skip: Option<u64>,
}

impl Game for Walker {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        client.input.sample(false);
        let jumped = client.input.map().pressed(PLAYER, JUMP.id);
        let index = client.frame_index();
        self.log.lock().unwrap().push((index, client.time, jumped));
        if self.skip == Some(index) {
            return Ok(true);
        }
        let mut frame = CanvasFrame::new(320, 180);
        frame.push(CanvasQuad::new(
            self.square,
            [0, 0, 4, 4],
            [(index * 4) as i32, 8],
        ));
        client.features.canvas()?.submit(frame);
        client.render_2d(None)?;
        Ok(index < 1000)
    }
}

fn walk(desc: ClientDesc) -> (Result<(), String>, Frames) {
    walk_skipping(desc, None)
}

fn walk_skipping(desc: ClientDesc, skip: Option<u64>) -> (Result<(), String>, Frames) {
    let log: Log = Arc::default();
    let game_log = log.clone();
    let result = run(desc, move |client| {
        let square = client.features.canvas()?.add_texture(4, 4, vec![255; 64])?;
        Ok(Walker {
            square,
            log: game_log,
            skip,
        })
    });
    let log = log.lock().unwrap().clone();
    (result, log)
}

/// The column of the square's left edge in a saved shot, in canvas pixels.
fn square_x(path: &Path) -> u32 {
    let image = euc_asset_pipeline::decode_png(&std::fs::read(path).unwrap()).unwrap();
    let w = image.width;
    (0..w)
        .find(|&x| image.rgba[((9 * w + x) * 4) as usize] == 255)
        .expect("the square is in the shot")
}

#[test]
fn two_shots_in_one_run_land_at_their_frames() {
    let dir = temp("frame_shots");
    let (early, late) = (dir.join("early.png"), dir.join("late.png"));
    let late_arg = format!("{}@7", late.display());
    let early_arg = early.display().to_string();
    let (result, log) = walk(desc(&[
        "--shot",
        &late_arg,
        "--shot",
        &early_arg,
        "--shot-at",
        "3",
    ]));
    result.unwrap();
    // The run ends with the last shot, on frame 7, and frames step 1/60 s apart.
    assert_eq!(log.len(), 8);
    assert!(log.iter().enumerate().all(|(i, f)| f.0 == i as u64));
    assert!((log[7].1 - 8.0 / 60.0).abs() < 1e-4, "{}", log[7].1);
    assert_eq!(square_x(&early), 3 * 4);
    assert_eq!(square_x(&late), 7 * 4);
    // A game that stops before a shot's frame fails the run and names the shot.
    let never = dir.join("never.png");
    let arg = format!("{}@5000", never.display());
    let (result, _) = walk(desc(&["--shot", &arg]));
    let err = result.unwrap_err();
    assert!(
        err.contains("frame 5000") && err.contains("never.png"),
        "{err}"
    );
    assert!(!never.exists());
    // A frame the game does not draw fails the run on that frame, naming it and the shot,
    // rather than waiting for ever or shooting a later frame.
    let skipped = dir.join("skipped.png");
    let arg = format!("{}@3", skipped.display());
    let (result, log) = walk_skipping(desc(&["--shot", &arg]), Some(3));
    let err = result.unwrap_err();
    assert!(
        err.contains("frame 3 was not drawn") && err.contains("skipped.png"),
        "{err}"
    );
    assert_eq!(log.len(), 4);
    assert!(!skipped.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_film_plays_every_frame_and_draws_only_near_its_pictures() {
    let dir = temp("frame_film");
    let out = dir.join("walk");
    let film = format!("{}@4-24/10", out.display());
    let (result, log) = walk(desc(&["--film", &film, "--shot-warm", "2"]));
    result.unwrap();
    // The game played every frame on the fixed step, so the pictures show the frames asked for.
    assert_eq!(log.len(), 25);
    assert!((log[24].1 - 25.0 / 60.0).abs() < 1e-4, "{}", log[24].1);
    for frame in [4, 14, 24] {
        let path = out.join(format!("frame_{frame:05}.png"));
        assert_eq!(square_x(&path), frame * 4, "frame {frame}");
    }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3);
    // Only each picture's frame and the two before it were drawn: after any other frame, the
    // last one drawn is still what the client holds.
    let mut client =
        Client::headless_for_test(desc(&["--film", &film, "--shot-warm", "2"])).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let square = canvas.add_texture(4, 4, vec![255; 64]).unwrap();
    let mut drawn = Vec::new();
    while !client.frame_shots_done() {
        client.begin_frame();
        let index = client.frame_index();
        let mut frame = CanvasFrame::new(320, 180);
        frame.push(CanvasQuad::new(
            square,
            [0, 0, 4, 4],
            [(index * 4) as i32, 8],
        ));
        canvas.submit(frame);
        let draws = client.draws_this_frame();
        client.render_2d(None).unwrap();
        let shown = client.capture().ok().map(|(w, _, rgba)| {
            let at = |x: &u32| rgba[((9 * w + x) * 4) as usize] == 255;
            u64::from((0..w).find(at).unwrap() / 4)
        });
        assert_eq!(draws, shown == Some(index), "frame {index}");
        if shown == Some(index) {
            drawn.push(index);
        }
    }
    assert_eq!(drawn, [2, 3, 4, 12, 13, 14, 22, 23, 24]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Space down on the frames in `presses` and up on the frame after (the release first, so a
/// press on that frame too presses again), samples `FRAME_NS` apart.
fn session(frames: u64, presses: &[u64]) -> InputRecording {
    let key = |t_ns, pressed| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns,
        kind: RawInputKind::Key {
            key: KeyCode::Space,
            pressed,
            repeat: false,
        },
    };
    InputRecording {
        seed: 0,
        start_tick: 0,
        samples: (0..frames)
            .map(|i| {
                let now_ns = 1_000_000_000 + i * FRAME_NS;
                let mut events = Vec::new();
                if i > 0 && presses.contains(&(i - 1)) {
                    events.push(key(now_ns - 2000, false));
                }
                if presses.contains(&i) {
                    events.push(key(now_ns - 1000, true));
                }
                RecordedSample {
                    now_ns,
                    devices: Vec::new(),
                    events,
                }
            })
            .collect(),
    }
}

#[test]
fn a_replayed_session_presses_on_the_same_frames() {
    let dir = temp("frame_replay");
    let recorded = dir.join("session.mrec");
    std::fs::write(&recorded, session(24, &[5, 12, 13]).encode()).unwrap();
    let again = dir.join("again.mrec");
    let shot = format!("{}@30", dir.join("end.png").display());
    let (result, log) = walk(desc(&[
        "--replay",
        recorded.to_str().unwrap(),
        "--record",
        again.to_str().unwrap(),
        "--shot",
        &shot,
    ]));
    result.unwrap();
    let pressed: Vec<u64> = log.iter().filter(|f| f.2).map(|f| f.0).collect();
    // 12 and 13 press twice in a row: a release, then a press, on 13's sample.
    assert_eq!(pressed, [5, 12, 13]);
    // Time follows the recording's gaps, then the fixed step past its end.
    assert!((log[23].1 - 24.0 / 60.0).abs() < 1e-3, "{}", log[23].1);
    assert!((log[30].1 - 31.0 / 60.0).abs() < 1e-3, "{}", log[30].1);
    // What the replay run recorded replays to the same frames.
    let copy = InputRecording::decode(&std::fs::read(&again).unwrap()).unwrap();
    assert_eq!(copy.samples.len(), 31);
    assert_eq!(copy.samples[..24], session(24, &[5, 12, 13]).samples[..]);
    let shot = format!("{}@30", dir.join("end2.png").display());
    let (result, log2) = walk(desc(&[
        "--replay",
        again.to_str().unwrap(),
        "--shot",
        &shot,
    ]));
    result.unwrap();
    assert_eq!(
        log2.iter().map(|f| (f.0, f.2)).collect::<Vec<_>>(),
        log.iter().map(|f| (f.0, f.2)).collect::<Vec<_>>()
    );
    // A replay that cannot be read stops the client before the game starts.
    let bad = dir.join("bad.mrec");
    std::fs::write(&bad, b"nope").unwrap();
    let (result, log) = walk(desc(&["--replay", bad.to_str().unwrap(), "--shot", &shot]));
    assert!(result.unwrap_err().contains("bad.mrec"));
    assert!(log.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A steady tone from the first frame, and nothing drawn.
struct Hum {
    frames: Arc<Mutex<u64>>,
    /// The frame it quits on.
    quits: u64,
}

impl Game for Hum {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        assert!(!client.draws_this_frame(), "no shot, so nothing to draw");
        let first = client.frame_index() == 0;
        let audio = client.audio.as_mut().ok_or("no sound")?;
        if first {
            let id = audio
                .engine
                .load_media("hum", &[0.5; 4800], 1, 48_000)
                .map_err(|e| e.to_string())?;
            let master = audio.engine.master();
            audio
                .engine
                .play_media(id, master, 1.0, true)
                .map_err(|e| e.to_string())?;
        }
        audio.engine.update();
        client.render_2d(None)?;
        *self.frames.lock().unwrap() += 1;
        Ok(client.frame_index() < self.quits)
    }
}

#[test]
fn a_run_without_a_sound_card_saves_what_it_played() {
    let dir = temp("hear");
    let path = dir.join("out/hum.wav");
    let hear = format!("{}@0.5", path.display());
    let hum = |quits| {
        let frames: Arc<Mutex<u64>> = Arc::default();
        let counted = Arc::clone(&frames);
        let result = run(desc(&["--hear", &hear]), move |_| Ok(Hum { frames, quits }));
        let frames = *counted.lock().unwrap();
        (result, frames)
    };
    let (result, frames) = hum(1000);
    result.unwrap();
    // Half a second at 1/60 s a frame ends the run.
    assert!((30..=31).contains(&frames), "{frames}");
    let wav = std::fs::read(&path).unwrap();
    // 16-bit stereo at 48 kHz after the 44 byte header.
    assert_eq!(wav.len(), 44 + 24_000 * 4);
    let sample = |i: usize| i16::from_le_bytes([wav[44 + i * 2], wav[45 + i * 2]]);
    let loud = (0..48_000).filter(|&i| sample(i) > 10_000).count();
    assert!(loud > 44_000, "{loud} of 48000 samples hum");
    // A game that stops first fails the run and names the file.
    let err = hum(5).0.unwrap_err();
    assert!(err.contains("hum.wav") && err.contains("0.5 s"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
