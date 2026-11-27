//! Field access and patches through `&dyn Reflect` (REFL-15): `get_field`, `set_field`,
//! `as_value` and `apply_patch` on a live value, by the same paths a `Patch` uses.

use euc_reflect::{
    to_binary, value_encodes, FieldError, FromReflect, Patch, PatchOp, Path, Reflect, ReflectAny,
    ReflectError, Value,
};

#[derive(Clone, Debug, Default, PartialEq, Reflect)]
struct Stats {
    hp: u32,
    speed: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Reflect)]
struct Pair(i32, String);

#[derive(Clone, Debug, Default, PartialEq, Reflect)]
enum Mode {
    #[default]
    Idle,
    Walk {
        speed: f32,
        #[reflect(skip)]
        step: u32,
    },
    Aim(f32, f32),
}

/// Field names that would bind one name twice if the derive's two patterns shared a prefix.
#[derive(Clone, Debug, PartialEq, Reflect)]
enum Prefixed {
    V { a: u32, b_a: u32, m_a: u32 },
}

#[test]
fn an_enum_whose_field_names_share_a_prefix_is_written_in_place() {
    let mut value = Prefixed::V {
        a: 1,
        b_a: 2,
        m_a: 3,
    };
    value.set_field(&path("/b_a"), &Value::I64(5)).unwrap();
    value
        .set_value(
            &Prefixed::V {
                a: 7,
                b_a: 8,
                m_a: 9,
            }
            .to_value(),
        )
        .unwrap();
    assert_eq!(
        value,
        Prefixed::V {
            a: 7,
            b_a: 8,
            m_a: 9
        }
    );
}

#[derive(Clone, Debug, Default, PartialEq, Reflect)]
struct Cached {
    value: f32,
    #[reflect(skip)]
    scratch: u32,
}

/// A leaf written by hand, without `set_value`: it is written through its holder.
#[derive(Clone, Debug, Default, PartialEq)]
struct Handle(u32);

impl Reflect for Handle {
    fn type_name(&self) -> &'static str {
        "Handle"
    }
    fn to_value(&self) -> Value {
        Value::I64(i64::from(self.0))
    }
}

impl FromReflect for Handle {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        match value {
            Value::I64(v) => u32::try_from(*v)
                .map(Handle)
                .map_err(|_| ReflectError::Binary("handle out of range".into())),
            _ => Err(ReflectError::Binary("expected a handle".into())),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Reflect)]
struct Unit {
    name: String,
    stats: Stats,
    pair: Pair,
    mode: Mode,
    tags: Vec<String>,
    pos: [f32; 3],
    target: Option<Stats>,
    squad: Vec<Cached>,
    handle: Handle,
    #[reflect(skip)]
    cache: u32,
}

fn unit() -> Unit {
    Unit {
        name: "scout".into(),
        stats: Stats { hp: 30, speed: 2.5 },
        pair: Pair(4, "four".into()),
        mode: Mode::Walk {
            speed: 1.5,
            step: 7,
        },
        tags: vec!["fast".into(), "small".into()],
        pos: [1.0, 2.0, 3.0],
        target: Some(Stats { hp: 5, speed: 0.5 }),
        squad: vec![
            Cached {
                value: 1.0,
                scratch: 11,
            },
            Cached {
                value: 2.0,
                scratch: 22,
            },
        ],
        handle: Handle(3),
        cache: 99,
    }
}

fn path(text: &str) -> Path {
    Path::parse(text).unwrap()
}

fn field_error(result: Result<(), ReflectError>) -> FieldError {
    match result {
        Err(ReflectError::Field(err)) => err,
        other => panic!("expected a field error, got {other:?}"),
    }
}

