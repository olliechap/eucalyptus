//! The slice, played by the bot on a real data pack. The pack is not in the repository, so
//! these tests run only when `POKERED_DATA` names one, and pass with a note otherwise.

use std::collections::BTreeSet;
use std::path::PathBuf;

use euc_asset_pipeline::{Content, ContentSource};
use euc_audio::{render_song, AudioConfig, AudioEngine, ChipPlayer, ChipSong};
use euc_gameplay::grid::Dir4;
use pokered::bot::{self, Bot};
use pokered::data::GameData;
use pokered::input::{Held, Pad};
use pokered::pack::{paths, MusicIndex};
use pokered::session::Session;
use pokered::sound::{Sound, SoundCue};

fn pack() -> Option<GameData> {
    let Some(dir) = std::env::var_os("POKERED_DATA").map(PathBuf::from) else {
        eprintln!("POKERED_DATA is not set; skipping (the data pack is not in the repository)");
        return None;
    };
    let content = Content::open(ContentSource::Folder(dir)).expect("pack folder");
    Some(GameData::load(content).expect("pack"))
}

#[test]
fn every_text_flag_and_person_the_scripts_name_is_in_the_pack() {
    let Some(data) = pack() else { return };
    let scripts = pokered::script::Scripts::builtin().unwrap();
    let mut missing = Vec::new();
    for (map, kind, name) in scripts.references() {
        let ok = match kind {
            "text" => data.texts.contains_key(&name),
            "flag" => !name.starts_with("EVENT_") || data.story.events.contains(&name),
            "object" => data
                .map(&map)
                .is_ok_and(|m| m.data.objects.iter().any(|o| o.name == name)),
            "object-on" => {
                let (m, o) = name.split_once('/').unwrap();
                data.map(m)
                    .is_ok_and(|m| m.data.objects.iter().any(|x| x.name == o))
            }
            "map" => data.map(&name).is_ok(),
            "item" => data.items.names.contains_key(&name),
            "species" => data.species(&name).is_some(),
            "class" => data.trainer_class(&name).is_some(),
            _ => false,
        };
        if !ok {
            missing.push(format!("{map}: {kind} {name}"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    // Every script file is for a map the pack has.
    for map in scripts.maps.keys() {
        assert!(data.map(map).is_ok(), "{map}");
    }
}

#[test]
fn the_player_walks_onto_the_door_mat_and_out_of_the_house() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    s.new_game().unwrap();
    let w = s.world.as_mut().unwrap();
    let data = &s.data;
    w.enter(data, "RedsHouse1F", (4, 7), Dir4::Right).unwrap();
    let mut pad = Pad::idle();
    let mut trace = Vec::new();
    for _ in 0..60 {
        pad = Pad::next(&pad, Held::toward(Dir4::Left));
        s.tick(&pad).unwrap();
        let w = s.world.as_ref().unwrap();
        trace.push(format!(
            "{} {:?} {:?}",
            w.map_name(),
            w.player.cell,
            w.player.facing
        ));
    }
    let w = s.world.as_ref().unwrap();
    assert!(
        w.player.cell.0 <= 3 || w.map_name() == "PalletTown",
        "{}",
        trace.join("\n")
    );
}

#[test]
fn the_bot_walks_to_the_door_mat() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    s.new_game().unwrap();
    let mut b = Bot::new(vec![
        bot::Goal::WalkTo {
            map: "RedsHouse2F",
            cell: (7, 1),
        },
        bot::Goal::Wait(20),
        bot::Goal::WalkTo {
            map: "RedsHouse1F",
            cell: (3, 7),
        },
        bot::Goal::Step(Dir4::Down),
        bot::Goal::Wait(40),
        bot::Goal::Provoke((10, 1)),
    ]);
    let mut pad = Pad::idle();
    let mut trace: Vec<String> = Vec::new();
    for _ in 0..9000 {
        if b.done() {
            return;
        }
        let held = match b.held(&s) {
            Ok(h) => h,
            Err(e) => {
                let keep: Vec<String> = trace
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| t.contains("PalletTown") && *i < 100000)
                    .map(|(_, t)| t.clone())
                    .collect();
                panic!("{e}\n{}", keep.join("\n"))
            }
        };
        pad = Pad::next(&pad, held);
        s.tick(&pad).unwrap();
        let w = s.world.as_ref().unwrap();
        trace.push(format!(
            "{} {:?} {:?} held {:?} goal {:?} moving {} idle {}",
            w.map_name(),
            w.player.cell,
            w.player.facing,
            held.dir(),
            b.goal(),
            w.player.is_moving(),
            w.player.is_idle()
        ));
    }
    let n = trace.len();
    panic!("{}", trace[n.saturating_sub(40)..].join("\n"));
}

#[test]
fn the_bot_plays_from_the_title_to_the_boulder_badge() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    let mut b = Bot::new(bot::story_plan()).watching(bot::story_watchers());
    let mut maps = Vec::new();
    let ticks = bot::run(&mut s, &mut b, bot::STORY_TICKS, |mark, s| {
        maps.push((
            mark.to_string(),
            s.world.as_ref().map(|w| w.map_name().to_string()),
        ));
        Ok(())
    })
    .unwrap_or_else(|e| {
        panic!(
            "{e}\nmarks so far: {maps:?}\n{} battles, {} steps, party {:?}, badges {:?}, beaten {:?}",
            s.battles,
            s.steps,
            s.party
                .iter()
                .map(|m| (m.species.clone(), m.level, m.hp))
                .collect::<Vec<_>>(),
            s.badges,
            s.defeated
        )
    });
    eprintln!(
        "the badge in {ticks} ticks ({} min of play), {} battles, party {:?}",
        ticks / 3600,
        s.battles,
        s.party
            .iter()
            .map(|m| (m.species.clone(), m.level))
            .collect::<Vec<_>>()
    );
    let at = |m: &str| {
        maps.iter()
            .find(|(k, _)| k == m)
            .and_then(|(_, v)| v.clone())
    };
    assert_eq!(s.player_name, "RED");
    assert_eq!(s.rival_name, "BLUE");
    assert_eq!(at("pallet").as_deref(), Some("PalletTown"));
    assert_eq!(at("oak-walks").as_deref(), Some("PalletTown"));
    assert_eq!(at("lab").as_deref(), Some("OaksLab"));
    assert_eq!(at("parcel").as_deref(), Some("ViridianMart"));
    assert_eq!(at("pokedex").as_deref(), Some("OaksLab"));
    assert_eq!(at("pewter-gym").as_deref(), Some("PewterGym"));
    for flag in [
        "EVENT_FOLLOWED_OAK_INTO_LAB",
        "EVENT_GOT_STARTER",
        "EVENT_BATTLED_RIVAL_IN_OAKS_LAB",
        "EVENT_GOT_POTION_SAMPLE",
        "EVENT_GOT_OAKS_PARCEL",
        "EVENT_GOT_POKEDEX",
        "EVENT_BEAT_BROCK",
        "EVENT_GOT_TM34",
        "STARTER_BULBASAUR",
        "RIVAL_STARTER_CHARMANDER",
    ] {
        assert!(s.flags.contains(flag), "{flag}: {:?}", s.flags);
    }
    assert!(s.badges.contains(&"BOULDERBADGE".to_string()));
    assert!(s.bag.iter().any(|(i, _)| i == "TM_BIDE"));
    assert!(!s.bag.iter().any(|(i, _)| i == "OAKS_PARCEL"));
    // The forest's trainer and the gym's were fought where they stand.
    assert!(
        s.flags.contains("EVENT_BEAT_VIRIDIAN_FOREST_TRAINER_0"),
        "{:?}",
        s.flags
    );
    assert!(s.flags.contains("EVENT_BEAT_PEWTER_GYM_TRAINER_0"));
    // A blackout now returns to Pewter, where the bot last healed.
    assert_eq!(s.blackout, "PewterCity");
    // The world after the badge is saved and continued whole.
    let save = s.save_data().unwrap();
    let text = serde_json::to_string(&save).unwrap();
    let back: pokered::session::SaveData = serde_json::from_str(&text).unwrap();
    assert_eq!(back, save);
    let Some(data) = pack() else { return };
    let mut t = Session::new(data, None, 7);
    t.load(back).unwrap();
    assert_eq!(t.save_data().unwrap(), save);
    for mark in [
        "naming",
        "options",
        "oak-walks",
        "rival-battle",
        "parcel",
        "pokedex",
        "mart",
        "forest-trainer",
        "pc",
        "pewter-gym",
        "brock",
        "badge",
        "trainer-card",
        "classic",
        "widescreen",
    ] {
        assert!(maps.iter().any(|(m, _)| m == mark), "{mark}: {maps:?}");
    }
}
/// Plays until the player can walk again, pressing A through everything.
fn play_until_walking(s: &mut Session, max: u32) {
    let mut pad = Pad::idle();
    for t in 0..max {
        if t > 10 && s.walking() {
            return;
        }
        let held = if t % 2 == 0 {
            Held::a()
        } else {
            Held::default()
        };
        pad = Pad::next(&pad, held);
        s.tick(&pad).unwrap();
    }
    panic!(
        "never got back to walking ({}, text {:?}, asking {})",
        s.scene_name(),
        s.text_rows(),
        s.asking()
    );
}

