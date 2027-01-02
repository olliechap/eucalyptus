//! The relay and its clients, over the transport.

mod common;

use std::time::Duration;

use common::{speaker, Match, Seat};
use euc_transport::ChannelLayout;
use euc_voice::{
    EndReason, RoomId, RoomKind, RoomPart, SpeakerId, VoiceChannels, VoiceError, VoiceEvent,
    VoiceNews, VoiceRelay, VoiceRelayConfig,
};

const FLOOR: RoomId = RoomId(0);
const TEAM: RoomId = RoomId(1);
/// 20 ms, mono, one frame.
const PACKET: [u8; 40] = [0x48; 40];

/// A match whose players are all in the room `FLOOR`, a floor.
fn floor_match(players: usize) -> Match {
    let mut m = Match::new(players, None);
    m.relay.add_room(FLOOR, RoomKind::Floor);
    let ids: Vec<_> = m.seats.iter().map(|s| s.id).collect();
    for id in ids {
        m.relay.join(FLOOR, id, RoomPart::BOTH).unwrap();
    }
    m
}

/// Everyone speaks in `room` for `ms`, and how many packets each then heard, by speaker's seat.
fn all_speak(m: &mut Match, room: RoomId, ms: u64) -> Vec<Vec<usize>> {
    let ids: Vec<_> = m.seats.iter().map(|s| s.speaker()).collect();
    let mut heard = vec![vec![0; ids.len()]; ids.len()];
    for seq in 0..ms / 20 + 2 {
        m.step(20, |i, seat| {
            for frame in seat.voice.take_frames() {
                assert_eq!(frame.packet, PACKET);
                let who = ids.iter().position(|s| *s == frame.speaker).unwrap();
                heard[i][who] += 1;
            }
            if seq < ms / 20 {
                seat.voice
                    .send(&mut seat.endpoint, room, seq as u16, &PACKET);
            }
        });
    }
    heard
}

fn news(m: &mut Match, seat: usize) -> Vec<VoiceNews> {
    let Seat { voice, .. } = &mut m.seats[seat];
    voice.take_news()
}

#[test]
fn only_the_one_with_the_floor_is_heard_and_by_everyone_else() {
    let mut m = floor_match(5);
    let id = m.seats[2].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(10))
        .unwrap();
    m.step(20, |_, _| {});
    for (i, seat) in m.seats.iter().enumerate() {
        let floor = seat.voice.floor(FLOOR).expect("nobody told this client");
        assert_eq!((floor.speaker, floor.mine), (speaker(id), i == 2));
        assert!(floor.left > Duration::from_secs(9), "{floor:?}");
    }
    let heard = all_speak(&mut m, FLOOR, 1_000);
    for (i, row) in heard.iter().enumerate() {
        for (who, n) in row.iter().enumerate() {
            assert_eq!(
                *n,
                if who == 2 && i != 2 { 50 } else { 0 },
                "{i} heard {who}"
            );
        }
    }
    let floor = m.relay.floor(FLOOR).unwrap();
    assert_eq!((floor.player, floor.heard), (id, Duration::from_secs(1)));
    assert_eq!(m.relay.counts().frames_out, 200);
}

#[test]
fn the_time_runs_out_on_the_server_whatever_the_speaker_does() {
    let mut m = floor_match(2);
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_millis(500))
        .unwrap();
    m.step(20, |_, _| {});
    let heard = all_speak(&mut m, FLOOR, 2_000);
    assert!((22..=25).contains(&heard[1][0]), "{}", heard[1][0]);
    assert_eq!(m.relay.floor(FLOOR), None);
    assert!(m.relay.take_events().iter().any(|e| matches!(
        e,
        VoiceEvent::FloorEnded { player, reason: EndReason::TimeUp, .. } if *player == id
    )));
    let end = news(&mut m, 1).pop();
    assert!(
        matches!(
            end,
            Some(VoiceNews::Ended {
                reason: EndReason::TimeUp,
                mine: false,
                ..
            })
        ),
        "{end:?}"
    );
    assert_eq!(m.seats[1].voice.floor(FLOOR), None);
}

