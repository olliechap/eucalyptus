//! A voice from one player's microphone to the others' speakers, over the transport.

#[path = "../../../networking/euc_voice/tests/common/mod.rs"]
mod common;

use std::time::Duration;

use common::{layout, speaker, Match};
use euc_audio::{
    AudioConfig, AudioEngine, EmitterPose, ListenerPose, MicFeed, MicStream, STANDARD_BUSES,
};
use euc_math::{DVec3, WorldPos};
use euc_transport::NetConditioner;
use euc_voice::{RoomId, RoomKind, RoomPart};
use euc_voice_client::{Transmit, VoiceChat, VoiceSettings};

const FLOOR: RoomId = RoomId(0);
const TEAM: RoomId = RoomId(1);
const STEP_MS: u64 = 10;
const BLOCK: usize = 480;

struct Player {
    chat: VoiceChat,
    audio: AudioEngine,
    feed: MicFeed,
    /// The pitch it speaks at, in Hz; silent at 0.
    pitch: f32,
    said: usize,
    /// What its speakers played, left and right.
    heard: Vec<f32>,
}

impl Player {
    fn new(pitch: f32, settings: VoiceSettings) -> Self {
        let mut chat = VoiceChat::new(&layout(), settings).unwrap();
        let (mic, feed) = MicStream::fed(48_000, 1).unwrap();
        chat.use_microphone(mic).unwrap();
        Self {
            chat,
            audio: AudioEngine::new(AudioConfig::default()).unwrap(),
            feed,
            pitch,
            said: 0,
            heard: Vec::new(),
        }
    }

    fn speak(&mut self) {
        let pcm: [f32; BLOCK] = std::array::from_fn(|i| {
            let t = (self.said + i) as f32 / 48_000.0;
            let wobble = 0.7 + 0.3 * (t * 4.0 * std::f32::consts::TAU).sin();
            0.4 * wobble * (t * self.pitch * std::f32::consts::TAU).sin()
        });
        self.said += BLOCK;
        self.feed.push(&pcm);
    }

    /// Loudness of `pitch` in the last `ms` heard, one ear.
    fn level(&self, pitch: f32, ms: usize, ear: usize) -> f32 {
        let n = ms * 48;
        let from = self.heard.len() / 2 - n;
        let (mut re, mut im) = (0.0, 0.0);
        for i in 0..n {
            let angle = i as f32 / 48_000.0 * pitch * std::f32::consts::TAU;
            let s = self.heard[(from + i) * 2 + ear];
            re += s * angle.cos();
            im += s * angle.sin();
        }
        (re * re + im * im).sqrt() * 2.0 / n as f32
    }

    fn loudness(&self, ms: usize) -> f32 {
        let tail = &self.heard[self.heard.len() - ms * 96..];
        (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt()
    }
}

fn run(m: &mut Match, players: &mut [Player], ms: u64) {
    for _ in 0..ms / STEP_MS {
        for p in &mut *players {
            p.speak();
        }
        let now = m.now.add_millis(STEP_MS);
        m.step(STEP_MS, |i, seat| {
            let p = &mut players[i];
            p.chat
                .update(&mut p.audio, &mut seat.endpoint, &seat.events, now)
                .unwrap();
            p.audio.update();
            p.heard.extend(p.audio.mix(BLOCK));
        });
    }
}

fn floor_match(pitches: &[f32], link: Option<NetConditioner>) -> (Match, Vec<Player>) {
    let mut m = Match::new(pitches.len(), link);
    m.relay.add_room(FLOOR, RoomKind::Floor);
    for seat in &m.seats {
        m.relay.join(FLOOR, seat.id, RoomPart::BOTH).unwrap();
    }
    let players = pitches
        .iter()
        .map(|p| Player::new(*p, VoiceSettings::default()))
        .collect();
    (m, players)
}

#[test]
fn one_voice_reaches_everyone_else_and_stops_when_it_is_cut() {
    let (mut m, mut players) = floor_match(&[300.0, 500.0, 0.0], None);
    for p in &mut players {
        p.chat.talk_to(Some(FLOOR));
    }
    run(&mut m, &mut players, 200);
    // Everyone has a microphone open and is told to talk; nobody has the floor.
    assert_eq!(m.relay.ready(FLOOR).len(), 3);
    assert!(players.iter().all(|p| p.loudness(100) == 0.0));
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(10))
        .unwrap();
    run(&mut m, &mut players, 1_000);
    assert!(players[0].chat.is_sending() && !players[1].chat.is_sending());
    for p in &players[1..] {
        let (heard, other) = (p.level(300.0, 400, 0), p.level(500.0, 400, 0));
        assert!(heard > 0.15 && other < heard / 20.0, "{heard} {other}");
        assert_eq!(
            p.chat.speaking().collect::<Vec<_>>(),
            [m.seats[0].speaker()]
        );
    }
    // The speaker does not hear themselves.
    assert_eq!(players[0].loudness(400), 0.0);