#[test]
fn talking_to_a_trainer_starts_a_battle_once() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 11);
    s.new_game().unwrap();
    let sp = s.data.species("CHARMANDER").unwrap().clone();
    let mut rng = euc_math::Rng::stream(1, euc_math::StreamId(9));
    let mut lead = pokered::mon::Mon::new(&s.data, &sp, 25, &mut rng);
    // The bot presses A on the first move: make it a strong one.
    lead.moves.retain(|m| m.id == "EMBER");
    s.add_to_party(lead);
    s.money = 1000;
    let w = s.world.as_mut().unwrap();
    w.enter(&s.data, "Route3", (14, 5), Dir4::Up).unwrap();
    let mut pad = Pad::idle();
    for t in 0..600 {
        if s.in_battle() {
            break;
        }
        let held = if t % 2 == 0 {
            Held::a()
        } else {
            Held::default()
        };
        pad = Pad::next(&pad, held);
        s.tick(&pad).unwrap();
    }
    assert!(s.in_battle(), "talking to the youngster starts a battle");
    play_until_walking(&mut s, 60 * 60 * 10);
    assert!(
        s.is_defeated("Route3", 2),
        "money {} party {:?} map {:?} defeated {:?}",
        s.money,
        s.party
            .iter()
            .map(|m| (m.species.clone(), m.level, m.hp))
            .collect::<Vec<_>>(),
        s.world.as_ref().map(|w| w.map_name().to_string()),
        s.defeated
    );
    assert!(s.flags.contains("EVENT_BEAT_ROUTE_3_TRAINER_1"));
    // 1500 times the last creature's level (11), over 100.
    assert_eq!(s.money, 1000 + 165);
    assert!(s.dex.seen.contains("EKANS"));
    // Talking again: what they say after, and no battle.
    let w = s.world.as_mut().unwrap();
    w.enter(&s.data, "Route3", (14, 5), Dir4::Up).unwrap();
    let battles = s.battles;
    play_until_walking(&mut s, 600);
    let mut pad = Pad::idle();
    for t in 0..300 {
        let held = if t % 2 == 0 {
            Held::a()
        } else {
            Held::default()
        };
        pad = Pad::next(&pad, held);
        s.tick(&pad).unwrap();
    }
    assert_eq!(s.battles, battles);
}

