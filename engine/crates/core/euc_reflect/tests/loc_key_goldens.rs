//! Goldens for `LocKey`'s hash (REFL-06). Saves and cooked string tables store these numbers:
//! if one of these fails, the hash changed and every saved key with it. That needs a
//! key-format version and a migration, never an edit to these values.

use std::sync::Arc;

use euc_reflect::{with_loc_ids, LocKey, LocKeySet};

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

/// How a key is stored with no reverse table installed: a plain number in RON and JSON, the same
/// bits everywhere.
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

fn engine_table() -> Arc<LocKeySet> {
    let mut set = LocKeySet::new();
    for (id, _) in ENGINE_IDS {
        set.insert(id, "goldens").unwrap();
    }
    Arc::new(set)
}

/// REFL-20: with a reverse table installed, text formats write a known key as its id and an
/// unknown key as its number; both forms read back to the same key.
#[test]
fn text_formats_write_the_id_through_the_reverse_table() {
    let play = LocKey::from_id("menu.play");
    let unknown = LocKey::from_id("menu.unlisted");
    let table = engine_table();
    let (ron, json, unknown_ron, nested) = with_loc_ids(&table, || {
        (
            euc_reflect::to_ron(&play).unwrap(),
            euc_reflect::to_json(&play).unwrap(),
            euc_reflect::to_ron(&unknown).unwrap(),
            euc_reflect::to_json(&vec![play, unknown]).unwrap(),
        )
    });
    assert_eq!(ron, "\"menu.play\"");
    assert_eq!(json, "\"menu.play\"");
    assert_eq!(
        unknown_ron,
        unknown.0.to_string(),
        "not in the table: the number"
    );
    assert_eq!(nested, format!("[\n  \"menu.play\",\n  {}\n]", unknown.0));
    // Outside the scope the table is gone again.
    assert_eq!(euc_reflect::to_ron(&play).unwrap(), "7824059945448081382");
    // Either form reads back, with or without a table.
    for text in ["\"menu.play\"", "7824059945448081382"] {
        assert_eq!(
            euc_reflect::from_ron::<LocKey>(text).unwrap(),
            play,
            "{text}"
        );
        assert_eq!(
            euc_reflect::from_json::<LocKey>(text).unwrap(),
            play,
            "{text}"
        );
    }
    let back: Vec<LocKey> = euc_reflect::from_json(&nested).unwrap();
    assert_eq!(back, vec![play, unknown]);
    // The largest key and a negative number.
    assert_eq!(
        euc_reflect::from_ron::<LocKey>("18446744073709551615").unwrap(),
        LocKey(u64::MAX)
    );
    assert!(euc_reflect::from_json::<LocKey>("-1").is_err());
}

#[test]
fn scopes_nest_and_unwind() {
    let play = LocKey::from_id("menu.play");
    let outer = engine_table();
    let inner = Arc::new(LocKeySet::new());
    with_loc_ids(&outer, || {
        let inside = with_loc_ids(&inner, || euc_reflect::to_ron(&play).unwrap());
        assert_eq!(inside, "7824059945448081382", "the inner table has no ids");
        assert_eq!(euc_reflect::to_ron(&play).unwrap(), "\"menu.play\"");
        let panicked = std::panic::catch_unwind(|| {
            with_loc_ids(&inner, || panic!("a writer failed"));
        });
        assert!(panicked.is_err());
        assert_eq!(
            euc_reflect::to_ron(&play).unwrap(),
            "\"menu.play\"",
            "the outer table is back after an unwind"
        );
    });
}

/// The binary codec's bytes do not change: a non-human-readable serde format is given the bare
/// `u64`, even with a table installed, and saves write `key.0` little-endian.
#[test]
fn binary_formats_keep_the_number() {
    let play = LocKey::from_id("menu.play");
    let table = engine_table();
    let written = with_loc_ids(&table, || play.serialize(BinaryProbe).unwrap());
    assert_eq!(written, play.0.to_le_bytes().to_vec());
    assert_eq!(
        play.0.to_le_bytes(),
        [0xe6, 0x87, 0xcb, 0x15, 0x11, 0xa5, 0x94, 0x6c]
    );
}

/// The migration path: a key maps through the table to its id and is rehashed with the new
/// format; a key whose id is gone cannot be carried over.
#[test]
fn keys_carry_over_to_a_new_format_through_the_table() {
    let table = engine_table();
    let new_format = |id: &str| LocKey(LocKey::from_id(id).0.rotate_left(1));
    let old = LocKey::from_id("menu.quit");
    assert_eq!(
        table.carry_over(old, new_format),
        Some(LocKey(0x09be_c317_b770_dccb_u64.rotate_left(1)))
    );
    assert_eq!(
        table.carry_over(LocKey::from_id("menu.gone"), new_format),
        None
    );
}

use serde::ser::{Impossible, Serialize, Serializer};

/// A serializer that says it is not human readable, as a binary codec would, and takes only a
/// `u64`, written little-endian.
struct BinaryProbe;

#[derive(Debug)]
struct ProbeError(String);

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProbeError {}

impl serde::ser::Error for ProbeError {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        ProbeError(msg.to_string())
    }
}

macro_rules! refuse {
    ($($name:ident($($arg:ty),*);)*) => {
        $(fn $name(self, $(_: $arg),*) -> Result<Vec<u8>, ProbeError> {
            Err(ProbeError(stringify!($name).into()))
        })*
    };
}

impl Serializer for BinaryProbe {
    type Ok = Vec<u8>;
    type Error = ProbeError;
    type SerializeSeq = Impossible<Vec<u8>, ProbeError>;
    type SerializeTuple = Impossible<Vec<u8>, ProbeError>;
    type SerializeTupleStruct = Impossible<Vec<u8>, ProbeError>;
    type SerializeTupleVariant = Impossible<Vec<u8>, ProbeError>;
    type SerializeMap = Impossible<Vec<u8>, ProbeError>;
    type SerializeStruct = Impossible<Vec<u8>, ProbeError>;
    type SerializeStructVariant = Impossible<Vec<u8>, ProbeError>;

    fn is_human_readable(&self) -> bool {
        false
    }

    fn serialize_u64(self, v: u64) -> Result<Vec<u8>, ProbeError> {
        Ok(v.to_le_bytes().to_vec())
    }

    refuse! {
        serialize_bool(bool);
        serialize_i8(i8);
        serialize_i16(i16);
        serialize_i32(i32);
        serialize_i64(i64);
        serialize_u8(u8);
        serialize_u16(u16);
        serialize_u32(u32);
        serialize_f32(f32);
        serialize_f64(f64);
        serialize_char(char);
        serialize_str(&str);
        serialize_bytes(&[u8]);
        serialize_none();
        serialize_unit();
        serialize_unit_struct(&'static str);
        serialize_unit_variant(&'static str, u32, &'static str);
    }

    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<Vec<u8>, ProbeError> {
        Err(ProbeError("some".into()))
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<Vec<u8>, ProbeError> {
        Err(ProbeError("newtype".into()))
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Vec<u8>, ProbeError> {
        Err(ProbeError("variant".into()))
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, ProbeError> {
        Err(ProbeError("seq".into()))
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, ProbeError> {
        Err(ProbeError("tuple".into()))
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, ProbeError> {
        Err(ProbeError("tuple struct".into()))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, ProbeError> {
        Err(ProbeError("tuple variant".into()))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, ProbeError> {
        Err(ProbeError("map".into()))
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, ProbeError> {
        Err(ProbeError("struct".into()))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, ProbeError> {
        Err(ProbeError("struct variant".into()))
    }
}
