//! The server's side: rooms, the floor, and passing packets on.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use euc_reflect::settings::SettingValue;
use euc_transport::{ConnectionId, Endpoint, NetInstant, TransportEvents};

use crate::wire::{DownFrame, FromClient, FromServer, UpFrame};
use crate::{EndReason, RoomId, SpeakerId, VoiceChannels, VoiceError, PACKET_MS};

/// Packets a speaker may send at once after a pause: half a second, for a game frame that took so long.
const FRAME_BURST: f64 = 25.0;
/// Control messages a client may send at once, and each second after that.
const CONTROL_BURST: f64 = 16.0;
const CONTROL_PER_S: f64 = 8.0;
/// A speaker nobody has heard for this long no longer takes one of a listener's places.
const QUIET_US: u64 = 500_000;
/// Events kept for a game that does not take them; the oldest go first.
const MAX_EVENTS: usize = 1_024;

/// What a [`VoiceRelay`] runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct VoiceRelayConfig {
    /// The most speakers one listener hears at once (`online.voice_speakers`, 1 to 8). Who was
    /// heard first stays. The speaker of a [`RoomKind::Floor`] room is always heard.
    pub max_speakers: u8,
    /// What one speaker may send, in bits a second (`online.voice_bitrate`). A quarter more is
    /// let through, since packets differ in size.
    pub bits_per_s: u32,
}

impl Default for VoiceRelayConfig {
    fn default() -> Self {
        Self {
            max_speakers: 8,
            bits_per_s: 24_000,
        }
    }
}

impl VoiceRelayConfig {
    /// Reads `online.voice_speakers` and `online.voice_bitrate`; a missing value keeps the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut config = Self::default();
        if let Some(n) = get("online.voice_speakers").and_then(|v| v.as_f64()) {
            config.max_speakers = n.clamp(1.0, 8.0) as u8;
        }
        if let Some(bits) = get("online.voice_bitrate").and_then(|v| v.as_f64()) {
            config.bits_per_s = bits.clamp(6_000.0, 64_000.0) as u32;
        }
        config
    }
}

impl VoiceRelayConfig {
    fn bytes_per_s(&self) -> f64 {
        f64::from(self.bits_per_s) / 8.0 * 1.25
    }
}

/// Who may speak in a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    /// One player at a time, for as long as the server says ([`VoiceRelay::give_floor`]).
    Floor,
    /// Everyone in it who [`RoomPart::speaks`].
    Open,
}

/// What a player does in a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomPart {
    pub listens: bool,
    pub speaks: bool,
}

impl RoomPart {
    pub const BOTH: Self = Self {
        listens: true,
        speaks: true,
    };
    pub const LISTENS: Self = Self {
        listens: true,
        speaks: false,
    };
}

/// What happened, for the game's rules and its log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    /// A player opened a microphone, or closed it.
    Microphone {
        player: ConnectionId,
        open: bool,
    },
    FloorGiven {
        room: RoomId,
        player: ConnectionId,
    },
    /// `heard` is how long the speaker spoke for, by the packets that were passed on.
    FloorEnded {
        room: RoomId,
        player: ConnectionId,
        reason: EndReason,
        heard: Duration,
    },
}

/// Who has a room's floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloorState {
    pub player: ConnectionId,
    pub left: Duration,
    /// How long they have spoken, by the packets passed on. A muted microphone sends a few
    /// packets of silence: under half a second after two seconds of floor means nothing is
    /// heard, and the game can give the floor to someone else.
    pub heard: Duration,
}

/// Counts since the relay was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceCounts {
    /// Packets that came in and were passed on to at least one listener, or had none to go to.
    pub frames_in: u64,
    /// Copies sent to listeners, and their bytes without the packet's headers.
    pub frames_out: u64,
    pub bytes_out: u64,
    /// Packets dropped: not voice, from someone who may not speak, or of a floor that is over.
    pub refused: u64,
    /// Packets and requests dropped because their sender sent too many.
    pub over_rate: u64,
    /// Copies the transport would not take.
    pub send_failures: u64,
}