#[test]
fn every_move_effect_in_the_pack_is_handled() {
    let Some(data) = pack() else { return };
    for m in &data.moves {
        assert_ne!(
            pokered::moves::Effect::from_id(&m.effect),
            pokered::moves::Effect::Unknown,
            "{} has effect {}",
            m.id,
            m.effect
        );
    }
}

#[test]
fn random_fights_with_every_move_run_without_panics() {
    use pokered::fight::{Choice, Fight, ENEMY, PLAYER};
    let Some(data) = pack() else { return };
    let mut rng = euc_math::Rng::stream(5, euc_math::StreamId(5));
    let pick = |rng: &mut euc_math::Rng, n: usize| rng.range_u32(0..n as u32) as usize;
    for round in 0..400 {
        let mut mons = Vec::new();
        for _ in 0..2 {
            let sp = data.species[pick(&mut rng, data.species.len())].clone();
            let level = 1 + rng.range_u32(0..100);
            let mut m = pokered::mon::Mon::new(&data, &sp, level, &mut rng);
            m.moves = (0..4)
                .map(|_| {
                    let mv = &data.moves[pick(&mut rng, data.moves.len())];
                    pokered::mon::KnownMove {
                        id: mv.id.clone(),
                        pp: mv.pp,
                    }
                })
                .collect();
            mons.push(m);
        }
        let (mut a, mut b) = (mons[0].clone(), mons[1].clone());
        let mut f = Fight::new(
            euc_math::Rng::stream(round, euc_math::StreamId(6)),
            round % 2 == 0,
        );
        f.send_out(PLAYER, &a);
        f.send_out(ENEMY, &b);
        for _ in 0..60 {
            for side in [PLAYER, ENEMY] {
                let choice = if f.vol[side].locked_in() || f.vol[side].bide.is_some() {
                    Choice::Continue
                } else if f.must_struggle(side) {
                    Choice::Struggle
                } else {
                    let n = f.vol[side].moves.len();
                    Choice::Slot(pick(&mut rng, n))
                };
                f.vol[side].selected = None;
                f.use_move(&data, &mut [&mut a, &mut b], side, choice);
                f.residual(&data, &mut [&mut a, &mut b], side);
            }
            f.end_turn();
            f.out.clear();
            if a.fainted() || b.fainted() || f.escaped {
                break;
            }
        }
        assert!(a.hp <= a.max_hp(&data) && b.hp <= b.max_hp(&data));
    }
}

