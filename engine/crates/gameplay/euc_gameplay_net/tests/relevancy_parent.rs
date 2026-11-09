//! REPL-26 in a networked session: a carried weapon is hidden with its carrier. A policy hides
//! every pawn from every other client; over ten seconds of firing and swapping, no client ever
//! holds another's weapon, while each holds its own. A weapon dropped in the world near a
//! client is judged by its own place and reaches that client while its former carrier stays
//! hidden.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{CombatPlugin, TagRegistry, TagTable};
use euc_gameplay_net::{make_networked_weapon, NetWeaponBinding, NetWeaponOf};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_physics::WorldTransform;
use euc_replication::{
    ClientView, NetClass, NetId, NetRelevancyParent, RelevancyCandidate, RelevancyPolicy,
    RelevancyVerdict, RelevancyVerdicts, ReplicationCommandsExt, ReplicationRegistry,
};

const AUTO: &str = r#"(
    name: "parent_auto",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 30,
    reload_secs: 0.5,
)"#;

const SINGLE: &str = r#"(
    name: "parent_single",
    fire_mode: Single,
    rpm: 300.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 4,
    reload_secs: 0.4,
)"#;

fn arsenal(world: &mut World) -> Vec<euc_gameplay_weapons::WeaponId> {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    [AUTO, SINGLE]
        .iter()
        .map(|text| {
            world
                .resource_mut::<WeaponLibrary>()
                .unwrap()
                .add(WeaponDef::from_ron(text).unwrap(), &tags)
                .unwrap()
        })
        .collect()
}

/// Drops every pawn for every client but its owner, who holds it through the owned path.
struct HidePawns(NetClass);

impl RelevancyPolicy for HidePawns {
    type ClientState = ();

    fn name(&self) -> &'static str {
        "test.hide_pawns"
    }

    fn filter(
        &self,
        _: &ClientView<'_>,
        _: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        _: &mut (),
    ) {
        for (i, c) in candidates.iter().enumerate() {
            if c.class == self.0 {
                out.set(i, RelevancyVerdict::Drop);
            }
        }
    }
}

fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let ids = arsenal(world);
    let class = reg.class("weapon").unwrap();
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    for (p, &pawn) in pawns.iter().enumerate() {
        for (slot, id) in ids.iter().enumerate() {
            let weapon = world.spawn();
            world
                .insert(
                    weapon,
                    Weapon::new(*id, pawn, &library).with_seed(0x26_0000 + (p * 8 + slot) as u64),
                )
                .unwrap();
            if slot == 0 {
                world.insert(pawn, ActiveWeapon(weapon)).unwrap();
            }
            make_networked_weapon(world, weapon, pawn, slot as u8, class).unwrap();
        }
    }
    world.add_relevancy_policy(HidePawns(reg.class("pawn").unwrap()));
}

fn client(world: &mut World) {
    arsenal(world);
}

/// Fires, swaps and fires again, in a 120-tick loop.
fn script(t: u64) -> &'static [&'static str] {
    match t % 120 {
        0..40 => &["fire"],
        50..54 => &["slot_1"],
        60..62 | 80..82 => &["fire"],
        100..104 => &["slot_0"],
        _ => &[],
    }
}

/// The NetEntity each client's pawn has on the server.
fn pawn_nets(scene: &Scene) -> Vec<u32> {
    let w = scene.server_world.lock().unwrap();
    scene
        .pawns
        .iter()
        .map(|&p| w.get::<NetId>(p).unwrap().0.to_bits())
        .collect()
}

/// The carrier of every weapon client `i` holds, by the server's NetEntity bits.
fn carriers_held(scene: &Scene, i: usize) -> Vec<u32> {
    let mut w = scene.clients[i].world.lock().unwrap();
    let mut v: Vec<u32> = w
        .query::<&NetWeaponBinding>()
        .iter(&w)
        .map(|b| b.pawn.to_bits())
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn a_hidden_pawns_weapons_never_reach_another_client() {
    let mut scene = Scene::with(
        2,
        CLEAN,
        false,
        Setup {
            script,
            server,
            client,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let nets = pawn_nets(&scene);
    for frame in 0..600 {
        scene.frame();
        for (i, &own) in nets.iter().enumerate() {
            let held = carriers_held(&scene, i);
            assert!(
                held.iter().all(|&c| c == own),
                "frame {frame}: client {i} holds a weapon of {held:?} (its pawn is {own})"
            );
        }
    }
    for (i, &own) in nets.iter().enumerate() {
        assert_eq!(
            carriers_held(&scene, i),
            vec![own, own],
            "client {i}'s own weapons"
        );
    }

    // The world takes pawn 1's second weapon and leaves it at pawn 0's feet.
    let dropped = {
        let mut w = scene.server_world.lock().unwrap();
        let feet = w.get::<WorldTransform>(scene.pawns[0]).copied().unwrap();
        let weapon = w
            .query::<(Entity, &Weapon)>()
            .iter(&w)
            .filter(|(_, wp)| wp.owner == scene.pawns[1])
            .map(|(e, _)| e)
            .find(|&e| w.get::<ActiveWeapon>(scene.pawns[1]) != Some(&ActiveWeapon(e)))
            .unwrap();
        // Lying in the world: no pawn binds it, it has its own place and itself for an owner.
        w.remove::<NetWeaponOf>(weapon).unwrap();
        w.remove::<NetWeaponBinding>(weapon).unwrap();
        let mut wp = *w.get::<Weapon>(weapon).unwrap();
        wp.owner = weapon;
        w.insert(weapon, wp).unwrap();
        w.insert(weapon, feet).unwrap();
        weapon
    };
    scene.frames(30);
    assert!(
        scene
            .server_world
            .lock()
            .unwrap()
            .get::<NetRelevancyParent>(dropped)
            .is_none(),
        "the parent went with the carrier"
    );
    let net = scene
        .server_world
        .lock()
        .unwrap()
        .get::<NetId>(dropped)
        .unwrap()
        .0;
    let holds = |scene: &Scene| {
        let mut w = scene.clients[0].world.lock().unwrap();
        w.query::<&NetId>().iter(&w).any(|id| id.0 == net)
    };
    assert!(holds(&scene), "client 0 holds the dropped weapon");
    // Its former carrier stays hidden, and client 0 runs on with the carrier unknown.
    scene.frames(60);
    let mut w = scene.clients[0].world.lock().unwrap();
    let pawns = w.query::<&euc_gameplay_net::NetPawn>().iter(&w).count();
    assert_eq!(pawns, 1, "client 0 holds only its own pawn");
    drop(w);

    // C2: a weapon that reaches a client before its carrier (forced here, as a blocked `Spawn`
    // could order it) is held with its carrier unknown, and the client runs on.
    {
        let mut w = scene.server_world.lock().unwrap();
        let active = w.get::<ActiveWeapon>(scene.pawns[1]).unwrap().0;
        let conn = w.get::<euc_replication::Owner>(scene.pawns[0]).unwrap().0;
        w.force_relevant(active, conn, u64::MAX);
    }
    scene.frames(120);
    let held = carriers_held(&scene, 0);
    assert!(held.contains(&nets[1]), "{held:?}");
    let mut w = scene.clients[0].world.lock().unwrap();
    assert_eq!(w.query::<&euc_gameplay_net::NetPawn>().iter(&w).count(), 1);
}
