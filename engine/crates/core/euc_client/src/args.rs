//! The command-line flags any game's window takes.

use std::path::{Path, PathBuf};

use euc_rhi::BackendPreference;

use crate::audio::HearShot;
use crate::client::{ClientDesc, FrameShot, FILM_WARM};

/// What `--help` says about the flags [`ClientArgs::take`] reads.
pub const CLIENT_USAGE: &str = "[--size WxH] [--silent] [--backend auto|vulkan|dx12|metal|gl] [--adapter NAME] [--shot PATH[@FRAME]]... [--shot-at FRAME] [--shot-scale S] [--shot-warm N|all] [--film DIR@FROM-TO[/EVERY]] [--hear FILE.wav@SECONDS] [--replay FILE.mrec] [--record FILE.mrec]";

/// The longest `--hear`, in seconds: its samples are kept in memory until it is saved.
pub const MAX_HEAR_S: f32 = 300.0;

/// The most pictures one `--film` may take, so a mistyped range does not fill a disk.
const MAX_FILM: u64 = 10_000;

/// The window's flags:
///
/// - `--size WxH` opens a window of that size instead of the player's display settings.
/// - `--silent` plays no sound.
/// - `--backend NAME` starts on that graphics API's adapter instead of the one `rhi.api` names,
///   and on the next best when it is missing or cannot start.
/// - `--adapter NAME` starts on the graphics card with `NAME` in its name, in any letter case,
///   where a computer has more than one. The log lists them (RHI-59).
/// - `--shot PATH` alone asks for one settled screenshot drawn offscreen and saved to `PATH`,
///   after which the game quits. What the shot shows is the game's to decide;
///   [`crate::EmptyScene`] shows its scene.
/// - `--shot PATH --shot-at N`, or `--shot PATH@N`, saves frame `N` (counting from 0) of an
///   offscreen run instead: the game plays on a fixed 1/60 s step until then, so the shot is
///   the same every run (KERN-20). `--shot` may repeat, each with its own `@N`, and the run
///   ends after the last.
/// - `--shot-scale S` draws an offscreen client's world at render scale `S` (0.33 to 1) instead
///   of the full resolution it uses by default, as a slow GPU's player would see it. The
///   active upscaler's own limits still apply, so a scale it cannot reach is clamped to them.
/// - `--film DIR@FROM-TO/EVERY` saves every `EVERY`th frame from `FROM` to `TO` (each one
///   without `/EVERY`) as `DIR/frame_00120.png` and so on, as that many `--shot`s would. The
///   game plays the frames between without drawing them, apart from the few before each
///   picture that let it settle, so a long scripted run is quick to check without a GPU
///   (KERN-51).
/// - `--shot-warm N` sets how many frames are drawn before each shot or film picture (8 for a
///   film); `all` draws every frame, as `--shot` alone does. Effects that live only on the GPU,
///   such as its particles, move on only in frames that are drawn.
/// - `--replay FILE` feeds a recorded input session (`.mrec`) into the game from frame 0, one
///   recorded sample a frame, so it reaches the state a player left before a shot.
/// - `--record FILE` saves this run's input as one, when the game stops.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientArgs {
    pub size: Option<(u32, u32)>,
    pub silent: bool,
    /// `--backend`: the graphics API to start on.
    pub backend: Option<BackendPreference>,
    /// `--adapter`: the graphics card to start on, or a part of its name.
    pub adapter: Option<String>,
    /// A lone `--shot PATH` without a frame: the game's own settled shot.
    pub shot: Option<PathBuf>,
    /// Shots the client takes at given frames, in frame order.
    pub shots: Vec<FrameShot>,
    /// `--shot-scale`: the render scale of an offscreen client, in place of 1.
    pub shot_scale: Option<f32>,
    /// `--shot-warm`, or a film's own: the frames drawn before each shot, or every frame.
    pub shot_warm: Option<u32>,
    /// `--hear`: the first seconds of sound the run plays, saved as a WAV.
    pub hear: Option<HearShot>,
    pub replay: Option<PathBuf>,
    pub record: Option<PathBuf>,
}