#[test]
fn every_trainer_party_in_the_pack_builds() {
    let Some(data) = pack() else { return };
    let mut n = 0;
    for class in &data.trainers.classes {
        for i in 1..=class.parties.len() {
            let party = pokered::trainer::party(&data, class, i)
                .unwrap_or_else(|| panic!("{} party {i}", class.id));
            assert!(!party.is_empty() && party.len() <= 6, "{} {i}", class.id);
            n += 1;
        }
    }
    assert!(n > 300, "{n} parties");
    // Every map trainer names a class and party that exist.
    for name in data.map_names().values() {
        let map = data.map(name).unwrap();
        for o in &map.data.objects {
            if let (Some(c), Some(p)) = (o.extra.first(), o.extra.get(1)) {
                if c.starts_with("OPP_") {
                    let class = data.trainer_class(c).unwrap_or_else(|| panic!("{c}"));
                    let p: usize = p.parse().unwrap();
                    assert!(p >= 1 && p <= class.parties.len(), "{name} {c} {p}");
                }
            }
        }
    }
    assert!(data.dex_entry("MEW").is_some());
}

#[test]
fn the_sound_follows_the_slice() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    let mut engine = AudioEngine::new(AudioConfig::default()).unwrap();
    let mut sound = Sound::new(&s, &mut engine).expect("the pack has sound");
    let mut b = Bot::new(bot::opening_plan());
    let mut pad = Pad::idle();
    let mut heard = BTreeSet::new();
    let mut songs: Vec<String> = Vec::new();
    for _ in 0..60 * 60 * 20 {
        if b.done() {
            break;
        }
        if let Some(bot::Goal::Setup(f)) = b.goal().cloned() {
            f(&mut s).unwrap();
            b.next_goal();
            continue;
        }
        pad = Pad::next(&pad, b.held(&s).unwrap());
        s.tick(&pad).unwrap();
        for cue in s.take_sounds() {
            heard.insert(match &cue {
                SoundCue::Sfx(n) | SoundCue::Ui(n) | SoundCue::Jingle(n) | SoundCue::Music(n) => {
                    n.to_string()
                }
                SoundCue::Cry(_) => "cry".to_string(),
            });
            sound.cue(&s, &mut engine, cue);
        }
        sound.update(&mut s, &mut engine);
        if let Some(song) = sound.playing() {
            if songs.last().map(String::as_str) != Some(song) {
                songs.push(song.to_string());
            }
        }
    }
    assert!(b.done(), "{songs:?}");
    assert!(sound.failed().is_empty(), "{:?}", sound.failed());
    // Home, the town and the lab each have their song; the battle has its own.
    for song in ["pallet_town", "oaks_lab", "routes1", "wild_battle"] {
        assert!(songs.iter().any(|s| s == song), "{song}: {songs:?}");
    }
    for cue in ["press_ab", "go_outside", "cry", "get_key_item"] {
        assert!(heard.contains(cue), "{cue}: {heard:?}");
    }
}