#[test]
fn get_field_reads_nested_fields_elements_and_variants() {
    let unit = unit();
    let dynamic: &dyn Reflect = &unit;
    let read = |text: &str| dynamic.get_field(&path(text)).unwrap().to_value();
    assert_eq!(read("/name"), Value::Str("scout".into()));
    assert_eq!(read("/stats/hp"), Value::I64(30));
    assert_eq!(read("/tags/1"), Value::Str("small".into()));
    assert_eq!(read("/pos/2"), Value::F32(3.0));
    // An enum and an option pass the path to the value they hold.
    assert_eq!(read("/mode/speed"), Value::F32(1.5));
    assert_eq!(read("/target/hp"), Value::I64(5));
    assert_eq!(read("/squad/1/value"), Value::F32(2.0));
    assert_eq!(read("/"), unit.to_value());
    // The reference is the live field, and downcasts.
    let stats = dynamic.get_field(&path("/stats")).unwrap();
    assert_eq!(stats.downcast_ref::<Stats>(), Some(&unit.stats));
    // Every path a field has in the value reads the same value through the hooks.
    let value = unit.to_value();
    for text in [
        "/stats/speed",
        "/pair/1",
        "/mode/speed",
        "/target/speed",
        "/handle",
    ] {
        assert_eq!(Some(&read(text)), path(text).get(&value), "{text}");
    }
}

#[test]
fn get_field_mut_writes_through_a_dyn_reference() {
    let mut unit = unit();
    let dynamic: &mut dyn Reflect = &mut unit;
    let hp = dynamic.get_field_mut(&path("/stats/hp")).unwrap();
    *hp.downcast_mut::<u32>().unwrap() = 12;
    let aim = dynamic.get_field_mut(&path("/squad/0/value")).unwrap();
    *aim.downcast_mut::<f32>().unwrap() = 9.0;
    assert_eq!(unit.stats.hp, 12);
    assert_eq!(unit.squad[0].value, 9.0);
}

#[test]
fn set_field_writes_one_field_in_place() {
    let mut unit = unit();
    unit.set_field(&path("/stats/hp"), &Value::I64(41)).unwrap();
    unit.set_field(&path("/tags/0"), &Value::Str("slow".into()))
        .unwrap();
    unit.set_field(&path("/pos/1"), &Value::F32(-2.0)).unwrap();
    unit.set_field(&path("/target/speed"), &Value::F32(4.0))
        .unwrap();
    unit.set_field(&path("/mode/speed"), &Value::F32(3.0))
        .unwrap();
    let mut expected = self::unit();
    expected.stats.hp = 41;
    expected.tags[0] = "slow".into();
    expected.pos[1] = -2.0;
    expected.target.as_mut().unwrap().speed = 4.0;
    expected.mode = Mode::Walk {
        speed: 3.0,
        step: 7,
    };
    assert_eq!(unit, expected);
}

#[test]
fn set_field_keeps_skipped_fields_at_every_depth() {
    let mut unit = unit();
    let mut replacement = unit.to_value();
    path("/squad/1/value")
        .get_mut(&mut replacement)
        .map(|slot| *slot = Value::F32(8.0))
        .unwrap();
    path("/mode/speed")
        .get_mut(&mut replacement)
        .map(|slot| *slot = Value::F32(6.0))
        .unwrap();
    // The whole value, written at the root: every reflected field is written in place.
    unit.set_field(&Path::root(), &replacement).unwrap();
    assert_eq!(unit.cache, 99);
    assert_eq!(unit.squad[0].scratch, 11);
    assert_eq!(unit.squad[1].scratch, 22);
    assert_eq!(unit.squad[1].value, 8.0);
    assert_eq!(
        unit.mode,
        Mode::Walk {
            speed: 6.0,
            step: 7
        }
    );
    // `from_value` would have reset them; `set_value` does not.
    let rebuilt = Unit::from_value(&replacement).unwrap();
    assert_eq!(rebuilt.cache, 0);
    assert_eq!(rebuilt.squad[1].scratch, 0);
}