impl ClientArgs {
    /// Takes the window's flags out of `args` and returns them with the rest, in order.
    pub fn take(args: impl IntoIterator<Item = String>) -> Result<(Self, Vec<String>), String> {
        let mut out = Self::default();
        let mut rest = Vec::new();
        let mut shots: Vec<(PathBuf, Option<u64>)> = Vec::new();
        let mut shot_at = None;
        let mut film = Vec::new();
        let mut warm = None;
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
            match arg.as_str() {
                "--silent" => out.silent = true,
                "--backend" => out.backend = Some(parse_backend(&value("--backend")?)?),
                "--adapter" => out.adapter = Some(parse_adapter(&value("--adapter")?)?),
                "--shot" => shots.push(parse_shot(&value("--shot")?)?),
                "--shot-at" => shot_at = Some(parse_frame(&value("--shot-at")?)?),
                "--shot-scale" => out.shot_scale = Some(parse_scale(&value("--shot-scale")?)?),
                "--shot-warm" => warm = Some(parse_warm(&value("--shot-warm")?)?),
                "--film" => film.extend(parse_film(&value("--film")?)?),
                "--size" => out.size = Some(parse_size(&value("--size")?)?),
                "--hear" => out.hear = Some(parse_hear(&value("--hear")?)?),
                "--replay" => out.replay = Some(PathBuf::from(value("--replay")?)),
                "--record" => out.record = Some(PathBuf::from(value("--record")?)),
                _ => rest.push(arg),
            }
        }
        let bare = shots.iter().filter(|(_, frame)| frame.is_none()).count();
        match (shot_at, bare, shots.len()) {
            // The game's own settled shot, as before frame shots.
            (None, 1, 1) if film.is_empty() => out.shot = shots.pop().map(|(path, _)| path),
            (None, 0, _) => {}
            (None, _, _) => {
                return Err(
                    "several shots, or a shot beside a film, need a frame each: --shot PATH@FRAME"
                        .into(),
                );
            }
            (Some(_), 0, _) => {
                return Err("--shot-at needs a --shot PATH without its own @FRAME".into());
            }
            (Some(_), 1, _) => {}
            (Some(_), _, _) => {
                return Err("--shot-at gives one frame; give the others PATH@FRAME".into());
            }
        }
        if warm.is_some() && shots.is_empty() && film.is_empty() {
            return Err("--shot-warm needs a --shot PATH@FRAME or a --film".into());
        }
        if out.hear.is_some() && out.shot.is_some() {
            return Err("--hear beside a shot needs the shot's frame: --shot PATH@FRAME".into());
        }
        if out.shot.is_none() {
            out.shots = shots
                .into_iter()
                .map(|(path, frame)| FrameShot {
                    path,
                    frame: frame.or(shot_at).unwrap_or(0),
                })
                .collect();
            out.shot_warm = warm.unwrap_or((!film.is_empty()).then_some(FILM_WARM));
            out.shots.append(&mut film);
            out.shots.sort_by_key(|shot| shot.frame);
            if let Some(pair) = out.shots.windows(2).find(|w| w[0].frame == w[1].frame) {
                return Err(format!("two shots at frame {}", pair[0].frame));
            }
        }
        Ok((out, rest))
    }

    /// Sets `desc` up for these flags: the size keeps the window at it, silent turns sound
    /// off, and a shot draws offscreen at the size (or 1280 by 720) without the player's
    /// settings.
    pub fn apply(&self, desc: &mut ClientDesc) {
        if let Some((width, height)) = self.size {
            desc.width = width;
            desc.height = height;
            desc.display = false;
            desc.fullscreen = None;
        }
        desc.silent |= self.silent;
        if self.backend.is_some() {
            desc.backend = self.backend;
        }
        if self.adapter.is_some() {
            desc.adapter = self.adapter.clone();
        }
        if self.shot.is_some() || !self.shots.is_empty() || self.hear.is_some() {
            desc.offscreen = true;
            desc.display = false;
            desc.fullscreen = None;
        }
        desc.shots = self.shots.clone();
        desc.hear = self.hear.clone();
        desc.shot_warm = self.shot_warm;
        if let Some(scale) = self.shot_scale {
            desc.shot_scale = Some(scale);
        }
        desc.replay = self.replay.clone();
        desc.record = self.record.clone();
    }
}

fn parse_adapter(text: &str) -> Result<String, String> {
    match text.trim() {
        "" => Err("--adapter needs a graphics card's name, or a part of it".into()),
        name => Ok(name.to_string()),
    }
}

fn parse_backend(text: &str) -> Result<BackendPreference, String> {
    BackendPreference::parse(text)
        .ok_or_else(|| format!("--backend is auto, vulkan, dx12, metal or gl, not {text:?}"))
}

