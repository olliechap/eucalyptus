//! REPL-38 (T8): `#[derive(NetCodec)]` implements `EntityRefs` from the fields: `ENTITY_REFS` is
//! the OR over the sent fields, and `map_entity_refs` visits each reference in declaration
//! order, an enum's active variant only, and never a `#[reflect(skip)]` field.

use euc_transport::{EntityRefs, NetCodec};

/// An entity id, as replication's `NetEntity` is marked.
#[derive(euc_reflect::Reflect, NetCodec, Clone, Copy, Debug, Default, PartialEq)]
#[net_entity_ref]
struct Id(u32);

#[derive(NetCodec, Clone, Debug, PartialEq)]
struct Pair {
    first: Id,
    n: u16,
    second: Id,
}

#[derive(NetCodec, Clone, Debug, PartialEq)]
struct Nested {
    head: Id,
    pair: Pair,
    flag: bool,
}

#[derive(NetCodec, Clone, Debug, PartialEq)]
struct Tuple(u8, Id, Id);

#[derive(NetCodec, Clone, Debug, PartialEq)]
enum Shot {
    Miss,
    Hit { target: Id, zone: u8 },
    Two(Id, Id),
}

#[derive(euc_reflect::Reflect, NetCodec, Clone, Debug, PartialEq)]
struct Skipping {
    kept: Id,
    #[reflect(skip)]
    skipped: Id,
}

#[derive(NetCodec, Clone, Debug, PartialEq)]
struct Plain {
    a: u32,
    b: bool,
    c: i16,
}

#[derive(NetCodec, Clone, Debug, PartialEq)]
enum Mode {
    A,
    B(u8),
}

/// The bits each visit saw, in order; each is replaced by its order, from 100.
fn visit<T: EntityRefs>(value: &mut T) -> Vec<u32> {
    let mut seen = Vec::new();
    value.map_entity_refs(&mut |bits| {
        seen.push(*bits);
        *bits = 100 + seen.len() as u32 - 1;
    });
    seen
}

#[test]
fn the_flag_is_the_or_over_the_sent_fields() {
    const { assert!(<Id as EntityRefs>::ENTITY_REFS) };
    const { assert!(Pair::ENTITY_REFS && Nested::ENTITY_REFS && Tuple::ENTITY_REFS) };
    const { assert!(Shot::ENTITY_REFS && Skipping::ENTITY_REFS) };
    // No references: never decoded by a recording.
    const { assert!(!Plain::ENTITY_REFS && !Mode::ENTITY_REFS) };
    const { assert!(!<u32 as EntityRefs>::ENTITY_REFS && !<euc_math::Vec3 as EntityRefs>::ENTITY_REFS) };
}

#[test]
fn references_are_visited_in_declaration_order_and_rewritten() {
    let mut nested = Nested {
        head: Id(1),
        pair: Pair {
            first: Id(2),
            n: 7,
            second: Id(3),
        },
        flag: true,
    };
    assert_eq!(visit(&mut nested), [1, 2, 3]);
    assert_eq!(
        nested,
        Nested {
            head: Id(100),
            pair: Pair {
                first: Id(101),
                n: 7,
                second: Id(102),
            },
            flag: true,
        }
    );
    let mut tuple = Tuple(9, Id(4), Id(5));
    assert_eq!(visit(&mut tuple), [4, 5]);
    assert_eq!(tuple, Tuple(9, Id(100), Id(101)));
}

#[test]
fn an_enum_visits_its_active_variant_only() {
    assert_eq!(visit(&mut Shot::Miss), Vec::<u32>::new());
    let mut hit = Shot::Hit {
        target: Id(8),
        zone: 2,
    };
    assert_eq!(visit(&mut hit), [8]);
    assert_eq!(
        hit,
        Shot::Hit {
            target: Id(100),
            zone: 2
        }
    );
    assert_eq!(visit(&mut Shot::Two(Id(6), Id(7))), [6, 7]);
}

#[test]
fn a_skipped_field_is_not_visited() {
    let mut s = Skipping {
        kept: Id(1),
        skipped: Id(2),
    };
    assert_eq!(visit(&mut s), [1]);
    assert_eq!(s.skipped, Id(2));
}

#[test]
fn a_type_with_no_references_visits_nothing() {
    let mut plain = Plain {
        a: 1,
        b: true,
        c: -3,
    };
    assert_eq!(visit(&mut plain), Vec::<u32>::new());
    assert_eq!(visit(&mut Mode::B(4)), Vec::<u32>::new());
}

#[test]
fn mapping_changes_only_the_references_bytes() {
    // Encoded, mapped and encoded again: the same length, the other fields' bits unchanged.
    let mut buf = [0u8; 32];
    let value = Pair {
        first: Id(0x0040_0003),
        n: 0xbeef,
        second: Id(5),
    };
    let mut w = euc_transport::BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let bits = w.bits_written();
    let mut mapped = value.clone();
    mapped.map_entity_refs(&mut |b| *b = b.wrapping_add(1));
    let mut buf2 = [0u8; 32];
    let mut w2 = euc_transport::BitWriter::new(&mut buf2);
    mapped.encode(&mut w2).unwrap();
    assert_eq!(w2.bits_written(), bits);
    assert_eq!(mapped.n, 0xbeef);
    assert_eq!((mapped.first, mapped.second), (Id(0x0040_0004), Id(6)));
}