#[test]
fn set_field_changes_an_enum_variant() {
    let mut unit = unit();
    let aim = Mode::Aim(0.25, 0.75).to_value();
    unit.set_field(&path("/mode"), &aim).unwrap();
    assert_eq!(unit.mode, Mode::Aim(0.25, 0.75));
    unit.set_field(&path("/mode/1"), &Value::F32(0.5)).unwrap();
    assert_eq!(unit.mode, Mode::Aim(0.25, 0.5));
    unit.set_field(&path("/target"), &None::<Stats>.to_value())
        .unwrap();
    assert_eq!(unit.target, None);
    let some = Some(Stats { hp: 1, speed: 1.0 }).to_value();
    unit.set_field(&path("/target"), &some).unwrap();
    assert_eq!(unit.target, Some(Stats { hp: 1, speed: 1.0 }));
}

#[test]
fn set_field_grows_and_shrinks_a_list() {
    let mut unit = unit();
    let three = vec![
        Cached {
            value: 1.0,
            scratch: 0,
        },
        Cached {
            value: 5.0,
            scratch: 0,
        },
        Cached {
            value: 6.0,
            scratch: 0,
        },
    ];
    unit.set_field(&path("/squad"), &three.to_value()).unwrap();
    // The common elements are written in place and keep their skipped fields.
    assert_eq!(unit.squad.len(), 3);
    assert_eq!(unit.squad[0].scratch, 11);
    assert_eq!(unit.squad[1].scratch, 22);
    assert_eq!(unit.squad[1].value, 5.0);
    assert_eq!(unit.squad[2].value, 6.0);
    unit.set_field(&path("/squad"), &Vec::<Cached>::new().to_value())
        .unwrap();
    assert!(unit.squad.is_empty());
}

#[test]
fn an_unknown_path_is_an_error_naming_the_step() {
    let mut unit = unit();
    let before = unit.clone();
    let dynamic: &mut dyn Reflect = &mut unit;
    assert_eq!(
        dynamic
            .get_field(&path("/stats/mana"))
            .unwrap_err()
            .to_string(),
        "field: /stats/mana: /stats is Stats, which has no field `mana`"
    );
    match dynamic.get_field(&path("/tags/5")) {
        Err(ReflectError::Field(FieldError::NoElement {
            at,
            type_name,
            index,
            ..
        })) => {
            assert_eq!((at.as_str(), type_name, index), ("/tags", "Vec", 5));
        }
        other => panic!("{other:?}"),
    }
    // A skipped field is not there.
    assert!(matches!(
        field_error(dynamic.set_field(&path("/cache"), &Value::I64(1))),
        FieldError::NoField { .. }
    ));
    // Past a leaf, and past an option that holds nothing.
    assert!(matches!(
        field_error(dynamic.set_field(&path("/name/first"), &Value::Unit)),
        FieldError::NoField { .. }
    ));
    dynamic
        .set_field(&path("/target"), &None::<Stats>.to_value())
        .unwrap();
    assert!(matches!(
        field_error(dynamic.set_field(&path("/target/hp"), &Value::I64(1))),
        FieldError::NoField { .. }
    ));
    assert!(dynamic.get_field_mut(&path("/squad/2/value")).is_err());
    let mut expected = before;
    expected.target = None;
    assert_eq!(unit, expected);
}

#[test]
fn a_value_of_the_wrong_type_is_an_error_and_changes_nothing() {
    let mut unit = unit();
    let before = unit.clone();
    let err = field_error(unit.set_field(&path("/stats/hp"), &Value::Str("lots".into())));
    assert!(
        matches!(&err, FieldError::Mismatch { path, type_name: "u32", .. } if path == "/stats/hp"),
        "{err:?}"
    );
    // Out of range for the field's type.
    assert!(unit.set_field(&path("/stats/hp"), &Value::I64(-1)).is_err());
    // A struct with a bad field deep inside is refused before any field is written.
    let mut bad = unit.to_value();
    path("/squad/1/value")
        .get_mut(&mut bad)
        .map(|slot| *slot = Value::Str("x".into()))
        .unwrap();
    path("/name")
        .get_mut(&mut bad)
        .map(|slot| *slot = Value::Str("renamed".into()))
        .unwrap();
    assert!(unit.set_field(&Path::root(), &bad).is_err());
    assert!(unit.set_field(&path("/mode"), &Value::I64(3)).is_err());
    assert!(unit
        .set_field(&path("/pos"), &[1.0f32, 2.0].to_value())
        .is_err());
    assert_eq!(unit, before);
}