    m.relay.end_floor(FLOOR);
    // The message goes out with the server's next frame, and the fade is 15 ms.
    run(&mut m, &mut players, 60);
    assert_eq!(players[1].loudness(20), 0.0);
    assert_eq!(players[1].chat.speaking().count(), 0);

    let id = m.seats[1].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(10))
        .unwrap();
    run(&mut m, &mut players, 600);
    assert!(players[2].level(500.0, 300, 0) > 0.15);
    assert!(players[2].level(300.0, 300, 0) < 0.01);
}

/// How long after a sound is made it is heard, and that a far link with loss stays whole.
#[test]
fn a_voice_is_heard_soon_and_whole_on_a_far_link() {
    for (profile, one_way_ms, most_ms) in [("lan", 1, 130), ("cross_continent", 75, 300)] {
        let link = NetConditioner::profile(profile).unwrap();
        let (mut m, mut players) = floor_match(&[300.0, 0.0], Some(link));
        players[0].chat.talk_to(Some(FLOOR));
        let id = m.seats[0].id;
        m.relay
            .give_floor(FLOOR, id, Duration::from_secs(60))
            .unwrap();
        // The player says nothing at first, so the clock starts with the sound.
        players[0].pitch = 0.0;
        run(&mut m, &mut players, 1_000);
        players[0].pitch = 300.0;
        let from = players[1].heard.len();
        run(&mut m, &mut players, 6_000);
        let first = players[1].heard[from..]
            .iter()
            .position(|s| s.abs() > 0.05)
            .expect("never heard");
        let ms = first as u64 / 96;
        println!(
            "{profile}: heard after {ms} ms, {:?}",
            players[1].chat.stats(speaker(id))
        );
        assert!((one_way_ms..=most_ms).contains(&ms), "{profile}: {ms} ms");
        let tail = &players[1].heard[players[1].heard.len() - 4_000 * 96..];
        let gaps = tail
            .as_chunks::<960>()
            .0
            .iter()
            .filter(|c| c.iter().all(|s| s.abs() < 1e-4))
            .count();
        assert!(gaps <= 8, "{profile}: {gaps} of 400 pieces silent");
    }
}

#[test]
fn a_listener_has_their_own_volume_mute_and_bus() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0, 0.0, 0.0], None);
    players[0].chat.talk_to(Some(FLOOR));
    let who = m.seats[0].speaker();
    players[2].chat.set_volume(who, 0.5);
    let bus = players[3].audio.bus_named(STANDARD_BUSES[6]).unwrap();
    players[3].audio.set_bus_volume_db(bus, -6.0206).unwrap();
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    run(&mut m, &mut players, 1_000);
    let full = players[1].level(300.0, 400, 0);
    for p in &players[2..] {
        let half = p.level(300.0, 400, 0);
        assert!((half / full - 0.5).abs() < 0.02, "{half} of {full}");
    }
    let p = &mut players[1];
    assert!(p.chat.set_muted(&mut p.audio, who, true));
    run(&mut m, &mut players, 60);
    assert_eq!(players[1].loudness(30), 0.0);
    assert!(players[2].loudness(30) > 0.0);
    players[1].chat.set_muted(
        &mut AudioEngine::new(AudioConfig::default()).unwrap(),
        who,
        false,
    );
    run(&mut m, &mut players, 1_200);
    let again = players[1].level(300.0, 400, 0);
    assert!(again > 0.9 * full, "{again} of {full}");
}

