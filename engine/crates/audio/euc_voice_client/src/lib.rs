//! Live voice on a client (AUD-09): [`VoiceChat`] opens the microphone, sends what the player says to a room
//! the server lets them speak in, and plays what the others say through the audio engine, from
//! the front or from where each speaker stands. `euc_voice` has the messages and the server's side.
//!
//! Nothing is recorded, and nothing is sent unless the game says so ([`VoiceChat::talk_to`]).
//! Native builds only: a browser build would need WebCodecs for both ends.

#![cfg(not(target_arch = "wasm32"))]

mod playout;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use euc_audio::{
    AttenuationCurve, AudioEngine, AudioError, EventInstance, MicStream, SoundBank, SoundEvent,
    SoundEventId, SourceFormat, SpatialMode, VoicePriority, BANK_VERSION, SETTING_INPUT_DEVICE,
};
use euc_audio_codec::{CodecError, VoiceEncodeSettings, VoiceEncoder, OPUS_RATE, VOICE_FRAME};
use euc_ecs::Entity;
use euc_reflect::settings::SettingValue;
use euc_transport::{ChannelLayout, Endpoint, NetInstant, TransportEvents};
use euc_voice::{
    EndReason, Floor, HeardFrame, RoomId, SpeakerId, VoiceChannels, VoiceClient, VoiceError,
    VoiceNews,
};

pub use playout::PlayoutStats;
use playout::{lock, Playout, Shared, VoiceSource};

/// The bus every player's voice plays on, whose volume is `snd.voice_db`.
pub const VOICE_BUS: &str = "voice";
/// The most speakers played at once.
pub const MAX_SPEAKERS: usize = 16;

/// Open mic goes on this long after the last loud sound, so that the ends of words are sent.
const HANG_FRAMES: u32 = 20;
/// A speaker whose packets stopped this long ago no longer shows as speaking.
const SPEAKING_US: u64 = 250_000;
/// And gives up their place in the mix after this long.
const IDLE_US: u64 = 3_000_000;
/// Fades a voice that is cut off.
const CUT_FADE_MS: u16 = 15;
/// Microphone sound kept while it cannot be sent at once; older is dropped.
const MAX_WAITING: usize = VOICE_FRAME * 10;

/// News kept for a game that does not take it.
const MAX_NEWS: usize = 256;

/// When the microphone is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transmit {
    /// Whenever the game says ([`VoiceChat::talk_to`]): while a key is held, or for the whole of a floor.
    PushToTalk,
    /// Then, and only while it is louder than this, in decibels below full scale.
    OpenMic { threshold_db: f32 },
}

/// What a [`VoiceChat`] runs with.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct VoiceSettings {
    /// `online.voice_bitrate`.
    pub bits_per_s: u32,
    /// `online.voice_activation` and `online.voice_threshold_db`.
    pub transmit: Transmit,
    /// The microphone's name (`snd.input_device`); empty is the system's default.
    pub microphone: String,
    /// The least time packets wait before they are played. The wait grows by itself on an uneven link.
    pub wait_ms: u32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            bits_per_s: 24_000,
            transmit: Transmit::PushToTalk,
            microphone: String::new(),
            wait_ms: 40,
        }
    }
}