#[test]
fn a_cut_drops_what_was_on_its_way_and_the_next_speaker_is_heard() {
    let mut m = floor_match(3);
    let (a, b) = (m.seats[0].id, m.seats[1].id);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(10))
        .unwrap();
    m.step(20, |_, _| {});
    // The packet is in the client's hands, not yet taken, when it learns of the cut.
    m.step(20, |i, seat| {
        if i == 0 {
            assert!(seat.voice.send(&mut seat.endpoint, FLOOR, 0, &PACKET));
        }
    });
    m.step(20, |_, _| {});
    m.relay.end_floor(FLOOR);
    m.relay
        .give_floor(FLOOR, b, Duration::from_secs(10))
        .unwrap();
    m.step(20, |i, seat| {
        if i == 0 {
            assert!(!seat.voice.send(&mut seat.endpoint, FLOOR, 1, &PACKET));
        }
    });
    assert_eq!(m.seats[2].voice.take_frames(), Vec::new());
    let told = news(&mut m, 2);
    let cut = told.iter().position(
        |n| matches!(n, VoiceNews::Ended { reason: EndReason::Cut, speaker: s, .. } if *s == speaker(a)),
    );
    let next = told.iter().rposition(
        |n| matches!(n, VoiceNews::FloorGiven { floor, .. } if floor.speaker == speaker(b)),
    );
    assert!(cut.is_some() && cut < next, "{told:?}");
    assert_eq!(all_speak(&mut m, FLOOR, 200)[2], [0, 10, 0]);
}

#[test]
fn a_speaker_may_finish_early_and_a_late_joiner_hears_the_rest() {
    let mut m = floor_match(3);
    let (a, late) = (m.seats[0].id, m.seats[2].id);
    m.relay.leave(FLOOR, late);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(10))
        .unwrap();
    m.step(20, |_, _| {});
    assert_eq!(m.seats[2].voice.floor(FLOOR), None);
    m.relay.join(FLOOR, late, RoomPart::LISTENS).unwrap();
    m.step(20, |_, _| {});
    assert!(m.seats[2].voice.floor(FLOOR).is_some());
    assert_eq!(all_speak(&mut m, FLOOR, 200)[2][0], 10);
    m.step(20, |i, seat| {
        if i == 0 {
            seat.voice.done(&mut seat.endpoint, FLOOR);
        }
    });
    m.step(20, |_, _| {});
    assert_eq!(m.relay.floor(FLOOR), None);
    let last = news(&mut m, 2).pop();
    assert!(
        matches!(
            last,
            Some(VoiceNews::Ended {
                reason: EndReason::Done,
                ..
            })
        ),
        "{last:?}"
    );
    // One who only listens is never given the floor.
    assert_eq!(
        m.relay.give_floor(FLOOR, late, Duration::from_secs(1)),
        Err(VoiceError::MayNotSpeak(FLOOR))
    );
}

#[test]
fn a_listener_mutes_a_speaker_and_the_server_stops_sending() {
    let mut m = floor_match(3);
    let a = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |i, seat| {
        if i == 1 {
            assert!(seat.voice.set_muted(speaker(a), true));
        }
    });
    let heard = all_speak(&mut m, FLOOR, 1_000);
    assert_eq!((heard[1][0], heard[2][0]), (0, 50));
    // Nearly all of them were never sent.
    assert!(m.relay.counts().frames_out < 55);
    m.seats[1].voice.set_muted(speaker(a), false);
    for _ in 0..20 {
        m.step(20, |_, _| {});
    }
    assert_eq!(all_speak(&mut m, FLOOR, 200)[1][0], 10);
    // A block by the server, which the listener did not ask for.
    let b = m.seats[1].id;
    m.relay.set_blocked(b, a, true);
    assert_eq!(all_speak(&mut m, FLOOR, 200)[1][0], 0);
}