#[test]
fn a_placed_voice_comes_from_where_its_speaker_stands() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    players[0].chat.talk_to(Some(FLOOR));
    let who = m.seats[0].speaker();
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let pawn = world.spawn();
    let p = &mut players[1];
    p.audio.set_listener(ListenerPose::default());
    let stands = |x: f64| EmitterPose {
        position: WorldPos(DVec3::new(x, 0.0, 0.0)),
        ..EmitterPose::default()
    };
    p.audio.set_emitter(pawn, stands(8.0));
    p.chat.place(who, Some(pawn));
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    run(&mut m, &mut players, 1_000);
    let (a, b) = (
        players[1].level(300.0, 300, 0),
        players[1].level(300.0, 300, 1),
    );
    assert!(a.max(b) > 3.0 * a.min(b) && a.max(b) > 0.02, "{a} {b}");
    // Out of hearing, and back: the voice goes on from now, not from what was missed.
    players[1].audio.set_emitter(pawn, stands(5_000.0));
    run(&mut m, &mut players, 1_000);
    assert!(players[1].loudness(200) < 1e-3);
    players[1].audio.set_emitter(pawn, stands(8.0));
    run(&mut m, &mut players, 500);
    assert!(players[1].loudness(200) > 0.01);
}

#[test]
fn open_mic_sends_speech_and_not_the_room() {
    let mut m = Match::new(2, None);
    m.relay.add_room(FLOOR, RoomKind::Open);
    for seat in &m.seats {
        m.relay.join(FLOOR, seat.id, RoomPart::BOTH).unwrap();
    }
    let mut settings = VoiceSettings::default();
    settings.transmit = Transmit::OpenMic {
        threshold_db: -30.0,
    };
    let mut players = vec![
        Player::new(300.0, settings),
        Player::new(0.0, VoiceSettings::default()),
    ];
    players[0].chat.talk_to(Some(FLOOR));
    run(&mut m, &mut players, 500);
    assert!(players[0].chat.is_sending());
    assert!(players[0].chat.microphone_db().unwrap() > -20.0);
    assert!(players[1].loudness(200) > 0.05);
    players[0].pitch = 0.0;
    run(&mut m, &mut players, 1_000);
    assert!(!players[0].chat.is_sending());
    assert!(players[1].loudness(200) < 1e-3);
}

#[test]
fn an_unplugged_microphone_closes_and_the_server_learns_of_it() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    run(&mut m, &mut players, 100);
    let id = m.seats[0].id;
    assert!(m.relay.has_microphone(id));
    players[0].feed.lost().set();
    run(&mut m, &mut players, 100);
    assert!(!players[0].chat.has_microphone());
    assert!(!m.relay.has_microphone(id));
}