/// Lets through so much a second and so much at once.
#[derive(Debug)]
struct Bucket {
    tokens: f64,
    at: NetInstant,
}

impl Bucket {
    fn full(burst: f64, now: NetInstant) -> Self {
        Self {
            tokens: burst,
            at: now,
        }
    }

    fn take(&mut self, n: f64, rate: f64, burst: f64, now: NetInstant) -> bool {
        let refill = now.since(self.at) as f64 * 1e-6 * rate;
        self.tokens = (self.tokens + refill).min(burst);
        self.at = self.at.max(now);
        let ok = self.tokens >= n;
        if ok {
            self.tokens -= n;
        }
        ok
    }
}

/// A connection: what its client and the server said of it stays while the game adds it to
/// rooms and takes it out.
#[derive(Debug)]
struct Player {
    /// None until the game has added the player. Their client may have spoken up before.
    speaker: Option<SpeakerId>,
    microphone: bool,
    /// The server lets nobody hear them.
    silenced: bool,
    /// Whom this player asked not to hear, and whom the server keeps from them.
    muted: BTreeSet<SpeakerId>,
    blocked: BTreeSet<ConnectionId>,
    frames: Bucket,
    bytes: Bucket,
    control: Bucket,
    /// Who takes this listener's places in open rooms, and when each was last heard.
    hears: BTreeMap<ConnectionId, NetInstant>,
}

impl Player {
    fn new(config: &VoiceRelayConfig, now: NetInstant) -> Self {
        Self {
            speaker: None,
            microphone: false,
            silenced: false,
            muted: BTreeSet::new(),
            blocked: BTreeSet::new(),
            frames: Bucket::full(FRAME_BURST, now),
            bytes: Bucket::full(config.bytes_per_s(), now),
            control: Bucket::full(CONTROL_BURST, now),
            hears: BTreeMap::new(),
        }
    }

    /// Whether this listener is sent what `from` says. `floor`: it takes no place.
    fn takes(
        &mut self,
        from: ConnectionId,
        speaker: SpeakerId,
        floor: bool,
        max: usize,
        now: NetInstant,
    ) -> bool {
        if self.muted.contains(&speaker) || self.blocked.contains(&from) {
            return false;
        }
        if floor {
            return true;
        }
        self.hears.retain(|_, at| now.since(*at) < QUIET_US);
        let heard = self.hears.len() < max || self.hears.contains_key(&from);
        if heard {
            self.hears.insert(from, now);
        }
        heard
    }
}

#[derive(Debug)]
struct Talk {
    player: ConnectionId,
    until: NetInstant,
    frames: u64,
}

#[derive(Debug)]
struct Room {
    kind: RoomKind,
    members: BTreeMap<ConnectionId, RoomPart>,
    talking: Option<Talk>,
    /// The number of the last floor given.
    talk: u16,
}

/// Passes voice between players. Call [`VoiceRelay::receive`] once a frame, after the endpoint
/// is polled ([`crate::VoiceServerPlugin`] does).
#[derive(Debug)]
pub struct VoiceRelay {
    channels: VoiceChannels,
    config: VoiceRelayConfig,
    rooms: BTreeMap<RoomId, Room>,
    players: BTreeMap<ConnectionId, Player>,
    /// Control messages for the next [`VoiceRelay::receive`] to send.
    outbox: Vec<(ConnectionId, FromServer)>,
    events: Vec<VoiceEvent>,
    counts: VoiceCounts,
    now: NetInstant,
    buf: Vec<u8>,
    listeners: Vec<ConnectionId>,
}

