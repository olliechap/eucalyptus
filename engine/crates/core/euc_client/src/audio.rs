//! Sound output: the audio engine on the output device, or headless when there is none.

use std::collections::BTreeSet;

use euc_asset_pipeline::Content;
use euc_audio::{AudioConfig, AudioEngine, ContainerNode, SoundBank};

/// The audio engine and the device it plays on. The client applies the player's mix and
/// mutes on focus loss as the player's settings say; the game posts its events on `engine`.
pub struct Audio {
    pub engine: AudioEngine,
    /// The output device's name. `None` plays headless: silent, or no device would open.
    pub device: Option<String>,
}

impl Audio {
    /// Opens the default output device, or a headless engine when `silent` or when no device
    /// opens. A device that will not open is reported on stderr after `program`, and the game
    /// plays silently.
    pub fn open(config: AudioConfig, silent: bool, program: &str) -> Result<Self, String> {
        if silent {
            return Self::headless(config);
        }
        match AudioEngine::open_device(config.clone()) {
            Ok(engine) => {
                let device = engine.output_device().ok().map(|o| o.device.clone());
                Ok(Self { engine, device })
            }
            Err(e) => {
                eprintln!("{program}: no sound output ({e}); playing silently");
                Self::headless(config)
            }
        }
    }

    /// An engine with no device, mixed only when asked ([`Audio::idle`]).
    pub fn headless(config: AudioConfig) -> Result<Self, String> {
        Ok(Self {
            engine: AudioEngine::new(config).map_err(|e| e.to_string())?,
            device: None,
        })
    }

    /// Loads the bank at `bank` in the game's content (such as `sounds/bank.ron`) and every
    /// sample its events play, from `<media>.wav` in the bank's folder. The samples are read
    /// together, from the content folder or the cook's package.
    pub fn load_bank(&mut self, content: &Content, bank: &str) -> Result<SoundBank, String> {
        let text = content.text(bank).map_err(|e| e.to_string())?;
        let sounds = SoundBank::from_ron(&text).map_err(|e| format!("{bank}: {e}"))?;
        let folder = bank.rsplit_once('/').map_or("", |(folder, _)| folder);
        let media: Vec<String> = bank_media(&sounds).into_iter().collect();
        let paths: Vec<String> = media
            .iter()
            .map(|name| match folder {
                "" => format!("{name}.wav"),
                folder => format!("{folder}/{name}.wav"),
            })
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let pcm = content.sounds(&paths).map_err(|e| e.to_string())?;
        for (name, wav) in media.iter().zip(pcm) {
            self.engine
                .load_media(
                    name,
                    &wav.samples,
                    usize::from(wav.channels),
                    wav.sample_rate,
                )
                .map_err(|e| format!("{name}: {e}"))?;
        }
        self.engine.load_bank(&sounds).map_err(|e| e.to_string())?;
        Ok(sounds)
    }

    /// Mixes `dt` seconds of sound when there is no device, so voices still advance and end.
    pub fn idle(&mut self, dt: f32) {
        if self.device.is_none() {
            let frames = (dt * self.engine.config().sample_rate as f32) as usize;
            let _ = self.engine.mix(frames);
        }
    }
}

/// Every media name the bank's events play, sorted.
pub fn bank_media(bank: &SoundBank) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for event in &bank.events {
        media_of(&event.root, &mut out);
    }
    out
}

fn media_of(node: &ContainerNode, out: &mut BTreeSet<String>) {
    match node {
        ContainerNode::Sample { media, .. } => {
            out.insert(media.clone());
        }
        ContainerNode::Random { children, .. }
        | ContainerNode::Sequence { children }
        | ContainerNode::Layer { children } => {
            for child in children {
                media_of(child, out);
            }
        }
        ContainerNode::Switch { cases, default, .. } => {
            for (_, child) in cases {
                media_of(child, out);
            }
            if let Some(child) = default {
                media_of(child, out);
            }
        }
        #[allow(unreachable_patterns)]
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use euc_asset_pipeline::ContentSource;
    use euc_audio::SoundEventId;

    use super::*;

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
}