#[test]
fn a_hand_written_leaf_is_written_through_its_holder() {
    let mut unit = unit();
    unit.set_field(&path("/handle"), &Value::I64(9)).unwrap();
    assert_eq!(unit.handle, Handle(9));
    assert_eq!(unit.cache, 99);
    assert!(matches!(
        field_error(unit.set_field(&path("/handle"), &Value::Str("x".into()))),
        FieldError::Mismatch { .. }
    ));
    // Alone, nothing holds it.
    let mut handle = Handle(1);
    assert_eq!(
        field_error(handle.set_field(&Path::root(), &Value::I64(2))),
        FieldError::NotWritable {
            path: "/".into(),
            type_name: "Handle"
        }
    );
    assert_eq!(handle, Handle(1));
}

#[test]
fn a_tuple_struct_field_is_reached_by_index() {
    let mut unit = unit();
    unit.set_field(&path("/pair/1"), &Value::Str("five".into()))
        .unwrap();
    assert_eq!(unit.pair, Pair(4, "five".into()));
    // A patch reaches it the same way, on the value and on the live value.
    let patch = Patch::new(vec![PatchOp::Set {
        path: path("/pair/0"),
        value: Value::I32(5),
    }]);
    let mut value = unit.to_value();
    patch.apply(&mut value).unwrap();
    unit.apply_patch(&patch).unwrap();
    assert_eq!(unit.pair, Pair(5, "five".into()));
    assert_eq!(unit.to_value(), value);
}

/// A small seeded generator, so every run makes the same values.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn float(&mut self) -> f32 {
        self.below(16) as f32 * 0.5
    }
}

fn random_unit(rng: &mut Rng) -> Unit {
    let mut unit = unit();
    if rng.below(2) == 0 {
        unit.name = format!("u{}", rng.below(4));
    }
    unit.stats.hp = rng.below(50) as u32;
    if rng.below(2) == 0 {
        unit.stats.speed = rng.float();
    }
    unit.pair.0 = rng.below(3) as i32;
    unit.mode = match rng.below(3) {
        0 => Mode::Idle,
        1 => Mode::Walk {
            speed: rng.float(),
            step: 7,
        },
        _ => Mode::Aim(rng.float(), rng.float()),
    };
    unit.tags = (0..rng.below(4)).map(|i| format!("t{i}")).collect();
    unit.pos[rng.below(3) as usize] = rng.float();
    unit.target = (rng.below(3) > 0).then(|| Stats {
        hp: rng.below(5) as u32,
        speed: rng.float(),
    });
    let squad = rng.below(4) as usize;
    unit.squad.truncate(squad);
    while unit.squad.len() < squad {
        unit.squad.push(Cached {
            value: rng.float(),
            scratch: 0,
        });
    }
    if let Some(member) = unit.squad.first_mut() {
        member.value = rng.float();
    }
    unit.handle = Handle(rng.below(4) as u32);
    unit
}