impl VoiceRelay {
    pub fn new(channels: VoiceChannels, config: VoiceRelayConfig) -> Self {
        Self {
            channels,
            config,
            rooms: BTreeMap::new(),
            players: BTreeMap::new(),
            outbox: Vec::new(),
            events: Vec::new(),
            counts: VoiceCounts::default(),
            now: NetInstant::ZERO,
            buf: Vec::new(),
            listeners: Vec::new(),
        }
    }

    /// Makes a room, or empties the one there.
    pub fn add_room(&mut self, room: RoomId, kind: RoomKind) {
        self.remove_room(room);
        let made = Room {
            kind,
            members: BTreeMap::new(),
            talking: None,
            talk: 0,
        };
        self.rooms.insert(room, made);
    }

    pub fn remove_room(&mut self, room: RoomId) {
        self.end(room, EndReason::Cut);
        self.tell_all(room, FromServer::Room { room, part: None });
        self.rooms.remove(&room);
    }

    /// A player who has connected. `speaker` is how the other players' clients will know them.
    /// It can be called again with another speaker id, which ends a floor they have. A player
    /// who disconnects leaves by themselves.
    pub fn add_player(&mut self, player: ConnectionId, speaker: SpeakerId) {
        if self.speaker(player).is_some_and(|s| s != speaker) {
            for room in self.rooms_of(player) {
                if self.holder(room) == Some(player) {
                    self.end(room, EndReason::Cut);
                }
            }
        }
        let (config, now) = (self.config, self.now);
        let p = self.players.entry(player);
        p.or_insert_with(|| Player::new(&config, now)).speaker = Some(speaker);
    }

    /// Takes a player out of every room. While they stay connected, what their client said
    /// (a microphone, their mutes), a silence and blocks are kept for when they are added again.
    pub fn remove_player(&mut self, player: ConnectionId) {
        for room in self.rooms_of(player) {
            self.leave(room, player);
        }
        if let Some(p) = self.players.get_mut(&player) {
            p.speaker = None;
        }
    }

    fn forget(&mut self, player: ConnectionId) {
        self.remove_player(player);
        if self.players.remove(&player).is_some() {
            for other in self.players.values_mut() {
                other.blocked.remove(&player);
                other.hears.remove(&player);
            }
        }
    }

    /// Puts a player in a room, or changes what they do there. A player who comes in while
    /// someone has the floor hears the rest. Does nothing for a player who was not added.
    pub fn join(
        &mut self,
        room: RoomId,
        player: ConnectionId,
        part: RoomPart,
    ) -> Result<(), VoiceError> {
        if self.speaker(player).is_none() {
            return Ok(());
        }
        let held = {
            let r = self.rooms.get_mut(&room).ok_or(VoiceError::NoRoom(room))?;
            r.members.insert(player, part);
            r.talking.as_ref().map(|t| t.player)
        };
        self.tell_part(room, player);
        if held == Some(player) && !part.speaks {
            self.end(room, EndReason::Cut);
        } else if held.is_some() && held != Some(player) && part.listens {
            self.tell_floor(room, player);
        }
        Ok(())
    }

    pub fn leave(&mut self, room: RoomId, player: ConnectionId) {
        if self.holder(room) == Some(player) {
            self.end(room, EndReason::Left);
        }
        let Some(r) = self.rooms.get_mut(&room) else {
            return;
        };
        if r.members.remove(&player).is_none() {
            return;
        }
        // What the one who leaves is still hearing stops.
        let talk = r.talk;
        if let Some(speaker) = r.talking.as_ref().map(|t| t.player)
            && let Some(speaker) = self.speaker(speaker)
        {
            let end = FromServer::End {
                room,
                speaker,
                talk,
                reason: EndReason::Cut,
            };
            self.outbox.push((player, end));
        }
        self.tell_part(room, player);
    }

