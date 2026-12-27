//! Sound output: the audio engine on the output device, or headless when there is none.

use std::collections::BTreeSet;

use euc_asset_pipeline::{Content, SoundMedia};
use std::sync::Arc;

use euc_audio::{AudioConfig, AudioEngine, MediaCodec, MusicSet, SoundBank};
use euc_kernel::JobSystem;
use euc_platform::{KeyCode, RawInputKind};

/// What a bank's or a music set's sound files end in, in the order they are looked for.
const SOUND_EXTENSIONS: [&str; 4] = ["wav", "flac", "ogg", "mp3"];

/// The audio engine and the device it plays on. The client applies the player's mix and
/// mutes on focus loss as the player's settings say; the game posts its events on `engine`.
/// In a browser the output waits for the player's first key press, click or touch
/// ([`AudioEngine::output_waiting`]), which the client reports through [`Audio::gesture`].
pub struct Audio {
    pub engine: AudioEngine,
    /// The output device's name. `None` is silent: asked for, or there is no device yet, or the
    /// one that played went away and there is no other.
    pub device: Option<String>,
    /// Who reports are from: the program's name.
    program: String,
    /// A gesture came since the last frame's end.
    gesture: bool,
    /// What this run records of its mix ([`crate::ClientDesc::hear`]), until it is saved.
    pub(crate) hear: Option<Hearing>,
}

impl Audio {
    /// Opens the default output device, or a headless engine when `silent`. When no device opens
    /// that is reported after `program`, and the game plays silently until one appears, such as
    /// a headset plugged in later. A browser build then stays silent.
    pub fn open(config: AudioConfig, silent: bool, program: &str) -> Result<Self, String> {
        // A browser without WebCodecs refuses the game's Opus sounds and plays the rest; the
        // console says why once, here (AUD-20).
        if euc_audio::WEB_OPUS && !euc_audio::opus_decodes() {
            report!("{program}: {}", euc_audio::NO_WEBCODECS);
        }
        if silent {
            return Self::headless(config);
        }
        match AudioEngine::open_device(config.clone()) {
            Ok(engine) => Ok(Self::on(engine, program)),
            Err(e) => {
                report!("{program}: no sound output ({e}); playing silently");
                if cfg!(target_arch = "wasm32") {
                    return Self::headless(config);
                }
                let engine = AudioEngine::wait_for_device(config).map_err(|e| e.to_string())?;
                Ok(Self::on(engine, program))
            }
        }
    }

    /// An engine with no device, mixed only when asked ([`Audio::idle`]).
    pub fn headless(config: AudioConfig) -> Result<Self, String> {
        let engine = AudioEngine::new(config).map_err(|e| e.to_string())?;
        Ok(Self::on(engine, ""))
    }

    /// An engine the caller made: on an output of its own ([`AudioEngine::open_host`]), say.
    /// Reports name `program`.
    pub fn on(engine: AudioEngine, program: &str) -> Self {
        Self {
            device: engine.output_device().ok().map(|o| o.device.clone()),
            engine,
            program: program.to_string(),
            gesture: false,
            hear: None,
        }
    }

    /// Decodes streamed sounds on `jobs` when a device plays or may appear. Headless, the mix must not depend
    /// on when a job ran, so they decode in the frame.
    pub(crate) fn decode_on(&mut self, jobs: &Arc<JobSystem>) {
        if self.device.is_some() || self.engine.looks_for_device() {
            self.engine.set_job_system(Some(Arc::clone(jobs)));
        }
    }

    /// Notes a gesture; the output starts at the end of the frame ([`Audio::idle`]), once the
    /// page has counted the gesture as the player's.
    pub fn gesture(&mut self) {
        self.gesture = true;
    }

