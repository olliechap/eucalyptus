//! Sound through `mer_audio`: the bank in `content/sounds/bank.ron`, its WAV media, and the
//! step from game events to posted sound events.

use std::collections::BTreeSet;
use std::path::Path;

use mer_asset_pipeline::decode_wav;
use mer_audio::{AudioConfig, AudioEngine, ContainerNode, EventInstance, SoundBank, SoundEventId};

use crate::round::Round;
use crate::scene::Surface;
use crate::session::GameEvent;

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

/// The game's sound: an engine on the output device (or headless when there is none) and the
/// loops it keeps running.
pub struct Sound {
    engine: AudioEngine,
    pub device: Option<String>,
    motor: EventInstance,
    wind: EventInstance,
    murmur: EventInstance,
}

fn id(name: &str) -> SoundEventId {
    SoundEventId::from_name(name)
}

impl Sound {
    /// Opens the output device and loads the bank and its media from `sounds`.
    pub fn new(sounds: &Path, silent: bool) -> Result<Self, String> {
        let config = AudioConfig::default();
        let (engine, device) = if silent {
            (AudioEngine::new(config).map_err(|e| e.to_string())?, None)
        } else {
            match AudioEngine::open_device(config.clone()) {
                Ok(engine) => {
                    let name = engine.output_device().ok().map(|o| o.device.clone());
                    (engine, name)
                }
                Err(e) => {
                    eprintln!("sky-pool-drop: no sound output ({e}); playing silently");
                    (AudioEngine::new(config).map_err(|e| e.to_string())?, None)
                }
            }
        };
        let mut sound = Self {
            engine,
            device,
            motor: EventInstance::NONE,
            wind: EventInstance::NONE,
            murmur: EventInstance::NONE,
        };
        let text = std::fs::read_to_string(sounds.join("bank.ron")).map_err(|e| e.to_string())?;
        let bank = SoundBank::from_ron(&text).map_err(|e| e.to_string())?;
        let mut media = BTreeSet::new();
        for event in &bank.events {
            media_of(&event.root, &mut media);
        }
        for name in media {
            let path = sounds.join(format!("{name}.wav"));
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let wav = decode_wav(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
            sound
                .engine
                .load_media(
                    &name,
                    &wav.samples,
                    usize::from(wav.channels),
                    wav.sample_rate,
                )
                .map_err(|e| format!("{name}: {e}"))?;
        }
        sound.engine.load_bank(&bank).map_err(|e| e.to_string())?;
        Ok(sound)
    }

    fn post(&mut self, name: &str) -> EventInstance {
        self.engine.post(id(name), None, &[])
    }

    fn stop(&mut self, which: EventInstance, fade_ms: u16) {
        if !which.is_none() {
            self.engine.stop(which, fade_ms);
        }
    }

    pub fn ui_click(&mut self) {
        self.post("spd.ui.click");
    }

    pub fn ui_confirm(&mut self) {
        self.post("spd.ui.confirm");
    }

    pub fn ui_back(&mut self) {
        self.post("spd.ui.back");
    }

    /// Starts the round's wind bed and the party's murmur, or stops them with `None`.
    pub fn set_round(&mut self, round: Option<Round>) {
        let (wind, murmur) = (self.wind, self.murmur);
        self.stop(wind, 600);
        self.stop(murmur, 600);
        self.wind = EventInstance::NONE;
        self.murmur = EventInstance::NONE;
        let motor = self.motor;
        self.stop(motor, 100);
        self.motor = EventInstance::NONE;
        let Some(round) = round else {
            return;
        };
        let bed = match round {
            Round::TierOne => "spd.wind.light",
            Round::TierTwo | Round::NightRun => "spd.wind.moderate",
            Round::TierThree => "spd.wind.strong",
        };
        self.wind = self.post(bed);
        self.murmur = self.post("spd.crowd.murmur");
    }

    /// Plays what this frame's game events sound like.
    pub fn play(&mut self, events: &[GameEvent]) {
        for event in events {
            match event {
                GameEvent::HoistStarted => {
                    self.post("spd.hoist.start");
                    self.post("spd.hoist.chain");
                    self.motor = self.post("spd.hoist.motor");
                }
                GameEvent::HoistStopped => {
                    let motor = self.motor;
                    self.stop(motor, 150);
                    self.motor = EventInstance::NONE;
                    self.post("spd.hoist.stop");
                }
                GameEvent::Footstep(surface) => {
                    match surface {
                        Surface::Slab => self.post("spd.step.concrete"),
                        _ => self.post("spd.step.steel"),
                    };
                }
                GameEvent::LadderRung => {
                    self.post("spd.ladder.rung");
                }
                GameEvent::CheckpointReached(_) | GameEvent::OnBeam => {
                    self.post("spd.clank");
                }
                GameEvent::Jumped => {
                    self.post("spd.jump");
                }
                GameEvent::FallStarted => {
                    self.post("spd.fall.whoosh");
                }
                GameEvent::GustWarning => {
                    self.post("spd.gust.warning");
                }
                GameEvent::GustStarted => {
                    self.post("spd.gust");
                }
                GameEvent::Splash(_) => {
                    self.post("spd.splash");
                }
                GameEvent::Slab(_) => {
                    self.post("spd.slab");
                }
                GameEvent::CrowdCheer => {
                    self.post("spd.crowd.cheer");
                }
                GameEvent::CallTen => {
                    self.post("spd.crowd.ten");
                    self.post("spd.call.ten");
                }
                _ => {}
            }
        }
        self.engine.update();
    }

    /// Mixes `frames` when there is no device, so voices still advance and end.
    pub fn idle(&mut self, frames: usize) {
        if self.device.is_none() {
            let _ = self.engine.mix(frames);
        }
    }
}