    /// Gives a [`RoomKind::Floor`] room's floor to `player` for `time`, taking it from whoever
    /// had it. Everyone in the room is told who speaks and for how long. The player who has it
    /// already goes on without a break, for `time` from now.
    pub fn give_floor(
        &mut self,
        room: RoomId,
        player: ConnectionId,
        time: Duration,
    ) -> Result<(), VoiceError> {
        let r = self.rooms.get(&room).ok_or(VoiceError::NoRoom(room))?;
        if r.kind != RoomKind::Floor {
            return Err(VoiceError::NotAFloor(room));
        }
        if !self.may_speak(r, player) {
            return Err(VoiceError::MayNotSpeak(room));
        }
        let goes_on = self.holder(room) == Some(player);
        if !goes_on {
            self.end(room, EndReason::Cut);
        }
        let us = u64::try_from(time.as_micros()).unwrap_or(u64::MAX);
        let until = self.now.add_micros(us);
        let Some(r) = self.rooms.get_mut(&room) else {
            return Err(VoiceError::NoRoom(room));
        };
        match &mut r.talking {
            Some(t) => t.until = until,
            none => {
                r.talk = r.talk.wrapping_add(1);
                *none = Some(Talk {
                    player,
                    until,
                    frames: 0,
                });
            }
        }
        let members: Vec<ConnectionId> = r.members.keys().copied().collect();
        for member in members {
            self.tell_floor(room, member);
        }
        if !goes_on {
            self.event(VoiceEvent::FloorGiven { room, player });
        }
        Ok(())
    }

    /// Takes a room's floor back. What listeners' computers have not yet played is dropped when
    /// they are told.
    pub fn end_floor(&mut self, room: RoomId) {
        self.end(room, EndReason::Cut);
    }

    /// Who has a room's floor.
    pub fn floor(&self, room: RoomId) -> Option<FloorState> {
        let t = self.rooms.get(&room)?.talking.as_ref()?;
        Some(FloorState {
            player: t.player,
            left: Duration::from_micros(t.until.since(self.now)),
            heard: heard(t),
        })
    }

    /// The players in a room who may speak there and have a microphone open: whom to pick the next speaker from.
    pub fn ready(&self, room: RoomId) -> Vec<ConnectionId> {
        let Some(r) = self.rooms.get(&room) else {
            return Vec::new();
        };
        let open = |p: &ConnectionId| self.players.get(p).is_some_and(|p| p.microphone);
        r.members
            .keys()
            .copied()
            .filter(|p| open(p) && self.may_speak(r, *p))
            .collect()
    }