impl VoiceSettings {
    /// Reads the player's and the game's voice settings; a missing value keeps the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let number = |key: &str| get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
        if let Some(bits) = number("online.voice_bitrate") {
            s.bits_per_s = bits.clamp(6_000.0, 64_000.0) as u32;
        }
        let open = get("online.voice_activation").is_some_and(|v| v.as_str() == Some("open_mic"));
        if open {
            let db = number("online.voice_threshold_db").unwrap_or(-40.0);
            s.transmit = Transmit::OpenMic {
                threshold_db: db as f32,
            };
        }
        if let Some(v) = get(SETTING_INPUT_DEVICE) {
            s.microphone = v.as_str().unwrap_or_default().to_string();
        }
        s
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VoiceChatError {
    #[error(transparent)]
    Voice(#[from] VoiceError),
    #[error(transparent)]
    Codec(#[from] CodecError),
    #[error(transparent)]
    Audio(#[from] AudioError),
}

/// A place in the mix, taken by one speaker at a time.
struct Slot {
    playout: Shared,
    flat: SoundEventId,
    placed: SoundEventId,
    taken: Option<Taken>,
}

struct Taken {
    speaker: SpeakerId,
    instance: EventInstance,
    /// The emitter it was started on.
    at: Option<Entity>,
    heard: NetInstant,
}

struct Microphone {
    stream: MicStream,
    encoder: VoiceEncoder,
    /// Recorded and not yet encoded.
    waiting: VecDeque<f32>,
    level_db: f32,
    hang: u32,
    /// Where the last 20 ms went.
    sent_to: Option<RoomId>,
}

/// Voice chat for one player. Give [`VoiceChat::update`] the endpoint's events each frame.
pub struct VoiceChat {
    client: VoiceClient,
    settings: VoiceSettings,
    microphone: Option<Microphone>,
    talk_to: Option<RoomId>,
    /// Counts every 20 ms recorded.
    seq: u16,
    sending: bool,
    slots: Vec<Slot>,
    volumes: BTreeMap<SpeakerId, f32>,
    places: BTreeMap<SpeakerId, Entity>,
    attenuation: AttenuationCurve,
    news: Vec<VoiceNews>,
    now: NetInstant,
    scratch: Vec<f32>,
    packet: Vec<u8>,
}

impl VoiceChat {
    /// For an endpoint with this `layout`, which must have [`euc_voice::voice_channels`]. Opens
    /// nothing yet.
    pub fn new(layout: &ChannelLayout, settings: VoiceSettings) -> Result<Self, VoiceChatError> {
        Ok(Self {
            client: VoiceClient::new(VoiceChannels::from_layout(layout)?),
            settings,
            microphone: None,
            talk_to: None,
            seq: 0,
            sending: false,
            slots: Vec::new(),
            volumes: BTreeMap::new(),
            places: BTreeMap::new(),
            attenuation: AttenuationCurve {
                min_m: 4.0,
                max_m: 120.0,
                ..AttenuationCurve::default()
            },
            news: Vec::new(),
            now: NetInstant::ZERO,
            scratch: Vec::new(),
            packet: Vec::new(),
        })
    }

    /// Opens the microphone the settings name and tells the server this player has one. The
    /// system shows its "recording" sign until [`Self::close_microphone`]. Takes up to a few
    /// hundred milliseconds, so call it on a loading screen or in a menu.
    #[cfg(feature = "device")]
    pub fn open_microphone(&mut self) -> Result<(), VoiceChatError> {
        let stream = MicStream::open(&self.settings.microphone)?;
        self.use_microphone(stream)
    }

    /// Speaks through a microphone the game opened itself ([`MicStream::fed`]).
    pub fn use_microphone(&mut self, stream: MicStream) -> Result<(), VoiceChatError> {
        let encoder = self.encoder()?;
        self.microphone = Some(Microphone {
            stream,
            encoder,
            waiting: VecDeque::new(),
            level_db: f32::NEG_INFINITY,
            hang: 0,
            sent_to: None,
        });
        self.client.set_microphone(true);
        Ok(())
    }

    fn encoder(&self) -> Result<VoiceEncoder, CodecError> {
        VoiceEncoder::new(VoiceEncodeSettings {
            bits_per_s: self.settings.bits_per_s,
            ..VoiceEncodeSettings::default()
        })
    }

    /// Takes changed settings, from the next 20 ms said and the next speaker heard. Another
    /// microphone is used from the next [`Self::open_microphone`].
    pub fn set_settings(&mut self, settings: VoiceSettings) -> Result<(), VoiceChatError> {
        let bitrate = self.settings.bits_per_s != settings.bits_per_s;
        self.settings = settings;
        let encoder = self.encoder()?;
        if let Some(mic) = &mut self.microphone {
            // What kept an open microphone open may not hold any more.
            mic.hang = 0;
            if bitrate {
                mic.encoder = encoder;
            }
        }
        Ok(())
    }

    /// The microphone in use, which is the system's default when the one the settings name is
    /// not there; `None` without one.
    pub fn microphone_name(&self) -> Option<&str> {
        self.microphone.as_ref().map(|m| m.stream.name())
    }

    pub fn close_microphone(&mut self) {
        self.microphone = None;
        self.sending = false;
        self.client.set_microphone(false);
    }

    /// False also after the microphone was unplugged: open it again when the player asks.
    pub fn has_microphone(&self) -> bool {
        self.microphone.is_some()
    }

    /// How loud the microphone is now, in decibels below full scale, for a meter in the
    /// settings; `None` without one. It works while nothing is sent.
    pub fn microphone_db(&self) -> Option<f32> {
        self.microphone.as_ref().map(|m| m.level_db)
    }

    /// Sends the microphone to `room` from now on, or nowhere. Call it while the talk key is
    /// held, or when [`Self::floor`] says the floor is this player's. Nothing leaves this
    /// computer while the server would not pass it on. Going to nowhere in such a room keeps the floor; [`Self::done`] gives it up.
    pub fn talk_to(&mut self, room: Option<RoomId>) {
        self.talk_to = room;
    }

    /// The microphone is being sent now: show the player.
    pub fn is_sending(&self) -> bool {
        self.sending
    }

    /// Ends this player's own floor early.
    pub fn done(&mut self, endpoint: &mut Endpoint, room: RoomId) {
        self.client.done(endpoint, room);
    }

    /// Who has a room's floor, and how long is left.
    pub fn floor(&self, room: RoomId) -> Option<Floor> {
        self.client.floor(room)
    }

    /// Who is heard speaking now, for the signs beside their names.
    pub fn speaking(&self) -> impl Iterator<Item = SpeakerId> + '_ {
        self.slots
            .iter()
            .filter_map(|s| s.taken.as_ref())
            .filter(|t| self.now.since(t.heard) < SPEAKING_US)
            .map(|t| t.speaker)
    }

    /// Stops hearing a player at once, or hears them again. Keep the player's choices with
    /// their friends and blocks: this, their volumes and places last for the connection, since the
    /// next match may number the players anew. False when 256 are muted already.
    pub fn set_muted(&mut self, audio: &mut AudioEngine, speaker: SpeakerId, muted: bool) -> bool {
        if muted {
            self.cut(audio, speaker);
        }
        self.client.set_muted(speaker, muted)
    }

    pub fn is_muted(&self, speaker: SpeakerId) -> bool {
        self.client.is_muted(speaker)
    }

    /// How loud one player is for this listener: 1 as they speak, up to 4.
    pub fn set_volume(&mut self, speaker: SpeakerId, volume: f32) {
        let volume = if volume.is_finite() { volume } else { 1.0 };
        let volume = volume.clamp(0.0, 4.0);
        self.volumes.insert(speaker, volume);
        if let Some(slot) = self.slot_of(speaker) {
            lock(&self.slots[slot].playout).gain = volume;
        }
    }

    /// Plays a player's voice from `emitter`, an entity the game keeps placed in the audio
    /// engine ([`AudioEngine::set_emitter`]), or from the front, as a radio would. From the
    /// next time they start to speak.
    pub fn place(&mut self, speaker: SpeakerId, emitter: Option<Entity>) {
        match emitter {
            Some(e) => self.places.insert(speaker, e),
            None => self.places.remove(&speaker),
        };
    }

    /// How placed voices fade with distance. Set it before the first voice plays. At first:
    /// full within 4 m, silent past 120 m.
    pub fn set_attenuation(&mut self, curve: AttenuationCurve) {
        self.attenuation = curve;
    }

    /// How a speaker's sound has come through, while they have a place in the mix.
    pub fn stats(&self, speaker: SpeakerId) -> Option<PlayoutStats> {
        self.slot_of(speaker)
            .map(|slot| lock(&self.slots[slot].playout).stats)
    }

    /// What the server said since the last call: floors given and ended.
    pub fn take_news(&mut self) -> Vec<VoiceNews> {
        std::mem::take(&mut self.news)
    }

    /// Takes this frame's voice, and sends this player's. Call it once a frame, after the endpoint is polled and
    /// before [`AudioEngine::update`]. `now` is the endpoint's time.
    pub fn update(
        &mut self,
        audio: &mut AudioEngine,
        endpoint: &mut Endpoint,
        events: &TransportEvents,
        now: NetInstant,
    ) -> Result<(), VoiceChatError> {
        self.now = self.now.max(now);
        let before = self.client.server();
        self.client.receive(endpoint, events, now);
        if before.is_some() && self.client.server() != before {
            self.volumes.clear();
            self.places.clear();
            let heard: Vec<SpeakerId> = self.slots.iter().filter_map(speaker_in).collect();
            for speaker in heard {
                self.cut(audio, speaker);
            }
        }
        for news in self.client.take_news() {
            if let VoiceNews::Ended {
                speaker,
                reason: EndReason::Cut,
                ..
            } = news
            {
                self.cut(audio, speaker);
            }
            if self.news.len() == MAX_NEWS {
                self.news.remove(0);
            }
            self.news.push(news);
        }
        for slot in &self.slots {
            lock(&slot.playout).set_now(now);
        }
        // A voice that cannot be played does not keep this player from being heard.
        let mut played = Ok(());
        for frame in self.client.take_frames() {
            played = played.and(self.hear(audio, frame));
        }
        for slot in &mut self.slots {
            if let Some(t) = &slot.taken
                && now.since(t.heard) > IDLE_US
            {
                audio.stop(t.instance, CUT_FADE_MS);
                slot.taken = None;
            }
        }
        played.and(self.record(endpoint))
    }

    fn slot_of(&self, speaker: SpeakerId) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| speaker_in(s) == Some(speaker))
    }

    fn cut(&mut self, audio: &mut AudioEngine, speaker: SpeakerId) {
        if let Some(slot) = self.slot_of(speaker) {
            let slot = &mut self.slots[slot];
            lock(&slot.playout).clear();
            if let Some(t) = slot.taken.take() {
                audio.stop(t.instance, CUT_FADE_MS);
            }
        }
    }

    /// A place for `speaker`: theirs, a free one, or a new one. `None` when all are taken.
    fn slot_for(
        &mut self,
        audio: &mut AudioEngine,
        speaker: SpeakerId,
    ) -> Result<Option<usize>, VoiceChatError> {
        if let Some(slot) = self.slot_of(speaker) {
            return Ok(Some(slot));
        }
        // One whose last voice has faded: two voices must not draw on the same packets.
        let free = self
            .slots
            .iter()
            .position(|s| s.taken.is_none() && Arc::strong_count(&s.playout) <= SLOT_HOLDERS);
        let slot = match free {
            Some(slot) => slot,
            None if self.slots.len() < MAX_SPEAKERS => {
                let slot = self.add_slot(audio)?;
                self.slots.push(slot);
                self.slots.len() - 1
            }
            None => {
                self.make_room(audio, speaker);
                return Ok(None);
            }
        };
        let volume = self.volumes.get(&speaker).copied().unwrap_or(1.0);
        let at = self.places.get(&speaker).copied();
        let s = &mut self.slots[slot];
        {
            let mut playout = lock(&s.playout);
            *playout = Playout::new(self.settings.wait_ms);
            playout.gain = volume;
            playout.set_now(self.now);
        }
        let event = if at.is_some() { s.placed } else { s.flat };
        let instance = audio.try_post(event, at, &[], None)?;
        s.taken = Some(Taken {
            speaker,
            instance,
            at,
            heard: self.now,
        });
        Ok(Some(slot))
    }

    /// Frees the place of whoever has been quiet longest, for a packet soon after this one.
    /// Only the one with a floor takes it from someone still speaking.
    fn make_room(&mut self, audio: &mut AudioEngine, speaker: SpeakerId) {
        let fading = self.slots.iter().any(|s| s.taken.is_none());
        let has_floor = |s| self.client.has_floor(s);
        let quietest = self
            .slots
            .iter()
            .filter_map(|s| s.taken.as_ref())
            .filter(|t| !has_floor(t.speaker))
            .min_by_key(|t| t.heard);
        if let Some(t) = quietest.filter(|_| !fading)
            && (has_floor(speaker) || self.now.since(t.heard) >= SPEAKING_US)
        {
            self.cut(audio, t.speaker);
        }
    }

    /// A place in the mix: a sound that draws on its packets, and the two events that play it.
    fn add_slot(&self, audio: &mut AudioEngine) -> Result<Slot, VoiceChatError> {
        let playout: Shared = Arc::new(Mutex::new(Playout::new(self.settings.wait_ms)));
        let n = self.slots.len();
        let media = format!("euc.voice.{n}");
        let format = SourceFormat {
            channels: 1,
            sample_rate: OPUS_RATE,
            frames: None,
        };
        let shared = Arc::clone(&playout);
        audio.load_sound_source(&media, format, move || {
            Box::new(VoiceSource::new(Arc::clone(&shared)))
        })?;
        let event = |how: &str, spatial| SoundEvent {
            spatial,
            priority: VoicePriority::High,
            attenuation: self.attenuation.clone(),
            ..SoundEvent::simple(&format!("{media}.{how}"), &media, VOICE_BUS)
        };
        let flat = event("flat", SpatialMode::TwoD);
        let placed = event("placed", SpatialMode::ThreeD { spread_deg: 0.0 });
        let slot = Slot {
            playout,
            flat: flat.id(),
            placed: placed.id(),
            taken: None,
        };
        audio.load_bank(&SoundBank {
            version: BANK_VERSION,
            name: media,
            events: vec![flat, placed],
        })?;
        Ok(slot)
    }

    fn hear(&mut self, audio: &mut AudioEngine, frame: HeardFrame) -> Result<(), VoiceChatError> {
        // Someone who moved from the front to a place, or the other way, between two sentences.
        if let Some(slot) = self.slot_of(frame.speaker)
            && let Some(t) = &self.slots[slot].taken
            && t.at != self.places.get(&frame.speaker).copied()
            && lock(&self.slots[slot].playout).is_idle()
        {
            self.cut(audio, frame.speaker);
        }
        let Some(slot) = self.slot_for(audio, frame.speaker)? else {
            return Ok(());
        };
        let slot = &mut self.slots[slot];
        lock(&slot.playout).push(frame.seq, frame.packet);
        if let Some(t) = &mut slot.taken {
            t.heard = self.now;
        }
        Ok(())
    }

    /// Reads the microphone, and encodes and sends each whole 20 ms of it.
    fn record(&mut self, endpoint: &mut Endpoint) -> Result<(), VoiceChatError> {
        self.sending = false;
        let Some(mic) = &mut self.microphone else {
            return Ok(());
        };
        self.scratch.clear();
        mic.stream.read(&mut self.scratch);
        mic.waiting.extend(&self.scratch);
        let excess = mic.waiting.len().saturating_sub(MAX_WAITING);
        mic.waiting.drain(..excess);
        let room = self.talk_to.filter(|room| self.client.may_speak(*room));
        while mic.waiting.len() >= VOICE_FRAME {
            let mut pcm = [0.0; VOICE_FRAME];
            for (to, from) in pcm.iter_mut().zip(mic.waiting.drain(..VOICE_FRAME)) {
                *to = from;
            }
            self.seq = self.seq.wrapping_add(1);
            let power = pcm.iter().map(|s| s * s).sum::<f32>() / VOICE_FRAME as f32;
            mic.level_db = 10.0 * power.max(1e-10).log10();
            mic.hang = match self.settings.transmit {
                Transmit::OpenMic { threshold_db } if mic.level_db < threshold_db => {
                    mic.hang.saturating_sub(1)
                }
                _ => HANG_FRAMES,
            };
            let to = room.filter(|_| mic.hang > 0);
            if to.is_some() && to != mic.sent_to {
                // A packet carries a copy of the one before it, which others may have heard.
                mic.encoder.reset()?;
            }
            mic.sent_to = to;
            let Some(room) = to else {
                continue;
            };
            self.sending = true;
            mic.encoder.encode(&pcm, &mut self.packet)?;
            if !self.packet.is_empty() {
                self.client.send(endpoint, room, self.seq, &self.packet);
            }
        }
        if mic.stream.is_lost() {
            self.close_microphone();
        }
        Ok(())
    }
}

fn speaker_in(slot: &Slot) -> Option<SpeakerId> {
    slot.taken.as_ref().map(|t| t.speaker)
}

/// Who holds a slot's packets when no voice plays them: the slot, and the sound's opener.
const SLOT_HOLDERS: usize = 2;
