//! A client's side: who has the floor, this player's packets out and the others' in.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use euc_transport::{ConnectionId, Endpoint, NetInstant, TransportEvents};

use crate::wire::{DownFrame, FromClient, FromServer, UpFrame};
use crate::{EndReason, RoomId, RoomKind, SpeakerId, VoiceChannels, MAX_MUTED};

/// How long changes to the mute list wait, so that a row of them is one message.
const MUTE_EVERY_US: u64 = 250_000;

/// Who has a room's floor, as this client was told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Floor {
    pub speaker: SpeakerId,
    /// This player has it: send packets with [`VoiceClient::send`].
    pub mine: bool,
    /// What is left of the time, from when the message came.
    pub left: Duration,
}

/// What a [`VoiceClient::receive`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceNews {
    /// A speaker got a room's floor.
    FloorGiven { room: RoomId, floor: Floor },
    /// What `speaker` was saying is over. Stop playing them at once when `reason` is
    /// [`EndReason::Cut`]; otherwise play what has come.
    Ended {
        room: RoomId,
        speaker: SpeakerId,
        mine: bool,
        reason: EndReason,
    },
}

/// One packet of someone's voice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeardFrame {
    pub room: RoomId,
    pub speaker: SpeakerId,
    /// Counts up by one for each 20 ms the speaker recorded, sent or not, and wraps.
    pub seq: u16,
    /// 20 ms of mono Opus, from another player's computer: checked for its shape only.
    pub packet: Vec<u8>,
}

struct Holding {
    speaker: SpeakerId,
    mine: bool,
    talk: u16,
    until: NetInstant,
}

/// Voice on a client: no sound here, only messages. `euc_voice_client::VoiceChat` adds the
/// microphone and the playing.
pub struct VoiceClient {
    channels: VoiceChannels,
    server: Option<ConnectionId>,
    now: NetInstant,
    /// The rooms this player is in, and whether they may speak there.
    rooms: BTreeMap<RoomId, (RoomKind, bool)>,
    floors: BTreeMap<RoomId, Holding>,
    /// The last talk that ended, by room and speaker: a packet of it that comes late is dropped.
    over: BTreeMap<(RoomId, SpeakerId), (u16, NetInstant)>,
    muted: BTreeSet<SpeakerId>,
    mute_dirty: bool,
    mute_sent: NetInstant,
    microphone: bool,
    microphone_dirty: bool,
    news: Vec<VoiceNews>,
    frames: Vec<HeardFrame>,
    buf: Vec<u8>,
}

/// How long a cut talk's packets are still dropped in an open room, where the same number goes on.
const OVER_US: u64 = 1_000_000;

impl VoiceClient {
    pub fn new(channels: VoiceChannels) -> Self {
        Self {
            channels,
            server: None,
            now: NetInstant::ZERO,
            rooms: BTreeMap::new(),
            floors: BTreeMap::new(),
            over: BTreeMap::new(),
            muted: BTreeSet::new(),
            mute_dirty: false,
            mute_sent: NetInstant::ZERO,
            microphone: false,
            microphone_dirty: false,
            news: Vec::new(),
            frames: Vec::new(),
            buf: Vec::new(),
        }
    }

    /// Takes this frame's messages and sends what has changed here. Call it once a frame after
    /// the endpoint is polled, then take [`Self::take_news`] and [`Self::take_frames`].
    pub fn receive(&mut self, endpoint: &mut Endpoint, events: &TransportEvents, now: NetInstant) {
        self.now = self.now.max(now);
        for (conn, _) in &events.disconnected {
            if self.server == Some(*conn) {
                self.server = None;
                self.rooms.clear();
                self.floors.clear();
                self.over.clear();
                // The next match may give the same speaker id to someone else.
                self.muted.clear();
            }
        }
        if self.server.is_none() {
            let joined = endpoint.connections().find(|c| c.is_connected());
            self.server = joined.map(|c| c.id());
            self.microphone_dirty = self.microphone;
            self.mute_dirty = !self.muted.is_empty();
            self.mute_sent = NetInstant::ZERO;
        }
        for m in &events.messages {
            if m.channel == self.channels.control {
                self.control(&m.payload);
            } else if m.channel == self.channels.voice {
                self.voice(&m.payload);
            }
        }
        let now = self.now;
        self.over.retain(|(room, _), (_, at)| {
            now.since(*at) < OVER_US || self.floors.contains_key(room)
        });
        if self.microphone_dirty && self.tell(endpoint, &FromClient::Microphone(self.microphone)) {
            self.microphone_dirty = false;
        }
        if self.mute_dirty && now.since(self.mute_sent) >= MUTE_EVERY_US {
            let list = FromClient::Muted(self.muted.iter().copied().collect());
            if self.tell(endpoint, &list) {
                self.mute_dirty = false;
                self.mute_sent = now;
            }
        }
    }

    /// What changed since the last call, in order.
    pub fn take_news(&mut self) -> Vec<VoiceNews> {
        std::mem::take(&mut self.news)
    }

    /// The packets that came since the last call.
    pub fn take_frames(&mut self) -> Vec<HeardFrame> {
        std::mem::take(&mut self.frames)
    }

