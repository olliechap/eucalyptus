//! The messages. Little-endian, hand-written: a frame is a header of 5 or 9 bytes and an Opus packet.

use euc_audio_codec::{is_voice_packet, MAX_VOICE_PACKET_BYTES};

use crate::{RoomId, RoomKind, SpeakerId, MAX_MUTED};

const UP_HEADER: usize = 5;
const DOWN_HEADER: usize = 9;
pub(crate) const MAX_FRAME_BYTES: usize = DOWN_HEADER + MAX_VOICE_PACKET_BYTES;
pub(crate) const MAX_CONTROL_BYTES: usize = 3 + 4 * MAX_MUTED;

/// A speaker's packet on its way to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UpFrame<'a> {
    pub room: RoomId,
    /// The floor the packet belongs to ([`FromServer::Floor`]); 0 in an open room.
    pub talk: u16,
    pub seq: u16,
    pub packet: &'a [u8],
}

/// A speaker's packet on its way to a listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DownFrame<'a> {
    pub speaker: SpeakerId,
    pub up: UpFrame<'a>,
}

impl<'a> UpFrame<'a> {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.clear();
        out.push(self.room.0);
        out.extend(self.talk.to_le_bytes());
        out.extend(self.seq.to_le_bytes());
        out.extend(self.packet);
    }

    /// `None` for anything a [`crate::VoiceClient`] would not send.
    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        let (head, packet) = bytes.split_at_checked(UP_HEADER)?;
        is_voice_packet(packet).then_some(Self {
            room: RoomId(head[0]),
            talk: u16::from_le_bytes([head[1], head[2]]),
            seq: u16::from_le_bytes([head[3], head[4]]),
            packet,
        })
    }
}

impl<'a> DownFrame<'a> {
    pub fn encode(&self, out: &mut Vec<u8>) {
        self.up.encode(out);
        let speaker = self.speaker.0.to_le_bytes();
        out.splice(UP_HEADER..UP_HEADER, speaker);
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        let (head, packet) = bytes.split_at_checked(DOWN_HEADER)?;
        is_voice_packet(packet).then_some(Self {
            speaker: SpeakerId(u32::from_le_bytes(head[5..9].try_into().ok()?)),
            up: UpFrame {
                room: RoomId(head[0]),
                talk: u16::from_le_bytes([head[1], head[2]]),
                seq: u16::from_le_bytes([head[3], head[4]]),
                packet,
            },
        })
    }
}

/// Why a player no longer speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// The time the server gave was up.
    TimeUp,
    /// The speaker said they had finished.
    Done,
    /// The server took the floor back, or silenced the speaker.
    Cut,
    /// The speaker left the room or the match.
    Left,
}