#[test]
fn a_silenced_player_is_heard_nowhere_and_loses_the_floor() {
    let mut m = floor_match(3);
    let (a, b) = (m.seats[0].id, m.seats[1].id);
    m.relay.add_room(TEAM, RoomKind::Open);
    for id in [a, b] {
        m.relay.join(TEAM, id, RoomPart::BOTH).unwrap();
    }
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    assert_eq!(all_speak(&mut m, TEAM, 200)[1], [10, 0, 0]);
    m.relay.set_silenced(a, true);
    m.step(20, |_, _| {});
    assert_eq!(m.relay.floor(FLOOR), None);
    assert_eq!(all_speak(&mut m, TEAM, 200)[1], [0, 0, 0]);
    assert!(m
        .relay
        .give_floor(FLOOR, a, Duration::from_secs(1))
        .is_err());
    m.relay.set_silenced(a, false);
    // The client drops what it was told is over for a second.
    for _ in 0..60 {
        m.step(20, |_, _| {});
    }
    assert_eq!(all_speak(&mut m, TEAM, 200)[1], [10, 0, 0]);
    // The third player is not on the team, so never heard it.
    assert!(m.relay.give_floor(TEAM, a, Duration::from_secs(1)).is_err());
}

#[test]
fn an_open_room_gives_a_listener_eight_speakers_and_keeps_them() {
    let mut m = Match::new(12, None);
    m.relay.add_room(TEAM, RoomKind::Open);
    let ids: Vec<_> = m.seats.iter().map(|s| s.id).collect();
    for id in &ids {
        m.relay.join(TEAM, *id, RoomPart::BOTH).unwrap();
    }
    for (i, row) in all_speak(&mut m, TEAM, 400).iter().enumerate() {
        let whole = row.iter().filter(|n| **n == 20).count();
        let some = row.iter().filter(|n| **n > 0).count();
        assert_eq!((whole, some), (8, 8), "listener {i}: {row:?}");
    }
}

#[test]
fn the_server_knows_who_has_a_microphone() {
    let mut m = floor_match(3);
    let b = m.seats[1].id;
    assert_eq!(m.relay.ready(FLOOR), []);
    m.seats[1].voice.set_microphone(true);
    m.step(20, |_, _| {});
    m.step(20, |_, _| {});
    assert_eq!(m.relay.ready(FLOOR), [b]);
    assert!(m.relay.has_microphone(b));
    let opened = VoiceEvent::Microphone {
        player: b,
        open: true,
    };
    assert!(m.relay.take_events().contains(&opened));
    m.relay.set_silenced(b, true);
    assert_eq!(m.relay.ready(FLOOR), []);
}

#[test]
fn a_speaker_who_leaves_frees_the_floor() {
    let mut m = floor_match(3);
    let a = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.server
        .disconnect(a, euc_transport::DisconnectReason::Kicked);
    for _ in 0..5 {
        m.step(20, |_, _| {});
    }
    assert_eq!(m.relay.floor(FLOOR), None);
    let last = news(&mut m, 1).pop();
    assert!(
        matches!(
            last,
            Some(VoiceNews::Ended {
                reason: EndReason::Left | EndReason::Cut,
                ..
            })
        ),
        "{last:?}"
    );
}

#[test]
fn a_flood_is_held_to_what_a_voice_sends() {
    let mut m = floor_match(2);
    let a = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    let mut heard = 0;
    for step in 0..50 {
        m.step(20, |i, seat| {
            if i == 0 {
                for n in 0..20 {
                    seat.voice
                        .send(&mut seat.endpoint, FLOOR, step * 20 + n, &PACKET);
                }
            }
            heard += seat.voice.take_frames().len();
        });
    }
    // A second's worth, and the half second a slow game may catch up on.
    assert!(heard <= 77, "{heard}");
    assert!(m.relay.counts().over_rate > 800);
}