    /// Who has a room's floor.
    pub fn floor(&self, room: RoomId) -> Option<Floor> {
        self.floors.get(&room).map(|h| Floor {
            speaker: h.speaker,
            mine: h.mine,
            left: Duration::from_micros(h.until.since(self.now)),
        })
    }

    /// Whether a player has any room's floor.
    pub fn has_floor(&self, speaker: SpeakerId) -> bool {
        self.floors.values().any(|h| h.speaker == speaker)
    }

    /// The server this client has voice with; none while it is not connected. Mutes last as long.
    pub fn server(&self) -> Option<ConnectionId> {
        self.server
    }

    /// Whether what this player says to a room would be passed on now: the server put them in
    /// it, they may speak there, and in a floor room the floor is theirs.
    pub fn may_speak(&self, room: RoomId) -> bool {
        self.talk(room).is_some()
    }

    /// The number a packet to `room` carries.
    fn talk(&self, room: RoomId) -> Option<u16> {
        match self.rooms.get(&room)? {
            (_, false) => None,
            (RoomKind::Open, true) => Some(0),
            (RoomKind::Floor, true) => {
                let held = self.floors.get(&room)?;
                (held.mine && held.until > self.now).then_some(held.talk)
            }
        }
    }

    /// Sends 20 ms of this player's voice to a room. `seq` counts every 20 ms recorded, also
    /// those not sent. Nothing leaves this computer unless [`Self::may_speak`]. Returns whether
    /// it was sent.
    pub fn send(&mut self, endpoint: &mut Endpoint, room: RoomId, seq: u16, packet: &[u8]) -> bool {
        let Some(talk) = self.talk(room) else {
            return false;
        };
        let up = UpFrame {
            room,
            talk,
            seq,
            packet,
        };
        up.encode(&mut self.buf);
        self.server
            .and_then(|s| endpoint.connection_mut(s))
            .is_some_and(|c| c.send(self.channels.voice, &self.buf).is_ok())
    }

    /// This player has finished before their time is up.
    pub fn done(&mut self, endpoint: &mut Endpoint, room: RoomId) {
        if let Some(h) = self.floors.get(&room).filter(|h| h.mine) {
            let talk = h.talk;
            self.tell(endpoint, &FromClient::Done { room, talk });
        }
    }

    /// Tells the server whether this player has a microphone open, so that it picks speakers who do.
    pub fn set_microphone(&mut self, open: bool) {
        self.microphone_dirty |= self.microphone != open;
        self.microphone = open;
    }

    /// Stops hearing a player, or hears them again. It works here at once; the server is told,
    /// and stops sending them. At most [`MAX_MUTED`]: returns false when there is no room.
    pub fn set_muted(&mut self, speaker: SpeakerId, muted: bool) -> bool {
        if muted && !self.muted.contains(&speaker) && self.muted.len() >= MAX_MUTED {
            return false;
        }
        self.mute_dirty |= if muted {
            self.muted.insert(speaker)
        } else {
            self.muted.remove(&speaker)
        };
        true
    }

    pub fn is_muted(&self, speaker: SpeakerId) -> bool {
        self.muted.contains(&speaker)
    }

    fn tell(&self, endpoint: &mut Endpoint, message: &FromClient) -> bool {
        self.server
            .and_then(|s| endpoint.connection_mut(s))
            .is_some_and(|c| c.send(self.channels.control, &message.encode()).is_ok())
    }

    fn control(&mut self, payload: &[u8]) {
        match FromServer::decode(payload) {
            Some(FromServer::Floor {
                room,
                speaker,
                talk,
                left_ms,
                yours,
            }) => {
                let held = Holding {
                    speaker,
                    mine: yours,
                    talk,
                    until: self.now.add_millis(u64::from(left_ms)),
                };
                self.floors.insert(room, held);
                self.over.remove(&(room, speaker));
                if let Some(floor) = self.floor(room) {
                    self.news.push(VoiceNews::FloorGiven { room, floor });
                }
            }
            Some(FromServer::End {
                room,
                speaker,
                talk,
                reason,
            }) => {
                let mine = match self.floors.get(&room) {
                    Some(h) if h.talk == talk && h.speaker == speaker => h.mine,
                    _ => false,
                };
                self.floors.retain(|r, h| *r != room || h.talk != talk);
                if reason == EndReason::Cut {
                    self.over.insert((room, speaker), (talk, self.now));
                    self.frames
                        .retain(|f| (f.room, f.speaker) != (room, speaker));
                }
                self.news.push(VoiceNews::Ended {
                    room,
                    speaker,
                    mine,
                    reason,
                });
            }
            Some(FromServer::Room { room, part }) => match part {
                Some(part) => {
                    self.rooms.insert(room, part);
                }
                None => {
                    self.rooms.remove(&room);
                    self.floors.remove(&room);
                }
            },
            None => tracing::debug!("voice: a control message that does not read"),
        }
    }

    fn voice(&mut self, payload: &[u8]) {
        let Some(DownFrame { speaker, up }) = DownFrame::decode(payload) else {
            return;
        };
        let cut = self
            .over
            .get(&(up.room, speaker))
            .is_some_and(|(talk, _)| *talk == up.talk);
        if cut || self.muted.contains(&speaker) {
            return;
        }
        self.frames.push(HeardFrame {
            room: up.room,
            speaker,
            seq: up.seq,
            packet: up.packet.to_vec(),
        });
    }
}