const REASONS: [EndReason; 4] = [
    EndReason::TimeUp,
    EndReason::Done,
    EndReason::Cut,
    EndReason::Left,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FromServer {
    /// `speaker` has the room's floor for `left_ms`. `yours` in the copy the speaker gets.
    Floor {
        room: RoomId,
        speaker: SpeakerId,
        talk: u16,
        left_ms: u32,
        yours: bool,
    },
    /// What `speaker` said up to `talk` is over: whatever is still to be played is dropped, unless they ended it
    /// themselves.
    End {
        room: RoomId,
        speaker: SpeakerId,
        talk: u16,
        reason: EndReason,
    },
    /// The player is in a room, and whether they may speak there; none when they no longer are.
    Room {
        room: RoomId,
        part: Option<(RoomKind, bool)>,
    },
}

/// What a room is to a player, by its number on the wire.
const PARTS: [Option<(RoomKind, bool)>; 5] = [
    None,
    Some((RoomKind::Floor, false)),
    Some((RoomKind::Floor, true)),
    Some((RoomKind::Open, false)),
    Some((RoomKind::Open, true)),
];

impl FromServer {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, room, speaker, talk) = match self {
            Self::Floor {
                room,
                speaker,
                talk,
                ..
            } => (0, room, speaker, talk),
            Self::End {
                room,
                speaker,
                talk,
                ..
            } => (1, room, speaker, talk),
            Self::Room { room, part } => {
                let part = PARTS.iter().position(|p| p == part).unwrap_or(0);
                return vec![2, room.0, part as u8];
            }
        };
        let mut out = vec![kind, room.0];
        out.extend(talk.to_le_bytes());
        out.extend(speaker.0.to_le_bytes());
        match self {
            Self::Floor { left_ms, yours, .. } => {
                out.extend(left_ms.to_le_bytes());
                out.push(u8::from(*yours));
            }
            Self::End { reason, .. } => {
                out.push(REASONS.iter().position(|r| r == reason).unwrap_or(0) as u8);
            }
            Self::Room { .. } => {}
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if let [2, room, part] = bytes {
            return Some(Self::Room {
                room: RoomId(*room),
                part: *PARTS.get(usize::from(*part))?,
            });
        }
        let (head, rest) = bytes.split_first_chunk::<8>()?;
        let room = RoomId(head[1]);
        let talk = u16::from_le_bytes([head[2], head[3]]);
        let speaker = SpeakerId(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        match (head[0], rest) {
            (0, [a, b, c, d, yours @ 0..=1]) => Some(Self::Floor {
                room,
                speaker,
                talk,
                left_ms: u32::from_le_bytes([*a, *b, *c, *d]),
                yours: *yours == 1,
            }),
            (1, [reason]) => Some(Self::End {
                room,
                speaker,
                talk,
                reason: *REASONS.get(usize::from(*reason))?,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FromClient {
    /// The player has a microphone open, or no longer.
    Microphone(bool),
    /// Everyone this player does not want to hear; replaces the last list.
    Muted(Vec<SpeakerId>),
    /// The speaker has finished before the time is up.
    Done { room: RoomId, talk: u16 },
}

impl FromClient {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Microphone(on) => vec![0, u8::from(*on)],
            Self::Muted(speakers) => {
                let mut out = vec![1];
                out.extend(speakers.iter().flat_map(|s| s.0.to_le_bytes()));
                out
            }
            Self::Done { room, talk } => {
                let [a, b] = talk.to_le_bytes();
                vec![2, room.0, a, b]
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0, on @ 0..=1] => Some(Self::Microphone(*on == 1)),
            [1, list @ ..] => {
                let (ids, rest) = list.as_chunks::<4>();
                let ok = rest.is_empty() && ids.len() <= MAX_MUTED;
                let ids = ids.iter().map(|b| SpeakerId(u32::from_le_bytes(*b)));
                ok.then(|| Self::Muted(ids.collect()))
            }
            [2, room, a, b] => Some(Self::Done {
                room: RoomId(*room),
                talk: u16::from_le_bytes([*a, *b]),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKET: [u8; 3] = [0x48, 1, 2];

    #[test]
    fn every_message_reads_back_and_fits_its_channel() {
        let up = UpFrame {
            room: RoomId(3),
            talk: 0x1234,
            seq: 0xfffe,
            packet: &PACKET,
        };
        let down = DownFrame {
            speaker: SpeakerId(0xdead_beef),
            up,
        };
        let mut bytes = Vec::new();
        up.encode(&mut bytes);
        assert_eq!(UpFrame::decode(&bytes), Some(up));
        down.encode(&mut bytes);
        assert_eq!(bytes.len(), DOWN_HEADER + PACKET.len());
        assert_eq!(DownFrame::decode(&bytes), Some(down));
        for yours in [false, true] {
            let m = FromServer::Floor {
                room: RoomId(1),
                speaker: SpeakerId(7),
                talk: 9,
                left_ms: 10_000,
                yours,
            };
            assert_eq!(FromServer::decode(&m.encode()), Some(m));
        }
        for reason in REASONS {
            let m = FromServer::End {
                room: RoomId(1),
                speaker: SpeakerId(7),
                talk: 9,
                reason,
            };
            assert_eq!(FromServer::decode(&m.encode()), Some(m));
        }
        for part in PARTS {
            let room = RoomId(4);
            let m = FromServer::Room { room, part };
            assert_eq!(FromServer::decode(&m.encode()), Some(m));
        }
        for m in [
            FromClient::Microphone(true),
            FromClient::Muted((0..MAX_MUTED as u32).map(SpeakerId).collect()),
            FromClient::Muted(Vec::new()),
            FromClient::Done {
                room: RoomId(2),
                talk: 77,
            },
        ] {
            let bytes = m.encode();
            assert!(bytes.len() <= MAX_CONTROL_BYTES);
            assert_eq!(FromClient::decode(&bytes), Some(m));
        }
    }

    #[test]
    fn a_strangers_bytes_are_refused_without_a_panic() {
        let mut seed = 5_u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as u8
        };
        for len in 0..1_200 {
            let bytes: Vec<u8> = (0..len).map(|_| next()).collect();
            let _ = UpFrame::decode(&bytes);
            let _ = DownFrame::decode(&bytes);
            let _ = FromServer::decode(&bytes);
            let _ = FromClient::decode(&bytes);
        }
        // A stereo packet, and a frame with no packet at all.
        assert_eq!(UpFrame::decode(&[0, 0, 0, 0, 0, 0x4c, 1]), None);
        assert_eq!(UpFrame::decode(&[0; 5]), None);
    }
}