#[test]
fn a_layout_without_voice_is_refused_by_name() {
    let bare = ChannelLayout::builder().build().unwrap_or_else(|_| {
        ChannelLayout::builder()
            .channel("x", euc_transport::Channel::Unreliable, 0)
            .build()
            .unwrap()
    });
    let refused = VoiceChannels::from_layout(&bare).unwrap_err();
    assert!(refused.to_string().contains("voice_channels"), "{refused}");
}

/// What one speaker to a hundred players costs in packets of the size the default bitrate gives.
/// The README's voice budget, for eight speakers and one with a floor, is nine of these.
#[test]
fn a_hundred_players_hear_one() {
    // 24 kbit/s: 60 bytes each 20 ms.
    let packet = [0x48; 60];
    let mut m = floor_match(100);
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    let mut heard = 0;
    for seq in 0..50 {
        m.step(20, |i, seat| {
            heard += seat.voice.take_frames().len();
            if i == 0 {
                seat.voice.send(&mut seat.endpoint, FLOOR, seq, &packet);
            }
        });
    }
    m.step(20, |_, seat| heard += seat.voice.take_frames().len());
    let counts = m.relay.counts();
    assert_eq!((heard, counts.frames_out), (50 * 99, 50 * 99));
    let each = counts.bytes_out / 99;
    println!(
        "a second of voice: {each} bytes to each of 99, {} in all",
        counts.bytes_out
    );
    assert!(each <= 3_500, "{each}");
}

/// By hand, in release: the relay's own time in a second of one speaker to a hundred.
#[test]
#[ignore = "a measurement"]
#[allow(clippy::disallowed_methods)]
fn relay_time_by_hand() {
    let packet = [0x48; 60];
    let mut m = floor_match(100);
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    let mut spent = Vec::new();
    for seq in 0..250 {
        let seat = &mut m.seats[0];
        seat.voice.send(&mut seat.endpoint, FLOOR, seq, &packet);
        seat.endpoint.flush(m.now).unwrap();
        m.now = m.now.add_millis(20);
        let mut events = euc_transport::TransportEvents::default();
        m.server.poll(m.now, &mut events).unwrap();
        let from = std::time::Instant::now();
        m.relay.receive(&mut m.server, &events, m.now);
        spent.push(from.elapsed());
        m.server.flush(m.now).unwrap();
        m.step(0, |_, _| {});
    }
    spent.sort();
    println!(
        "one packet to 99: median {:?}, p99 {:?}",
        spent[125], spent[247]
    );
}

#[test]
fn nothing_leaves_a_client_that_the_server_would_drop() {
    let mut m = floor_match(3);
    m.relay.add_room(TEAM, RoomKind::Open);
    let (a, b) = (m.seats[0].id, m.seats[1].id);
    m.relay.join(TEAM, a, RoomPart::BOTH).unwrap();
    m.relay.join(TEAM, b, RoomPart::LISTENS).unwrap();
    let sent = |m: &mut Match, room| {
        let mut sent = Vec::new();
        m.step(20, |_, _| {});
        m.step(20, |_, seat| {
            sent.push(seat.voice.send(&mut seat.endpoint, room, 0, &PACKET));
        });
        sent
    };
    // Nobody has the floor; one only listens, and one is not on the team.
    assert_eq!(sent(&mut m, FLOOR), [false; 3]);
    assert_eq!(sent(&mut m, TEAM), [true, false, false]);
    assert_eq!(sent(&mut m, RoomId(9)), [false; 3]);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(1))
        .unwrap();
    assert_eq!(sent(&mut m, FLOOR), [true, false, false]);
    m.relay.end_floor(FLOOR);
    assert_eq!(sent(&mut m, FLOOR), [false; 3]);
    m.relay.set_silenced(a, true);
    assert_eq!(sent(&mut m, TEAM), [false; 3]);
    m.relay.set_silenced(a, false);
    assert_eq!(sent(&mut m, TEAM), [true, false, false]);
    m.relay.remove_room(TEAM);
    assert_eq!(sent(&mut m, TEAM), [false; 3]);
    // Only the two on their way when the floor and the room ended.
    assert_eq!(m.relay.counts().refused, 2);
}