/// By hand, in release: what encoding and decoding 20 ms of speech takes.
#[test]
#[ignore = "a measurement"]
fn codec_time_by_hand() {
    use euc_audio_codec::{VoiceDecoder, VoiceEncodeSettings, VoiceEncoder, VOICE_FRAME};
    let mut encoder = VoiceEncoder::new(VoiceEncodeSettings::default()).unwrap();
    let mut decoder = VoiceDecoder::new().unwrap();
    let (mut packet, mut out) = (Vec::new(), [0.0; VOICE_FRAME]);
    let (mut enc, mut dec) = (Vec::new(), Vec::new());
    for frame in 0..500 {
        let pcm = std::array::from_fn(|i| {
            let t = (frame * VOICE_FRAME + i) as f32 / 48_000.0;
            (1..9)
                .map(|h| (t * 140.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32)
                .sum::<f32>()
                * 0.2
        });
        let from = std::time::Instant::now();
        encoder.encode(&pcm, &mut packet).unwrap();
        enc.push(from.elapsed());
        if packet.is_empty() {
            continue;
        }
        let from = std::time::Instant::now();
        decoder.decode(&packet, &mut out).unwrap();
        dec.push(from.elapsed());
    }
    enc.sort();
    dec.sort();
    println!("encode: median {:?}, p99 {:?}", enc[250], enc[495]);
    println!(
        "decode: median {:?}, p99 {:?}",
        dec[dec.len() / 2],
        dec[dec.len() * 99 / 100]
    );
}

#[test]
fn a_new_room_hears_nothing_of_what_was_said_in_the_last() {
    use euc_audio_codec::{VoiceDecoder, VOICE_FRAME};
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    let id = m.seats[0].id;
    m.relay.add_room(TEAM, RoomKind::Open);
    m.relay.join(TEAM, id, RoomPart::BOTH).unwrap();
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    // How loud the copy a packet carries of the one before it is.
    let copy = |packet: &[u8]| {
        let mut pcm = [0.0; VOICE_FRAME];
        let mut decoder = VoiceDecoder::new().unwrap();
        decoder.recover(packet, &mut pcm).unwrap();
        pcm.iter().fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    // Not every packet carries one, so change rooms at many moments.
    let (mut first, mut later) = (0.0_f32, 0.0_f32);
    for turn in 0..12 {
        players[0].chat.talk_to(Some(TEAM));
        run(&mut m, &mut players, 200 + turn * 20);
        m.seats[1].voice.take_frames();
        players[0].chat.talk_to(Some(FLOOR));
        run(&mut m, &mut players, 200);
        let frames = m.seats[1].voice.take_frames();
        first = first.max(copy(&frames[0].packet));
        for frame in &frames[1..] {
            later = later.max(copy(&frame.packet));
        }
    }
    assert!(later > 0.05, "no packet carries a copy: {later}");
    assert!(first < 0.001, "{first}");
}

#[test]
fn mutes_and_volumes_end_with_the_connection() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    let a = m.seats[0].speaker();
    run(&mut m, &mut players, 100);
    let Player { chat, audio, .. } = &mut players[1];
    assert!(chat.set_muted(audio, a, true));
    run(&mut m, &mut players, 100);
    assert!(players[1].chat.is_muted(a));
    let id = m.seats[1].id;
    m.server
        .disconnect(id, euc_transport::DisconnectReason::Kicked);
    run(&mut m, &mut players, 200);
    assert!(!players[1].chat.is_muted(a));
}

#[test]
fn the_server_can_tell_a_silent_microphone_from_a_speaker() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    for (seat, speaks) in [(0, true), (1, false)] {
        let id = m.seats[seat].id;
        m.relay
            .give_floor(FLOOR, id, Duration::from_secs(10))
            .unwrap();
        players[seat].chat.talk_to(Some(FLOOR));
        run(&mut m, &mut players, 2_000);
        let heard = m.relay.floor(FLOOR).unwrap().heard;
        assert_eq!(heard > Duration::from_millis(500), speaks, "{heard:?}");
    }
}

#[test]
fn settings_change_while_the_microphone_is_open() {
    let (mut m, mut players) = floor_match(&[300.0, 0.0], None);
    let id = m.seats[0].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(60))
        .unwrap();
    players[0].chat.talk_to(Some(FLOOR));
    let mut loud_only = VoiceSettings::default();
    loud_only.transmit = Transmit::OpenMic { threshold_db: 0.0 };
    players[0].chat.set_settings(loud_only).unwrap();
    run(&mut m, &mut players, 300);
    assert!(!players[0].chat.is_sending());
    let mut finer = VoiceSettings::default();
    finer.bits_per_s = 32_000;
    players[0].chat.set_settings(finer).unwrap();
    run(&mut m, &mut players, 300);
    assert!(players[0].chat.is_sending());
    assert!(players[0].chat.floor(FLOOR).is_some_and(|f| f.mine));
    assert!(players[1].level(300.0, 100, 0) > 0.15);
}

#[test]
fn the_one_with_the_floor_is_heard_when_every_place_is_taken() {
    let mut pitches = [500.0; 18];
    pitches[0] = 0.0;
    pitches[17] = 300.0;
    let (mut m, mut players) = floor_match(&pitches, None);
    m.relay.add_room(TEAM, RoomKind::Open);
    for seat in &m.seats[..17] {
        m.relay.join(TEAM, seat.id, RoomPart::BOTH).unwrap();
    }
    // The server lets eight be heard at once; each keeps a place for a while after.
    for group in [1..9, 9..17] {
        for (i, p) in players.iter_mut().enumerate() {
            p.chat.talk_to(group.contains(&i).then_some(TEAM));
        }
        run(&mut m, &mut players, 1_300);
    }
    let heard = (1..17).filter(|i| players[0].chat.stats(m.seats[*i].speaker()).is_some());
    assert_eq!(heard.count(), 16);
    let id = m.seats[17].id;
    m.relay
        .give_floor(FLOOR, id, Duration::from_secs(10))
        .unwrap();
    players[17].chat.talk_to(Some(FLOOR));
    run(&mut m, &mut players, 500);
    let heard = players[0].level(300.0, 200, 0);
    assert!(heard > 0.05, "{heard}");
}
