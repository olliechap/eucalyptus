//! Goldens for `LocKey`'s hash (REFL-06). Saves and cooked string tables store these numbers:
//! if one of these fails, the hash changed and every saved key with it. That needs a
//! key-format version and a migration, never an edit to these values.

use euc_reflect::{LocKey, LocKeySet};

/// Reference vectors of 64-bit FNV-1a from the algorithm's published test suite.
#[test]
fn fnv_reference_vectors() {
    assert_eq!(LocKey::from_id("").0, 0xcbf2_9ce4_8422_2325); // loc-ids: ignore
    assert_eq!(LocKey::from_id("a").0, 0xaf63_dc4c_8601_ec8c);
    assert_eq!(LocKey::from_id("foobar").0, 0x8594_4171_f739_67e8);
}

/// Ids the engine names, with the keys `main` gave them before REFL-06 wrote the contract down.
const ENGINE_IDS: [(&str, u64); 15] = [
    ("game.photosensitivity", 0xedf1_489d_49d0_34ac),
    ("hud.ammo", 0xd9c0_bb87_bd16_a556),
    ("menu.play", 0x6c94_a511_15cb_87e6),
    ("menu.quit", 0x09be_c317_b770_dccb),
    ("menu.title", 0xe274_00ed_3192_ad1a),
    ("mode.competitive.locked", 0x274f_68f9_4422_b441),
    ("prompt.use", 0x556a_f442_4143_0b86),
    ("settings.bind.conflict", 0xaf79_83e0_0263_3957),
    ("settings.confirm", 0xf588_4e41_d15a_be5a),
    ("settings.recommended", 0xf1bc_0f4a_24b9_2a79),
    ("settings.page.display", 0x6289_1544_6088_78e5),
    ("settings.page.gameplay", 0x0a3f_22ec_a356_0d05),
    ("setting.ui.scale.name", 0x0f9e_3bf7_5492_36ba),
    ("setting.ui.scale.help", 0xf24f_f6c1_b41e_4b86),
    ("sessions.row.party", 0xa109_9386_d315_d3e0),
];

#[test]
fn engine_ids_keep_their_keys() {
    for (id, key) in ENGINE_IDS {
        assert_eq!(LocKey::from_id(id), LocKey(key), "{id}");
        assert_eq!(LocKey::check_id(id), Ok(()), "{id}");
    }
}

/// How a key is stored: a plain number in RON and JSON, the same bits everywhere.
#[test]
fn a_key_is_stored_as_its_number() {
    let key = LocKey::from_id("menu.play");
    assert_eq!(euc_reflect::to_ron(&key).unwrap(), "7824059945448081382");
    assert_eq!(euc_reflect::to_json(&key).unwrap(), "7824059945448081382");
    assert_eq!(
        euc_reflect::from_ron::<LocKey>("7824059945448081382").unwrap(),
        key
    );
    assert_eq!(
        key.0.to_le_bytes(),
        [0xe6, 0x87, 0xcb, 0x15, 0x11, 0xa5, 0x94, 0x6c]
    );
}

/// Two ids that really collide under FNV-1a 64, found with a distinguished-point search over
/// ids of the form `c.<16 hex digits>`. The set must name both.
#[test]
fn a_known_colliding_pair_is_caught() {
    let (a, b) = ("c.8d3411ac41b40c8c", "c.521763bcf76ced5a");
    assert_ne!(a, b);
    assert_eq!(LocKey::from_id(a), LocKey::from_id(b));
    assert_eq!(LocKey::from_id(a), LocKey(0x9c08_94ac_7e86_d3f4));
    let mut set = LocKeySet::new();
    set.insert(a, "one").unwrap();
    let collision = set.insert(b, "two").unwrap_err();
    assert_eq!(
        (collision.first.id.as_str(), collision.second.id.as_str()),
        (a, b)
    );
}

#[test]
fn keys_are_const() {
    const PLAY: LocKey = LocKey::from_id("menu.play");
    const KEYS: [LocKey; 2] = [LocKey::from_id("menu.play"), LocKey::from_id("menu.quit")];
    assert_eq!(PLAY, KEYS[0]);
    assert_eq!(KEYS[1].0, 0x09be_c317_b770_dccb);
}