/// `FILE.wav@SECONDS`.
fn parse_hear(text: &str) -> Result<HearShot, String> {
    let bad = || {
        format!("--hear is FILE.wav@SECONDS, with above 0 to {MAX_HEAR_S} seconds, not {text:?}")
    };
    let (path, seconds) = text.rsplit_once('@').ok_or_else(bad)?;
    let seconds: f32 = seconds.parse().map_err(|_| bad())?;
    if path.is_empty() || !(seconds > 0.0 && seconds <= MAX_HEAR_S) {
        return Err(bad());
    }
    Ok(HearShot {
        path: PathBuf::from(path),
        seconds,
    })
}

/// `PATH` or `PATH@FRAME`. Only digits after the last `@` make a frame, so a path with an `@`
/// of its own still reads as a path.
fn parse_shot(text: &str) -> Result<(PathBuf, Option<u64>), String> {
    if let Some((path, frame)) = text.rsplit_once('@')
        && !frame.is_empty()
        && frame.bytes().all(|b| b.is_ascii_digit())
    {
        if path.is_empty() {
            return Err(format!("--shot {text}: no path before @"));
        }
        return Ok((PathBuf::from(path), Some(parse_frame(frame)?)));
    }
    Ok((PathBuf::from(text), None))
}

/// `all` as `None`, or a number of frames.
fn parse_warm(text: &str) -> Result<Option<u32>, String> {
    if text == "all" {
        return Ok(None);
    }
    let warm = text
        .parse()
        .map_err(|e| format!("--shot-warm is a number of frames or \"all\", not {text:?}: {e}"))?;
    Ok(Some(warm))
}

/// `DIR@FROM-TO` or `DIR@FROM-TO/EVERY` as the shots of a film. The range follows the last `@`,
/// so a folder may have one of its own.
fn parse_film(text: &str) -> Result<Vec<FrameShot>, String> {
    let bad = || format!("--film is DIR@FROM-TO or DIR@FROM-TO/EVERY, not {text:?}");
    let (dir, range) = text.rsplit_once('@').ok_or_else(bad)?;
    let (range, every) = range.split_once('/').unwrap_or((range, "1"));
    let (from, to) = range.split_once('-').ok_or_else(bad)?;
    let number = |text: &str| text.parse::<u64>().map_err(|_| bad());
    let (from, to, every) = (number(from)?, number(to)?, number(every)?);
    if dir.is_empty() || every == 0 {
        return Err(bad());
    }
    if from > to {
        return Err(format!("--film {text}: frame {from} is after {to}"));
    }
    let count = ((to - from) / every).saturating_add(1);
    if count > MAX_FILM {
        return Err(format!(
            "--film {text}: {count} pictures, over the {MAX_FILM} a film may have"
        ));
    }
    Ok((0..count)
        .map(|i| from + i * every)
        .map(|frame| FrameShot {
            path: Path::new(dir).join(format!("frame_{frame:05}.png")),
            frame,
        })
        .collect())
}

fn parse_scale(text: &str) -> Result<f32, String> {
    let scale: f32 = text
        .parse()
        .map_err(|e| format!("--shot-scale is a number from 0.33 to 1, not {text:?}: {e}"))?;
    if !(0.33..=1.0).contains(&scale) {
        return Err(format!("--shot-scale {scale} is outside 0.33 to 1"));
    }
    Ok(scale)
}

fn parse_frame(text: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|e| format!("a shot's frame is a whole number, not {text:?}: {e}"))
}

