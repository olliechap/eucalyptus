//! The slice, played by the bot on a real data pack. The pack is not in the repository, so
//! these tests run only when `POKERED_DATA` names one, and pass with a note otherwise.

use std::path::PathBuf;

use euc_asset_pipeline::{Content, ContentSource};
use euc_gameplay::grid::Dir4;
use pokered::bot::{self, Bot};
use pokered::data::GameData;
use pokered::input::{Held, Pad};
use pokered::session::Session;

fn pack() -> Option<GameData> {
    let Some(dir) = std::env::var_os("POKERED_DATA").map(PathBuf::from) else {
        eprintln!("POKERED_DATA is not set; skipping (the data pack is not in the repository)");
        return None;
    };
    let content = Content::open(ContentSource::Folder(dir)).expect("pack folder");
    Some(GameData::load(content).expect("pack"))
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
        bot::Goal::WalkToTopRow,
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
fn the_bot_plays_from_bed_to_a_wild_battle_on_route_1() {
    let Some(data) = pack() else { return };
    let mut s = Session::new(data, None, 7);
    s.new_game().unwrap();
    let mut b = Bot::new(bot::slice_plan());
    let mut maps = Vec::new();
    bot::run(&mut s, &mut b, 60 * 60 * 20, |mark, s| {
        maps.push((
            mark.to_string(),
            s.world.as_ref().map(|w| w.map_name().to_string()),
        ));
        Ok(())
    })
    .unwrap_or_else(|e| panic!("{e}\nmarks so far: {maps:?}"));
    assert!(s.flags.contains("got_starter"), "{maps:?}");
    assert_eq!(s.party.len().min(1), 1);
    assert!(s.battles >= 1, "{maps:?}");
    let at = |m: &str| {
        maps.iter()
            .find(|(k, _)| k == m)
            .and_then(|(_, v)| v.clone())
    };
    assert_eq!(at("pallet").as_deref(), Some("PalletTown"));
    assert_eq!(at("lab").as_deref(), Some("OaksLab"));
    assert_eq!(at("route1").as_deref(), Some("Route1"));
    // The battle ended and the player is back on the route (or home, after losing).
    assert!(!s.in_battle());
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