    /// Lets nobody hear a player, in any room, until it is set back. Someone who has a floor
    /// loses it, and is cut off at once in open rooms.
    pub fn set_silenced(&mut self, player: ConnectionId, silenced: bool) {
        let Some(p) = self.players.get_mut(&player) else {
            return;
        };
        p.silenced = silenced;
        let speaker = p.speaker;
        for room in self.rooms_of(player) {
            self.tell_part(room, player);
        }
        let Some(speaker) = speaker.filter(|_| silenced) else {
            return;
        };
        let rooms: Vec<(RoomId, RoomKind, u16)> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.members.contains_key(&player))
            .map(|(id, r)| (*id, r.kind, r.talk))
            .collect();
        for (room, kind, talk) in rooms {
            match kind {
                RoomKind::Floor if self.holder(room) == Some(player) => {
                    self.end(room, EndReason::Cut);
                }
                RoomKind::Floor => {}
                RoomKind::Open => self.tell_all(
                    room,
                    FromServer::End {
                        room,
                        speaker,
                        talk,
                        reason: EndReason::Cut,
                    },
                ),
            }
        }
    }

    /// Keeps what `speaker` says from `listener`, in every room: a block between two accounts.
    /// Call it both ways round.
    pub fn set_blocked(&mut self, listener: ConnectionId, speaker: ConnectionId, blocked: bool) {
        if let Some(p) = self.players.get_mut(&listener) {
            if blocked {
                p.blocked.insert(speaker);
            } else {
                p.blocked.remove(&speaker);
            }
        }
    }

    /// Whether the player has a microphone open.
    pub fn has_microphone(&self, player: ConnectionId) -> bool {
        self.players.get(&player).is_some_and(|p| p.microphone)
    }

    /// Takes this frame's messages, passes the voices on and ends floors whose time is up.
    pub fn receive(&mut self, endpoint: &mut Endpoint, events: &TransportEvents, now: NetInstant) {
        self.now = self.now.max(now);
        for (player, _) in &events.disconnected {
            self.forget(*player);
        }
        // Before the packets: nothing that came after the time was up is passed on.
        let over: Vec<RoomId> = self
            .rooms
            .iter()
            .filter(|(_, r)| r.talking.as_ref().is_some_and(|t| t.until <= self.now))
            .map(|(id, _)| *id)
            .collect();
        for room in over {
            self.end(room, EndReason::TimeUp);
        }
        for m in &events.messages {
            if m.channel == self.channels.voice {
                self.pass_on(endpoint, m.connection, &m.payload);
            } else if m.channel == self.channels.control {
                // A client says what it has as it connects, which may be before the game adds it.
                let (config, now) = (self.config, self.now);
                let connected = endpoint
                    .connection(m.connection)
                    .is_some_and(|c| c.is_connected());
                if connected {
                    let p = self.players.entry(m.connection);
                    p.or_insert_with(|| Player::new(&config, now));
                }
                self.control(m.connection, &m.payload);
            }
        }
        for (player, message) in self.outbox.drain(..) {
            if let Some(c) = endpoint.connection_mut(player)
                && c.send(self.channels.control, &message.encode()).is_err()
            {
                self.counts.send_failures += 1;
            }
        }
    }

    /// What happened since the last call.
    pub fn take_events(&mut self) -> Vec<VoiceEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn counts(&self) -> VoiceCounts {
        self.counts
    }

    fn pass_on(&mut self, endpoint: &mut Endpoint, from: ConnectionId, payload: &[u8]) {
        let Some(p) = self.players.get_mut(&from) else {
            self.counts.refused += 1;
            return;
        };
        let per_s = 1_000.0 / PACKET_MS as f64;
        // A little over what it sends, since its sound card's clock is not ours.
        if !p.frames.take(1.0, per_s * 1.02, FRAME_BURST, self.now) {
            self.counts.over_rate += 1;
            return;
        }
        let (Some(speaker), Some(mut up)) = (p.speaker, UpFrame::decode(payload)) else {
            self.counts.refused += 1;
            return;
        };
        let per_s = self.config.bytes_per_s();
        if !p.bytes.take(up.packet.len() as f64, per_s, per_s, self.now) {
            self.counts.over_rate += 1;
            return;
        }
        let may = self
            .rooms
            .get(&up.room)
            .is_some_and(|r| self.may_speak(r, from));
        let room = self.rooms.get_mut(&up.room).filter(|_| may);
        let Some(room) = room else {
            self.counts.refused += 1;
            return;
        };
        let floor = room.kind == RoomKind::Floor;
        match &mut room.talking {
            Some(t) if floor && t.player == from && up.talk == room.talk => t.frames += 1,
            _ if floor => {
                self.counts.refused += 1;
                return;
            }
            _ => up.talk = room.talk,
        }
        self.counts.frames_in += 1;
        self.listeners.clear();
        let listening = room.members.iter().filter(|(_, part)| part.listens);
        self.listeners
            .extend(listening.map(|(c, _)| *c).filter(|c| *c != from));
        DownFrame { speaker, up }.encode(&mut self.buf);
        let max = usize::from(self.config.max_speakers.max(1));
        for listener in &self.listeners {
            let takes = self
                .players
                .get_mut(listener)
                .is_some_and(|p| p.takes(from, speaker, floor, max, self.now));
            if !takes {
                continue;
            }
            match endpoint
                .connection_mut(*listener)
                .map(|c| c.send(self.channels.voice, &self.buf))
            {
                Some(Ok(_)) => {
                    self.counts.frames_out += 1;
                    self.counts.bytes_out += self.buf.len() as u64;
                }
                Some(Err(_)) => self.counts.send_failures += 1,
                None => {}
            }
        }
    }

    fn control(&mut self, from: ConnectionId, payload: &[u8]) {
        let Some(p) = self.players.get_mut(&from) else {
            return;
        };
        if !p.control.take(1.0, CONTROL_PER_S, CONTROL_BURST, self.now) {
            self.counts.over_rate += 1;
            return;
        }
        match FromClient::decode(payload) {
            Some(FromClient::Microphone(open)) => {
                if std::mem::replace(&mut p.microphone, open) != open {
                    self.event(VoiceEvent::Microphone { player: from, open });
                }
            }
            Some(FromClient::Muted(list)) => p.muted = list.into_iter().collect(),
            Some(FromClient::Done { room, talk }) => {
                let current = self.rooms.get(&room).is_some_and(|r| r.talk == talk);
                if current && self.holder(room) == Some(from) {
                    self.end(room, EndReason::Done);
                }
            }
            None => self.counts.refused += 1,
        }
    }

    fn may_speak(&self, room: &Room, player: ConnectionId) -> bool {
        let speaks = room.members.get(&player).is_some_and(|part| part.speaks);
        let added = |p: &Player| p.speaker.is_some() && !p.silenced;
        speaks && self.players.get(&player).is_some_and(added)
    }

    fn speaker(&self, player: ConnectionId) -> Option<SpeakerId> {
        self.players.get(&player)?.speaker
    }

    fn rooms_of(&self, player: ConnectionId) -> Vec<RoomId> {
        let rooms = self.rooms.iter();
        rooms
            .filter(|(_, r)| r.members.contains_key(&player))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Tells a client what it may do in a room, so that it sends nothing that would be dropped.
    fn tell_part(&mut self, room: RoomId, to: ConnectionId) {
        let part = self
            .rooms
            .get(&room)
            .filter(|r| r.members.contains_key(&to))
            .map(|r| (r.kind, self.may_speak(r, to)));
        self.outbox.push((to, FromServer::Room { room, part }));
    }

    fn holder(&self, room: RoomId) -> Option<ConnectionId> {
        Some(self.rooms.get(&room)?.talking.as_ref()?.player)
    }

    fn end(&mut self, room: RoomId, reason: EndReason) {
        let Some(r) = self.rooms.get_mut(&room) else {
            return;
        };
        let Some(t) = r.talking.take() else {
            return;
        };
        let talk = r.talk;
        if let Some(speaker) = self.speaker(t.player) {
            self.tell_all(
                room,
                FromServer::End {
                    room,
                    speaker,
                    talk,
                    reason,
                },
            );
        }
        self.event(VoiceEvent::FloorEnded {
            room,
            player: t.player,
            reason,
            heard: heard(&t),
        });
    }

    fn tell_all(&mut self, room: RoomId, message: FromServer) {
        if let Some(r) = self.rooms.get(&room) {
            self.outbox
                .extend(r.members.keys().map(|member| (*member, message)));
        }
    }

    fn tell_floor(&mut self, room: RoomId, to: ConnectionId) {
        let Some(r) = self.rooms.get(&room) else {
            return;
        };
        if let Some(t) = &r.talking
            && let Some(speaker) = self.speaker(t.player)
        {
            let message = FromServer::Floor {
                room,
                speaker,
                talk: r.talk,
                left_ms: u32::try_from(t.until.since(self.now) / 1_000).unwrap_or(u32::MAX),
                yours: t.player == to,
            };
            self.outbox.push((to, message));
        }
    }

    fn event(&mut self, event: VoiceEvent) {
        if self.events.len() == MAX_EVENTS {
            self.events.remove(0);
        }
        self.events.push(event);
    }
}

fn heard(t: &Talk) -> Duration {
    Duration::from_millis(t.frames * PACKET_MS)
}