    /// Loads the bank at `bank` in the game's content (such as `sounds/bank.ron`) and every
    /// sample its events play, from `<media>.wav` (or `.flac`, `.ogg`, `.mp3`) in the bank's folder. The samples are read
    /// together, from the content folder or the cook's package.
    pub fn load_bank(&mut self, content: &Content, bank: &str) -> Result<SoundBank, String> {
        let text = content.text(bank).map_err(|e| e.to_string())?;
        let sounds = SoundBank::from_ron(&text).map_err(|e| format!("{bank}: {e}"))?;
        self.load_samples(content, bank, bank_media(&sounds))?;
        self.engine.load_bank(&sounds).map_err(|e| e.to_string())?;
        Ok(sounds)
    }

    /// Loads the music set at `file` in the game's content (such as `music/music.ron`) and every
    /// layer and stinger it plays, from `<media>.wav` (or `.flac`, `.ogg`, `.mp3`) in the set's folder, replacing the music
    /// loaded before. Then ask [`AudioEngine::music_mut`] for a state. Music that plays from a
    /// sound of the same name is cut off: stop it first, with a fade, to change sets smoothly.
    pub fn load_music(&mut self, content: &Content, file: &str) -> Result<MusicSet, String> {
        let text = content.text(file).map_err(|e| e.to_string())?;
        let set = MusicSet::from_ron(&text).map_err(|e| format!("{file}: {e}"))?;
        self.load_samples(content, file, set.media())?;
        self.engine.load_music(&set).map_err(|e| e.to_string())?;
        Ok(set)
    }

    /// Loads each name's sound from the folder `file` is in: the first of its files that exists,
    /// by [`SOUND_EXTENSIONS`].
    fn load_samples(
        &mut self,
        content: &Content,
        file: &str,
        media: BTreeSet<String>,
    ) -> Result<(), String> {
        let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
        let media: Vec<String> = media.into_iter().collect();
        let paths: Vec<String> = media
            .iter()
            .map(|name| {
                let path = |extension| match folder {
                    "" => format!("{name}.{extension}"),
                    folder => format!("{folder}/{name}.{extension}"),
                };
                (SOUND_EXTENSIONS.map(path).into_iter())
                    .find(|path| content.exists(path))
                    // None: the error, or the placeholder's report, names the WAV.
                    .unwrap_or_else(|| path(SOUND_EXTENSIONS[0]))
            })
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let sounds_media = content.sounds_media(&paths).map_err(|e| e.to_string())?;
        for (name, sound) in media.iter().zip(sounds_media) {
            let loaded = match sound {
                SoundMedia::Pcm(wav) => self.engine.load_media(
                    name,
                    &wav.samples,
                    usize::from(wav.channels),
                    wav.sample_rate,
                ),
                // Cooked Opus streams (APIPE-08); other cooked media is resident.
                SoundMedia::Encoded {
                    bytes,
                    codec: MediaCodec::Opus,
                    loop_start,
                } => self.engine.load_media_streamed(
                    name,
                    bytes,
                    loop_start.map_or(0, |l| l as usize),
                ),
                SoundMedia::Encoded { bytes, .. } => self.engine.load_media_encoded(name, bytes, 0),
            };
            loaded.map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }

    /// Ends a frame's sound: starts an output that waited for a gesture once one came, sends
    /// the device what the game played this frame, and mixes `dt` seconds here when nothing
    /// else does ([`AudioEngine::mixes_here`]), so voices still advance and end.
    pub fn idle(&mut self, dt: f32) {
        if std::mem::take(&mut self.gesture)
            && let Err(e) = self.engine.user_gesture()
        {
            report!("sound did not start ({e}); the next key press or click tries again");
        }
        if self.engine.mixes_here() {
            let frames = (dt * self.engine.config().sample_rate as f32) as usize;
            let mixed = self.engine.mix(frames);
            if let Some(hear) = &mut self.hear {
                hear.samples.extend_from_slice(&mixed);
            }
        } else {
            self.engine.update();
        }
        self.note_device();
    }

    /// Reports an output that went away, and the one that took its place.
    fn note_device(&mut self) {
        let now = self.engine.output_device().ok().map(|o| o.device.as_str());
        if now == self.device.as_deref() {
            return;
        }
        match now {
            Some(name) => report!("{}: sound now plays on {name}", self.program),
            None => report!("{}: the sound output went away", self.program),
        }
        self.device = now.map(str::to_string);
    }

    /// Saves the recording once it is as long as was asked for.
    pub(crate) fn save_heard(&mut self) -> Result<(), String> {
        let channels = self.engine.channels();
        let rate = self.engine.config().sample_rate;
        let Some(hear) = &mut self.hear else {
            return Ok(());
        };
        let want = (f64::from(hear.shot.seconds) * f64::from(rate)).round() as usize * channels;
        if hear.samples.len() < want {
            return Ok(());
        }
        hear.samples.truncate(want);
        let wav = euc_audio::encode_wav16(&hear.samples, channels, rate);
        let path = &hear.shot.path;
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, wav))
            .map_err(|e| format!("--hear {}: {e}", path.display()));
        self.hear = None;
        saved
    }
}