#[test]
fn one_who_leaves_the_room_is_told_what_they_heard_is_over() {
    let mut m = floor_match(3);
    let (a, b) = (m.seats[0].id, m.seats[1].id);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    news(&mut m, 1);
    m.relay.leave(FLOOR, b);
    m.step(20, |_, _| {});
    assert_eq!(m.seats[1].voice.floor(FLOOR), None);
    assert!(matches!(
        news(&mut m, 1)[..],
        [VoiceNews::Ended {
            reason: EndReason::Cut,
            ..
        }]
    ));
    assert!(m.seats[2].voice.floor(FLOOR).is_some());
    // The same number may be an open room later.
    m.relay.add_room(FLOOR, RoomKind::Open);
    for id in [a, b] {
        m.relay.join(FLOOR, id, RoomPart::BOTH).unwrap();
    }
    m.step(20, |_, _| {});
    assert_eq!(all_speak(&mut m, FLOOR, 200)[0][1], 10);
}

#[test]
fn what_a_client_said_before_it_was_added_counts() {
    let mut m = floor_match(3);
    let (a, b) = (m.seats[0].id, m.seats[1].id);
    // A server that has not added anyone yet, such as one that waits for their pawns.
    let channels = VoiceChannels::from_layout(m.server.layout()).unwrap();
    m.relay = VoiceRelay::new(channels, VoiceRelayConfig::default());
    m.relay.add_room(FLOOR, RoomKind::Floor);
    m.seats[1].voice.set_microphone(true);
    m.seats[1].voice.set_muted(speaker(a), true);
    for _ in 0..20 {
        m.step(20, |_, _| {});
    }
    for id in [a, b] {
        m.relay.add_player(id, speaker(id));
        m.relay.join(FLOOR, id, RoomPart::BOTH).unwrap();
    }
    assert_eq!(m.relay.ready(FLOOR), [b]);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    all_speak(&mut m, FLOOR, 200);
    assert_eq!(m.relay.counts().frames_out, 0, "its mutes were lost");
    // Taken out and added again, as another speaker: the microphone is still open, a silence holds.
    m.relay.set_silenced(b, true);
    m.relay.remove_player(b);
    m.relay.add_player(b, SpeakerId(5));
    m.relay.join(FLOOR, b, RoomPart::BOTH).unwrap();
    assert!(m.relay.has_microphone(b));
    assert_eq!(m.relay.ready(FLOOR), []);
    m.relay.set_silenced(b, false);
    assert_eq!(m.relay.ready(FLOOR), [b]);
}

#[test]
fn large_packets_are_held_to_the_bitrate() {
    let mut m = floor_match(2);
    let a = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(60))
        .unwrap();
    m.step(20, |_, _| {});
    for seq in 0..500 {
        m.step(20, |i, seat| {
            if i == 0 {
                seat.voice
                    .send(&mut seat.endpoint, FLOOR, seq, &[0x48; 160]);
            }
        });
    }
    // Ten seconds at 24 kbit/s and a quarter, a second's burst, and nine bytes of header each.
    let counts = m.relay.counts();
    let sound = counts.bytes_out - counts.frames_out * 9;
    assert!((37_000..=41_500).contains(&sound), "{counts:?}");
}

#[test]
fn more_time_does_not_break_what_the_speaker_says() {
    let mut m = floor_match(2);
    let a = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, a, Duration::from_millis(300))
        .unwrap();
    m.step(20, |_, _| {});
    assert_eq!(all_speak(&mut m, FLOOR, 200)[1][0], 10);
    m.relay
        .give_floor(FLOOR, a, Duration::from_secs(10))
        .unwrap();
    assert_eq!(all_speak(&mut m, FLOOR, 400)[1][0], 20);
    let told = news(&mut m, 1);
    assert!(
        !told.iter().any(|n| matches!(n, VoiceNews::Ended { .. })),
        "{told:?}"
    );
    assert_eq!(
        m.relay.floor(FLOOR).unwrap().heard,
        Duration::from_millis(600)
    );
}