/// `1920x1080` as a size.
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text.split_once('x').ok_or("--size is WIDTHxHEIGHT")?;
    let w: u32 = w.parse().map_err(|e| format!("--size: {e}"))?;
    let h: u32 = h.parse().map_err(|e| format!("--size: {e}"))?;
    if w == 0 || h == 0 {
        return Err("--size needs a width and height above 0".into());
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_window_flags_come_out_and_the_rest_stay_in_order() {
        let (args, rest) = ClientArgs::take(strings(&[
            "--round", "2", "--size", "640x360", "--silent", "--shot", "a.png", "--x",
        ]))
        .unwrap();
        assert_eq!(args.size, Some((640, 360)));
        assert!(args.silent);
        assert_eq!(args.shot, Some(PathBuf::from("a.png")));
        assert_eq!(rest, strings(&["--round", "2", "--x"]));
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        args.apply(&mut desc);
        assert_eq!((desc.width, desc.height), (640, 360));
        assert!(desc.silent && desc.offscreen && !desc.display);
        // No flags keep the player's display settings and sound.
        let (none, rest) = ClientArgs::take(Vec::new()).unwrap();
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        none.apply(&mut desc);
        assert!(rest.is_empty() && desc.display && !desc.offscreen && !desc.silent);
    }

    #[test]
    fn shots_at_frames_replays_and_recordings_parse() {
        let at = |path: &str, frame| FrameShot {
            path: PathBuf::from(path),
            frame,
        };
        // One shot at a frame, by --shot-at or by @.
        let (args, rest) =
            ClientArgs::take(strings(&["--shot", "a.png", "--shot-at", "120", "--x"])).unwrap();
        assert_eq!(
            (args.shot, args.shots, rest),
            (None, vec![at("a.png", 120)], strings(&["--x"]))
        );
        let (args, _) = ClientArgs::take(strings(&["--shot", "a.png@120"])).unwrap();
        assert_eq!(args.shots, [at("a.png", 120)]);
        // Several, sorted by frame; --shot-at fills in the one without its own frame.
        let (args, _) = ClientArgs::take(strings(&[
            "--shot",
            "late.png@300",
            "--shot",
            "early.png",
            "--shot-at",
            "30",
            "--shot",
            "mid.png@90",
        ]))
        .unwrap();
        assert_eq!(
            args.shots,
            [at("early.png", 30), at("mid.png", 90), at("late.png", 300)]
        );
        // A path with an @ of its own stays a path.
        let (args, _) = ClientArgs::take(strings(&["--shot", "me@home.png"])).unwrap();
        assert_eq!(args.shot, Some(PathBuf::from("me@home.png")));
        let (args, _) = ClientArgs::take(strings(&["--shot", "me@home.png@5"])).unwrap();
        assert_eq!(args.shots, [at("me@home.png", 5)]);
        // Replay and record, and what apply hands the client.
        let (args, _) = ClientArgs::take(strings(&[
            "--replay", "in.mrec", "--record", "out.mrec", "--shot", "a.png@2",
        ]))
        .unwrap();
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        args.apply(&mut desc);
        assert!(desc.offscreen && !desc.display);
        assert_eq!(desc.shots, [at("a.png", 2)]);
        assert_eq!(desc.replay, Some(PathBuf::from("in.mrec")));
        assert_eq!(desc.record, Some(PathBuf::from("out.mrec")));
        // Recording alone keeps the window.
        let (args, _) = ClientArgs::take(strings(&["--record", "out.mrec"])).unwrap();
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        args.apply(&mut desc);
        assert!(!desc.offscreen && desc.display);
        // What is wrong is said.
        for bad in [
            &["--shot", "a.png", "--shot", "b.png"][..],
            &["--shot-at", "3"],
            &["--shot", "a.png", "--shot", "b.png", "--shot-at", "3"],
            &["--shot", "a.png@1", "--shot", "b.png@1"],
            &["--shot", "a.png", "--shot-at", "-1"],
            &["--shot", "@4"],
            &["--replay"],
        ] {
            assert!(ClientArgs::take(strings(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn hearing_a_run_parses() {
        let (args, rest) =
            ClientArgs::take(strings(&["--hear", "out/a@b.wav@2.5", "--x"])).unwrap();
        assert_eq!(rest, strings(&["--x"]));
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        args.apply(&mut desc);
        assert!(desc.offscreen && !desc.display);
        let want = HearShot {
            path: PathBuf::from("out/a@b.wav"),
            seconds: 2.5,
        };
        assert_eq!(desc.hear, Some(want));
        for bad in [
            &["--hear", "a.wav"][..],
            &["--hear", "a.wav@0"],
            &["--hear", "a.wav@NaN"],
            &["--hear", "a.wav@301"],
            &["--hear", "@3"],
            &["--hear", "a.wav@3", "--shot", "a.png"],
        ] {
            assert!(ClientArgs::take(strings(bad)).is_err(), "{bad:?}");
        }
        ClientArgs::take(strings(&["--hear", "a.wav@3", "--shot", "a.png@9"])).unwrap();
    }

    #[test]
    fn a_film_is_a_run_of_shots() {
        let at = |path: &str, frame| FrameShot {
            path: PathBuf::from(path),
            frame,
        };
        let (args, rest) = ClientArgs::take(strings(&["--film", "out@60-125/30", "--x"])).unwrap();
        let film = [
            at("out/frame_00060.png", 60),
            at("out/frame_00090.png", 90),
            at("out/frame_00120.png", 120),
        ];
        assert_eq!((&args.shots[..], rest), (&film[..], strings(&["--x"])));
        assert_eq!(args.shot_warm, Some(FILM_WARM));
        let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
        assert_eq!(desc.shot_warm, None);
        args.apply(&mut desc);
        assert!(desc.offscreen && !desc.display);
        assert_eq!((desc.shots, desc.shot_warm), (film.to_vec(), Some(8)));
        // Every frame without a step, beside a shot of its own, and a folder with an @.
        let (args, _) =
            ClientArgs::take(strings(&["--shot", "a.png@3", "--film", "me@home@4-5"])).unwrap();
        assert_eq!(
            args.shots,
            [
                at("a.png", 3),
                at("me@home/frame_00004.png", 4),
                at("me@home/frame_00005.png", 5)
            ]
        );
        // --shot-warm overrides a film's, and gives shots one.
        let warm = |args: &[&str]| ClientArgs::take(strings(args)).unwrap().0.shot_warm;
        assert_eq!(warm(&["--shot-warm", "2", "--film", "o@1-9"]), Some(2));
        assert_eq!(warm(&["--film", "o@1-9", "--shot-warm", "all"]), None);
        assert_eq!(warm(&["--shot", "a.png@9", "--shot-warm", "0"]), Some(0));
        assert_eq!(warm(&["--shot", "a.png@9"]), None);
        for bad in [
            &["--film", "out"][..],
            &["--film", "out@5"],
            &["--film", "@1-2"],
            &["--film", "out@9-2"],
            &["--film", "out@1-9/0"],
            &["--film", "out@0-18446744073709551615"],
            &["--film", "out@1-9", "--shot", "a.png"],
            &["--film", "out@1-9", "--shot", "a.png@4"],
            &["--shot-warm", "some"],
            &["--shot-warm", "4"],
            &["--shot", "a.png", "--shot-warm", "4"],
        ] {
            assert!(ClientArgs::take(strings(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bad_sizes_say_what_is_wrong() {
        assert!(ClientArgs::take(strings(&["--size"])).is_err());
        assert!(parse_size("640").unwrap_err().contains("WIDTHxHEIGHT"));
        assert!(parse_size("0x10").is_err());
        assert!(parse_size("axb").is_err());
        assert_eq!(parse_size("1920x1080"), Ok((1920, 1080)));
    }

    #[test]
    fn shot_scale_parses_within_its_range() {
        let (args, rest) = ClientArgs::take(strings(&["--shot-scale", "0.67", "x"])).unwrap();
        assert_eq!((args.shot_scale, rest), (Some(0.67), strings(&["x"])));
        assert!(ClientArgs::take(strings(&["--shot-scale", "2"])).is_err());
        assert!(ClientArgs::take(strings(&["--shot-scale", "half"])).is_err());
        let mut desc = ClientDesc::new("t", "t");
        assert_eq!(desc.shot_scale, Some(1.0));
        args.apply(&mut desc);
        assert_eq!(desc.shot_scale, Some(0.67));
    }

    #[test]
    fn a_backend_is_named_or_refused() {
        let (args, rest) = ClientArgs::take(strings(&["--backend", "dx12", "x"])).unwrap();
        assert_eq!(args.backend, Some(BackendPreference::Dx12));
        assert_eq!(rest, ["x"]);
        let mut desc = ClientDesc::new("game", "Game");
        args.apply(&mut desc);
        assert_eq!(desc.backend, Some(BackendPreference::Dx12));
        // No flag leaves what the game set.
        ClientArgs::default().apply(&mut desc);
        assert_eq!(desc.backend, Some(BackendPreference::Dx12));
        assert!(ClientArgs::take(strings(&["--backend", "directx"])).is_err());
        assert!(ClientArgs::take(strings(&["--backend"])).is_err());
    }

    #[test]
    fn a_graphics_card_is_named() {
        let (args, rest) = ClientArgs::take(strings(&["--adapter", " GeForce ", "x"])).unwrap();
        assert_eq!(rest, ["x"]);
        let mut desc = ClientDesc::new("game", "Game");
        args.apply(&mut desc);
        assert_eq!(desc.adapter.as_deref(), Some("GeForce"));
        // No flag leaves what the game set.
        ClientArgs::default().apply(&mut desc);
        assert_eq!(desc.adapter.as_deref(), Some("GeForce"));
        for bad in [&["--adapter"][..], &["--adapter", " "]] {
            assert!(ClientArgs::take(strings(bad)).is_err());
        }
    }
}