#[test]
fn pallet_towns_song_renders_with_its_loop() {
    let Some(data) = pack() else { return };
    let text = data.content.text(&paths::music("pallet_town")).unwrap();
    let song = ChipSong::from_ron(&text).unwrap();
    let r = render_song(&song, 48_000).unwrap();
    let start = r.loop_start.expect("the town's song loops");
    // The loop body is 64 bars of eighths at tempo 160: about 32 seconds, after no intro.
    let body = (r.frames() - start) as f32 / 48_000.0;
    assert!(body > 20.0 && body < 60.0, "{body} s");
    let rms = (r.samples.iter().map(|s| s * s).sum::<f32>() / r.samples.len() as f32).sqrt();
    assert!(rms > 0.02, "{rms}");
    // Writes it for a listen: <temp>/pokered_pallet_town.wav.
    let path = std::env::temp_dir().join("pokered_pallet_town.wav");
    std::fs::write(&path, wav(&r.samples, 48_000)).unwrap();
    eprintln!(
        "wrote {} ({:.1} s, loop at {:.2} s)",
        path.display(),
        r.seconds(),
        start as f32 / 48_000.0
    );
}

#[test]
fn every_sound_in_the_pack_reads_and_its_loop_is_found() {
    let Some(data) = pack() else { return };
    let index: MusicIndex = pokered::data::ron(&data.content, paths::MUSIC_INDEX).unwrap();
    let mut report = Vec::new();
    for name in &index.songs {
        let song = ChipSong::from_ron(&data.content.text(&paths::music(name)).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let found = ChipPlayer::find_loop(&song);
        if let Some((intro, period)) = found {
            let s = (intro + period) as f32 / 59.73;
            assert!(s < 300.0, "{name}: {s} s");
        }
        report.push(format!("{name}: {found:?}"));
    }
    let short: Vec<&String> = index.sfx.iter().chain(&index.cries).collect();
    for name in short {
        let path = if index.sfx.contains(name) {
            paths::sfx(name)
        } else {
            paths::cry(name)
        };
        let song = ChipSong::from_ron(&data.content.text(&path).unwrap())
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        let r = render_song(&song, 22_050).unwrap();
        assert!(r.seconds() < 20.0, "{path}: {} s", r.seconds());
    }
    eprintln!("{}", report.join("\n"));
    // The towns and routes loop; the healing jingle ends.
    assert!(index.maps.len() > 200);
    let jingle = ChipSong::from_ron(&data.content.text(&paths::music("pkmn_healed")).unwrap());
    assert_eq!(ChipPlayer::find_loop(&jingle.unwrap()), None);
}

/// 16-bit stereo WAV bytes.
fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[test]
fn the_voxel_view_builds_the_town_and_changes_nothing_in_the_session() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    s.new_game().unwrap();
    let w = s.world.as_mut().unwrap();
    let data = &s.data;
    w.enter(data, "PalletTown", (5, 6), Dir4::Down).unwrap();
    let mut desc = euc_client::ClientDesc::new("Pokered", "pokered").two_d_with_world();
    desc.width = 320;
    desc.height = 288;
    let mut client = euc_client::Client::headless(desc).unwrap();
    let mut textures =
        pokered::gfx::Textures::new(client.features.canvas().unwrap().clone()).unwrap();
    let mut view = pokered::voxel::VoxelView::new();
    let before = s.save_data();
    view.draw(&mut client, &mut s, &mut textures, None, None)
        .unwrap();
    let built = view.last_build.clone().expect("Pallet Town was built");
    assert_eq!(built.map, "PalletTown");
    // Red's house, Blue's house and the lab, as boxes.
    assert_eq!(built.buildings, 3, "{built:?}");
    assert!(built.vertices < 200_000, "{built:?}");
    // Drawn again, it is not built again.
    view.draw(&mut client, &mut s, &mut textures, Some(1.0 / 60.0), None)
        .unwrap();
    assert_eq!(view.builds, 1);
    view.hide(&mut client);
    assert_eq!(s.save_data(), before);
}

#[test]
fn a_save_round_trips() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    s.new_game().unwrap();
    let save = s.save_data().unwrap();
    let text = serde_json::to_string(&save).unwrap();
    let back: pokered::session::SaveData = serde_json::from_str(&text).unwrap();
    assert_eq!(back, save);
    let Some(data) = pack() else { return };
    let mut t = Session::new(data, Some(back), 7);
    t.load(save.clone()).unwrap();
    assert_eq!(t.save_data().unwrap(), save);
}
