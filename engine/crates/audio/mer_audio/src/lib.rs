//! Mixer, buses, PCM playback, and 3D spatial gains.
//!
//! There is no output device. Banks and music are still to do.
//! Toss, call, and crowd samples are game content and do not live here.

#![forbid(unsafe_code)]

use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BusId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventInstance(pub u64);

#[derive(Clone, Debug)]
pub struct Bus {
    pub id: BusId,
    pub parent: Option<BusId>,
    pub volume_db: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioConfig {
    pub sample_rate: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AudioError {
    #[error("unknown bus {0:?}")]
    UnknownBus(BusId),
    #[error("audio engine has no output device in this slice")]
    NoDevice,
}

struct Voice {
    instance: EventInstance,
    bus: BusId,
    volume: f32,
    samples: Vec<f32>,
    cursor: usize,
    stopped: bool,
}

/// Mixes PCM voices onto buses. [`AudioEngine::mix`] returns the block. It does
/// not open a device.
pub struct AudioEngine {
    config: AudioConfig,
    buses: Vec<Bus>,
    voices: Vec<Voice>,
    next_instance: u64,
}

impl AudioEngine {
    pub fn new(config: AudioConfig) -> Result<Self, AudioError> {
        Ok(Self {
            config,
            buses: vec![Bus {
                id: BusId(0),
                parent: None,
                volume_db: 0.0,
            }],
            voices: Vec::new(),
            next_instance: 1,
        })
    }

    pub fn config(&self) -> AudioConfig {
        self.config
    }

    /// This slice mixes in memory. Opening an output device is still to do.
    pub fn output_device(&self) -> Result<(), AudioError> {
        Err(AudioError::NoDevice)
    }

    pub fn master(&self) -> BusId {
        BusId(0)
    }

    pub fn add_bus(&mut self, parent: Option<BusId>, volume_db: f32) -> Result<BusId, AudioError> {
        if let Some(parent) = parent {
            self.bus(parent)?;
        }
        let id = BusId(self.buses.len() as u32);
        self.buses.push(Bus {
            id,
            parent,
            volume_db,
        });
        Ok(id)
    }

    pub fn set_bus_volume_db(&mut self, bus: BusId, volume_db: f32) -> Result<(), AudioError> {
        self.bus_mut(bus)?.volume_db = volume_db;
        Ok(())
    }

    /// Play interleaved PCM. `volume` is linear, multiplied by the bus chain.
    pub fn play(
        &mut self,
        samples: &[f32],
        bus: BusId,
        volume: f32,
    ) -> Result<EventInstance, AudioError> {
        self.bus(bus)?;
        let instance = EventInstance(self.next_instance);
        self.next_instance += 1;
        self.voices.push(Voice {
            instance,
            bus,
            volume,
            samples: samples.to_vec(),
            cursor: 0,
            stopped: false,
        });
        Ok(instance)
    }

    pub fn stop(&mut self, instance: EventInstance) {
        if let Some(voice) = self
            .voices
            .iter_mut()
            .find(|voice| voice.instance == instance)
        {
            voice.stopped = true;
        }
    }

    /// Mix the next `frames` of mono output and advance the voices.
    pub fn mix(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; frames];
        let gains: Vec<f32> = self
            .voices
            .iter()
            .map(|voice| {
                if voice.stopped {
                    0.0
                } else {
                    voice.volume * bus_gain(&self.buses, voice.bus)
                }
            })
            .collect();
        for (voice, gain) in self.voices.iter_mut().zip(gains) {
            if voice.stopped {
                continue;
            }
            for sample in out.iter_mut() {
                if voice.cursor >= voice.samples.len() {
                    break;
                }
                *sample += voice.samples[voice.cursor] * gain;
                voice.cursor += 1;
            }
        }
        self.voices
            .retain(|voice| !voice.stopped && voice.cursor < voice.samples.len());
        out
    }

    fn bus(&self, id: BusId) -> Result<&Bus, AudioError> {
        self.buses
            .iter()
            .find(|bus| bus.id == id)
            .ok_or(AudioError::UnknownBus(id))
    }

    fn bus_mut(&mut self, id: BusId) -> Result<&mut Bus, AudioError> {
        self.buses
            .iter_mut()
            .find(|bus| bus.id == id)
            .ok_or(AudioError::UnknownBus(id))
    }
}

/// Gain shelf for a vertical gap. Same height is 1. A large gap falls toward 0.25.
pub fn height_gain(listener_y: f32, source_y: f32) -> f32 {
    let gap = (source_y - listener_y).abs();
    (1.0 / (1.0 + gap)).clamp(0.25, 1.0)
}

/// Stereo gains from a 3D listener and source. Distance includes height.
/// The height shelf is applied on top of the horizontal pan.
pub fn spatial_gains(listener: [f32; 3], source: [f32; 3]) -> (f32, f32) {
    let dx = source[0] - listener[0];
    let dy = source[1] - listener[1];
    let dz = source[2] - listener[2];
    let distance = (dx * dx + dy * dy + dz * dz).sqrt().max(0.05);
    let (left, right) = stereo_gains(listener[0], source[0], distance);
    let shelf = height_gain(listener[1], source[1]);
    (left * shelf, right * shelf)
}

/// Constant-power pan from a listener to a source on the horizontal axis.
/// `distance` is in the same units as the positions. There is no output device.
pub fn stereo_gains(listener_x: f32, source_x: f32, distance: f32) -> (f32, f32) {
    let distance = distance.max(0.05);
    let atten = (1.0 / distance).min(1.0);
    let pan = ((source_x - listener_x) / distance).clamp(-1.0, 1.0);
    let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
    (angle.cos() * atten, angle.sin() * atten)
}

fn bus_gain(buses: &[Bus], id: BusId) -> f32 {
    let Some(bus) = buses.iter().find(|bus| bus.id == id) else {
        return 0.0;
    };
    let own = 10f32.powf(bus.volume_db / 20.0);
    match bus.parent {
        Some(parent) => own * bus_gain(buses, parent),
        None => own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_follows_bus_volume_and_stop() {
        let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
        let sfx = audio.add_bus(Some(audio.master()), -6.0206).unwrap();
        let instance = audio.play(&[1.0, 1.0, 1.0, 1.0], sfx, 1.0).unwrap();
        let mixed = audio.mix(2);
        assert!((mixed[0] - 0.5).abs() < 0.02, "{}", mixed[0]);
        assert!((mixed[1] - 0.5).abs() < 0.02);
        audio.stop(instance);
        assert_eq!(audio.mix(2), vec![0.0, 0.0]);
    }

    #[test]
    fn master_plays_the_buffer() {
        let mut audio = AudioEngine::new(AudioConfig {
            sample_rate: 48_000,
        })
        .unwrap();
        audio.play(&[0.25, -0.25], audio.master(), 1.0).unwrap();
        assert_eq!(audio.mix(2), vec![0.25, -0.25]);
        assert_eq!(audio.mix(1), vec![0.0]);
    }

    #[test]
    fn centered_source_pans_evenly() {
        let (left, right) = stereo_gains(0.0, 0.0, 1.0);
        assert!((left - right).abs() < 0.001);
        let (left, right) = stereo_gains(0.0, 2.0, 2.0);
        assert!(right > left);
        let level = spatial_gains([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
        let above = spatial_gains([0.0, 0.0, 0.0], [0.0, 4.0, 0.0]);
        let level_sum = level.0 + level.1;
        let above_sum = above.0 + above.1;
        assert!(level_sum > above_sum);
        assert!(height_gain(0.0, 0.0) > height_gain(0.0, 8.0));
    }
}