#[test]
fn apply_patch_matches_patch_apply_on_the_value() {
    let mut rng = Rng(0x5eed_f1e1d);
    for case in 0..2_000 {
        let from = random_unit(&mut rng);
        let to = random_unit(&mut rng);
        let patch = Patch::diff(&from.to_value(), &to.to_value());
        let mut expected = from.to_value();
        patch.apply(&mut expected).unwrap();
        let mut live = from.clone();
        live.cache = 1234;
        live.apply_patch(&patch).unwrap();
        assert_eq!(
            to_binary(&live.to_value()),
            to_binary(&expected),
            "case {case}: {patch:?}"
        );
        assert_eq!(live.cache, 1234, "case {case}");
        // Each op alone, through `set_field` where it is a write, gives the same.
        let mut by_ops = from.clone();
        for op in &patch.ops {
            match op {
                PatchOp::Set { path, value } | PatchOp::Replace { path, value } => {
                    by_ops.set_field(path, value).unwrap()
                }
                other => by_ops
                    .apply_patch(&Patch::new(vec![other.clone()]))
                    .unwrap(),
            }
        }
        assert_eq!(to_binary(&by_ops.to_value()), to_binary(&expected));
    }
}

#[test]
fn apply_patch_is_all_or_nothing() {
    let mut unit = unit();
    let before = unit.clone();
    let good = PatchOp::Set {
        path: path("/stats/hp"),
        value: Value::I64(1),
    };
    let cases = [
        // The second op names no field: the first is not kept.
        vec![
            good.clone(),
            PatchOp::Set {
                path: path("/stats/mana"),
                value: Value::I64(1),
            },
        ],
        // The patch fits the value but not the type: an `f32` cannot hold text.
        vec![
            good.clone(),
            PatchOp::Replace {
                path: path("/stats/speed"),
                value: Value::Str("fast".into()),
            },
        ],
        // A list op past the end.
        vec![
            good.clone(),
            PatchOp::Remove {
                path: path("/tags"),
                index: 9,
            },
        ],
        // A fixed array cannot grow.
        vec![PatchOp::Insert {
            path: path("/pos"),
            index: 0,
            value: Value::F32(0.0),
        }],
    ];
    for ops in cases {
        let patch = Patch::new(ops);
        let err = unit.apply_patch(&patch).unwrap_err();
        assert!(!err.to_string().is_empty());
        assert_eq!(unit, before, "{patch:?}");
    }
    // The error names the patch's own path, not one relative to where it was applied.
    let err = unit
        .apply_patch(&Patch::new(vec![PatchOp::Set {
            path: path("/stats/mana"),
            value: Value::I64(1),
        }]))
        .unwrap_err();
    assert!(err.to_string().contains("/stats"), "{err}");
}

#[test]
fn apply_patch_is_deterministic() {
    let mut rng = Rng(42);
    for _ in 0..200 {
        let from = random_unit(&mut rng);
        let to = random_unit(&mut rng);
        let patch = Patch::diff(&from.to_value(), &to.to_value());
        let mut a = from.clone();
        let mut b = from.clone();
        a.apply_patch(&patch).unwrap();
        b.as_reflect_mut().apply_patch(&patch).unwrap();
        assert_eq!(a, b);
        assert_eq!(to_binary(&a.to_value()), to_binary(&b.to_value()));
    }
}

#[test]
fn as_value_counts_and_equals_to_value() {
    // The only test in this binary that calls `as_value`, so the count is exact.
    let unit = unit();
    let before = value_encodes();
    let dynamic: &dyn Reflect = &unit;
    assert_eq!(dynamic.as_value(), unit.to_value());
    assert_eq!(value_encodes(), before + 1);
    // `to_value` and the field walks do not count.
    let _ = unit.to_value();
    let _ = dynamic.get_field(&path("/stats")).unwrap().to_value();
    assert_eq!(value_encodes(), before + 1);
}

#[test]
fn saved_bytes_do_not_change() {
    let mut unit = unit();
    let before = to_binary(&unit.to_value());
    let value = unit.to_value();
    let Value::Struct { fields, .. } = &value else {
        unreachable!()
    };
    for (name, field) in fields {
        unit.set_field(&Path::root().field(name.clone()), field)
            .unwrap();
    }
    unit.set_field(&Path::root(), &value).unwrap();
    unit.apply_patch(&Patch::default()).unwrap();
    assert_eq!(to_binary(&unit.to_value()), before);
}