/// A recording of the first seconds a run plays (`--hear PATH@SECONDS`, KERN-57).
#[derive(Clone, Debug, PartialEq)]
pub struct HearShot {
    /// The WAV file it is saved to: 16-bit, at the engine's rate and channels.
    pub path: std::path::PathBuf,
    pub seconds: f32,
}

/// A [`HearShot`] being recorded.
pub(crate) struct Hearing {
    pub shot: HearShot,
    samples: Vec<f32>,
}

impl Hearing {
    pub fn new(shot: HearShot) -> Self {
        Self {
            shot,
            samples: Vec::new(),
        }
    }
}

/// Every media name the bank's events play, sorted.
pub fn bank_media(bank: &SoundBank) -> BTreeSet<String> {
    bank.media()
}

/// Whether input is a gesture that lets a page start sound: a key press (not a repeat, nor
/// Escape or a modifier, which Chrome does not count) or a mouse button press. A touch's end
/// counts too; it is not raw input, so the window's loop reports it.
pub(crate) fn is_gesture(kind: &RawInputKind) -> bool {
    match *kind {
        RawInputKind::Key {
            key,
            pressed: true,
            repeat: false,
        } => !matches!(
            key,
            KeyCode::Escape
                | KeyCode::ShiftLeft
                | KeyCode::ShiftRight
                | KeyCode::ControlLeft
                | KeyCode::ControlRight
                | KeyCode::AltLeft
                | KeyCode::AltRight
                | KeyCode::CapsLock
                // The engine has no code for the system keys (Meta), which are modifiers too.
                | KeyCode::Unknown
        ),
        RawInputKind::MouseButton { pressed: true, .. } => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use euc_asset_pipeline::ContentSource;
    use euc_audio::{AudioError, OutputInfo, SoundEventId};

    use super::*;

    /// A stereo output with nothing behind it but the test, which pulls its samples.
    #[derive(Clone, Default)]
    struct StandIn(Arc<std::sync::Mutex<Option<euc_audio::OutputFeed>>>);

    impl euc_audio::OutputHost for StandIn {
        fn find(&mut self, _: &AudioConfig) -> Result<OutputInfo, AudioError> {
            Ok(OutputInfo {
                device: "stand-in".into(),
                sample_rate: 48_000,
                channels: 2,
                buffer_frames: None,
            })
        }

        fn start(
            &mut self,
            feed: euc_audio::OutputFeed,
        ) -> Result<Box<dyn euc_audio::OutputStream>, AudioError> {
            *self.0.lock().unwrap() = Some(feed);
            Ok(Box::new(self.clone()))
        }
    }

    impl euc_audio::OutputStream for StandIn {
        fn set_paused(&self, _: bool) -> Result<(), AudioError> {
            Ok(())
        }
    }

    /// AUD-29: what a frame plays reaches a real device, with nothing but the client's own
    /// end of frame.
    #[test]
    fn a_sound_played_in_a_frame_is_heard_on_a_device() {
        let output = StandIn::default();
        let engine = AudioEngine::open_host(AudioConfig::default(), output.clone()).unwrap();
        let mut audio = Audio::on(engine, "test");
        assert_eq!(audio.device.as_deref(), Some("stand-in"));
        audio.decode_on(&Arc::new(JobSystem::new(1)));
        audio.idle(1.0 / 60.0);
        let master = audio.engine.master();
        audio.engine.play(&[0.5; 480], master, 1.0).unwrap();
        audio.idle(1.0 / 60.0);
        let mut heard = [0.0; 8];
        output
            .0
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .process(&mut heard);
        assert_eq!(heard, [0.5; 8]);
    }

    /// A mono 16-bit WAV of `samples` frames of a 440 Hz tone at 48 kHz.
    fn tone(samples: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let data = samples * 2;
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&48_000u32.to_le_bytes());
        out.extend_from_slice(&96_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        for i in 0..samples {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 12_000.0;
            out.extend_from_slice(&(v as i16).to_le_bytes());
        }
        out
    }

    const BANK: &str = r#"(
        version: 1,
        name: "test",
        events: [
            (name: "test.beep", root: Sample(media: "ui/beep"), bus: "ui", volume_db: 0.0, spatial: TwoD),
            (name: "test.pick", root: Random(children: [Sample(media: "ui/beep"), Sample(media: "ui/boop")]), bus: "ui", volume_db: 0.0, spatial: TwoD),
        ],
    )"#;

    #[test]
    fn a_bank_loads_with_every_sample_its_events_play() {
        let dir = std::env::temp_dir().join(format!("euc_client_bank_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sounds/ui")).unwrap();
        std::fs::write(dir.join("sounds/bank.ron"), BANK).unwrap();
        std::fs::write(dir.join("sounds/ui/beep.wav"), tone(4_800)).unwrap();
        let mut content = Content::open(ContentSource::Folder(dir.clone())).unwrap();
        let mut audio = Audio::open(AudioConfig::default(), true, "test").unwrap();
        assert_eq!(audio.device, None, "silent plays headless");
        // A sample the bank names is missing: in development it plays a placeholder click.
        audio.load_bank(&content, "sounds/bank.ron").unwrap();
        let served = content.placeholders_served();
        assert_eq!(served.len(), 1);
        assert_eq!(served[0].1, "sounds/ui/boop.wav");
        // Without placeholders, as a package loads, the error names the file.
        content.set_placeholders(false);
        let err = audio.load_bank(&content, "sounds/bank.ron").unwrap_err();
        assert!(err.contains("sounds/ui/boop.wav"), "{err}");
        std::fs::write(dir.join("sounds/ui/boop.wav"), tone(2_400)).unwrap();
        let bank = audio.load_bank(&content, "sounds/bank.ron").unwrap();
        assert_eq!(
            bank_media(&bank).into_iter().collect::<Vec<_>>(),
            ["ui/beep", "ui/boop"]
        );
        // Headless, the idle mix moves voices on until they end.
        let beep = audio
            .engine
            .post(SoundEventId::from_name("test.beep"), None, &[]);
        audio.engine.update();
        assert!(audio.engine.is_playing(beep));
        audio.idle(0.2);
        audio.engine.update();
        assert!(!audio.engine.is_playing(beep), "a 0.1 s beep ends");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_music_set_loads_with_its_layers_and_plays() {
        use euc_audio::{MusicStateId, Quantise, StingerId};
        let dir = std::env::temp_dir().join(format!("euc_client_music_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("music")).unwrap();
        std::fs::write(
            dir.join("music/music.ron"),
            r#"(
                version: 1,
                name: "test",
                segments: [(
                    name: "a", tempo: (bpm: 120.0), bars: 1,
                    layers: [(media: "low"), (media: "high", level: [(0.4, 0.0), (0.6, 1.0)])],
                )],
                states: [(name: "calm", segments: ["a"])],
                stingers: [(name: "clear", media: "clear")],
            )"#,
        )
        .unwrap();
        for name in ["low", "high", "clear"] {
            std::fs::write(dir.join(format!("music/{name}.wav")), tone(96_000)).unwrap();
        }
        let content = Content::open(ContentSource::Folder(dir.clone())).unwrap();
        let mut audio = Audio::open(AudioConfig::default(), true, "test").unwrap();
        let set = audio.load_music(&content, "music/music.ron").unwrap();
        assert_eq!(set.media().len(), 3);
        let calm = MusicStateId::from_name("calm");
        let music = audio.engine.music_mut();
        assert!(music.request(calm, Quantise::Bar));
        assert!(!music.request(MusicStateId::from_name("none"), Quantise::Bar));
        assert!(!music.stinger(StingerId::from_name("none")));
        for _ in 0..30 {
            audio.idle(1.0 / 60.0);
        }
        assert_eq!(audio.engine.music().state(), Some(calm));
        assert_eq!(audio.engine.stats().real_voices, 2, "both layers keep time");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A music set names its media without an extension, so each may be any sound file (AUD-28),
    /// loose or cooked. A WAV goes before the others.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_music_set_takes_every_sound_format_from_a_folder_and_a_package() {
        use euc_asset_pipeline::{CookMode, CookTarget, Cooker, PipelineSettings};
        let dir = std::env::temp_dir().join(format!("euc_client_formats_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let content_dir = dir.join("content");
        std::fs::create_dir_all(content_dir.join("music")).unwrap();
        let layer = |name| format!("(media: \"{name}\")");
        let layers = ["a", "b", "c", "d"].map(layer).join(", ");
        std::fs::write(
            content_dir.join("music/music.ron"),
            format!(
                "(version: 1, name: \"t\", segments: [(name: \"s\", tempo: (bpm: 120.0), \
                 bars: 1, layers: [{layers}])], states: [(name: \"calm\", segments: [\"s\"])])"
            ),
        )
        .unwrap();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/euc_asset_pipeline/tests/fixtures/sounds");
        for (name, extension) in [("a", "wav"), ("b", "flac"), ("c", "ogg"), ("d", "mp3")] {
            std::fs::copy(
                fixtures.join(format!("two_tones.{extension}")),
                content_dir.join(format!("music/{name}.{extension}")),
            )
            .unwrap();
        }

        let settings = PipelineSettings {
            local_parallelism: 1,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&dir, &content_dir, settings).unwrap();
        let mut db =
            euc_asset_db::AssetDb::open(&content_dir, euc_asset_db::DbSettings::default()).unwrap();
        let (out, target) = (dir.join("out"), CookTarget::editor());
        let report = cooker
            .cook(&mut db, &target, CookMode::Playtest, Some(&out))
            .unwrap();
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        // The WAV goes before a FLAC of the same name.
        std::fs::write(content_dir.join("music/a.flac"), "not a sound").unwrap();
        let package = out.join("editor").join(euc_asset_pipeline::PACKAGE_FILE);
        for source in [
            ContentSource::Folder(content_dir.clone()),
            ContentSource::Package(package),
        ] {
            let mut content = Content::open(source).unwrap();
            content.set_placeholders(false);
            let mut audio = Audio::open(AudioConfig::default(), true, "test").unwrap();
            let set = audio.load_music(&content, "music/music.ron").unwrap();
            assert_eq!(set.media().len(), 4);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_activating_input_is_a_gesture() {
        use euc_platform::MouseButton;
        let key = |key, pressed, repeat| RawInputKind::Key {
            key,
            pressed,
            repeat,
        };
        assert!(is_gesture(&key(KeyCode::Right, true, false)));
        assert!(is_gesture(&key(KeyCode::Space, true, false)));
        assert!(!is_gesture(&key(KeyCode::Right, true, true)), "a repeat");
        assert!(!is_gesture(&key(KeyCode::Right, false, false)), "a release");
        for key_code in [
            KeyCode::Escape,
            KeyCode::ShiftLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::CapsLock,
            KeyCode::Unknown,
        ] {
            assert!(!is_gesture(&key(key_code, true, false)), "{key_code:?}");
        }
        let click = |pressed| RawInputKind::MouseButton {
            button: MouseButton::Left,
            pressed,
        };
        assert!(is_gesture(&click(true)));
        assert!(!is_gesture(&click(false)));
        assert!(!is_gesture(&RawInputKind::MouseMove { dx: 4.0, dy: 0.0 }));
        assert!(!is_gesture(&RawInputKind::MouseWheel { dx: 0.0, dy: 1.0 }));
        // A headless engine has no output to wait: a gesture leaves it mixing as before.
        let mut audio = Audio::headless(AudioConfig::default()).unwrap();
        audio.gesture();
        audio.idle(0.01);
        assert!(!audio.engine.output_waiting());
    }

    #[test]
    #[cfg(feature = "opus")]
    #[cfg_attr(miri, ignore)]
    fn content_plays_cooked_opus() {
        use euc_asset_pipeline::{CookMode, CookTarget, Cooker, PipelineSettings};
        let dir = std::env::temp_dir().join(format!("euc_client_opus_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let content_dir = dir.join("content");
        std::fs::create_dir_all(content_dir.join("sounds/music")).unwrap();
        std::fs::write(
            content_dir.join("sounds/bank.ron"),
            r#"(version: 1, name: "music", events: [(name: "music.theme", root: Sample(media: "music/theme", looping: true), bus: "music", volume_db: 0.0, spatial: TwoD)])"#,
        )
        .unwrap();
        std::fs::write(content_dir.join("sounds/music/theme.wav"), tone(48_000)).unwrap();
        // Music cooks to Opus at any length.
        let mut importer = euc_asset_db::ImporterMeta {
            name: "wav".into(),
            version: 2,
            ..Default::default()
        };
        importer.settings.insert(
            "category".into(),
            euc_reflect::settings::SettingValue::Text("music".into()),
        );
        euc_asset_db::MetaFile::new(
            euc_asset_db::AssetId::new_v7(),
            euc_asset_db::types::AUDIO,
            importer,
        )
        .write(&content_dir.join("sounds/music/theme.wav.meta"))
        .unwrap();
        let settings = PipelineSettings {
            local_parallelism: 1,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&dir, &content_dir, settings).unwrap();
        let mut db =
            euc_asset_db::AssetDb::open(&content_dir, euc_asset_db::DbSettings::default()).unwrap();
        let out = dir.join("out");
        let report = cooker
            .cook(
                &mut db,
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        assert!(report.errors().is_empty(), "{:?}", report.errors());
        let package = out.join("editor").join(euc_asset_pipeline::PACKAGE_FILE);
        let content = Content::open(ContentSource::Package(package)).unwrap();
        match &content.sounds_media(&["sounds/music/theme.wav"]).unwrap()[0] {
            SoundMedia::Encoded { codec, .. } => assert_eq!(*codec, MediaCodec::Opus),
            other => panic!("cooked music is not Opus media: {other:?}"),
        }
        let mut audio = Audio::open(AudioConfig::default(), true, "test").unwrap();
        audio.load_bank(&content, "sounds/bank.ron").unwrap();
        let theme = audio
            .engine
            .post(SoundEventId::from_name("music.theme"), None, &[]);
        audio.engine.update();
        assert!(audio.engine.is_playing(theme));
        assert_eq!(
            audio.engine.stats().streams,
            1,
            "cooked Opus plays as a stream"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
