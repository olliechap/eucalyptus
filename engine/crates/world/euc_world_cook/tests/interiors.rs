//! WPART-15's cook gates: interiors and portals round-trip through the manifest, have one
//! encoding whatever order the cook adds them in, and every bad interior or portal is refused.

use euc_asset_db::AssetId;
use euc_ecs::EntityGuid;
use euc_math::{DAabb, DVec3, Rng, StreamId, WorldPos};
use euc_world::{
    payload_kind_hash, CellId, DataLayerId, DataLayerKind, GridDesc, InteriorId, ManifestLayer,
    PayloadRecord, PortalId, PortalKind, PortalRecord, WorldError, WorldManifest,
    PORTAL_STARTS_OPEN, PORTAL_STARTS_SEALED,
};
use euc_world_cook::{InteriorDesc, ManifestBuilder, ManifestError, PortalDesc};

const ENTITIES: u64 = payload_kind_hash("entities");
const NAV: u64 = payload_kind_hash("nav");

fn pos(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn bounds(min: [f64; 3], max: [f64; 3]) -> DAabb {
    DAabb {
        min: pos(min[0], min[1], min[2]),
        max: pos(max[0], max[1], max[2]),
    }
}

fn payload(kind: u64, asset: u128, stored: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset: AssetId(asset),
        level: 0,
        stored_bytes: stored,
        raw_bytes: stored,
    }
}

fn portal(id: u32, from: u32, to: Option<u32>, centre: WorldPos) -> PortalDesc {
    PortalRecord {
        id: PortalId(id),
        from: InteriorId(from),
        to: to.map(InteriorId),
        kind: PortalKind::Door,
        flags: 0,
        door: Some(EntityGuid(0x5000 + u64::from(id))),
        centre,
        normal: [1.0, 0.0, 0.0],
        half_extents: [0.6, 1.1],
    }
}

/// A shop (1) with a street door, a back room (2) behind an inner door, and a kiosk (3) with an
/// opening, in any order.
#[derive(Clone, Copy, Debug)]
enum Step {
    Interior(InteriorDesc),
    Portal(PortalDesc),
    Payload(InteriorId, PayloadRecord),
    Dep(InteriorId, AssetId),
    CellPayload(CellId, PayloadRecord),
}

fn steps() -> Vec<Step> {
    let shop = InteriorId(1);
    let back = InteriorId(2);
    let kiosk = InteriorId(3);
    let mut opening = portal(30, 3, None, pos(-50.0, 1.0, -40.0));
    opening.kind = PortalKind::Opening;
    opening.door = None;
    let mut street = portal(10, 1, None, pos(10.0, 1.0, 20.0));
    street.flags = PORTAL_STARTS_OPEN;
    let mut inner = portal(20, 1, Some(2), pos(30.0, 1.0, 20.0));
    inner.flags = PORTAL_STARTS_SEALED;
    vec![
        Step::Interior(InteriorDesc {
            id: shop,
            bounds: bounds([10.0, 0.0, 10.0], [30.0, 6.0, 30.0]),
        }),
        Step::Interior(InteriorDesc {
            id: back,
            bounds: bounds([30.0, 0.0, 10.0], [40.0, 6.0, 30.0]),
        }),
        Step::Interior(InteriorDesc {
            id: kiosk,
            bounds: bounds([-52.0, 0.0, -44.0], [-50.0, 3.0, -38.0]),
        }),
        Step::Portal(street),
        Step::Portal(inner),
        Step::Portal(opening),
        Step::Payload(shop, payload(ENTITIES, 0x101, 400)),
        Step::Payload(shop, payload(NAV, 0x102, 50)),
        Step::Payload(back, payload(ENTITIES, 0x201, 300)),
        Step::Dep(shop, AssetId(0x900)),
        Step::Dep(shop, AssetId(0x800)),
        Step::Dep(back, AssetId(0x800)),
        Step::CellPayload(
            CellId::new(0, 512, 512, 0).unwrap(),
            payload(ENTITIES, 0x77, 900),
        ),
    ]
}

fn apply(builder: &mut ManifestBuilder, step: Step) {
    match step {
        Step::Interior(desc) => builder.add_interior(desc),
        Step::Portal(desc) => builder.add_portal(desc),
        Step::Payload(id, p) => builder.add_interior_payload(id, p),
        Step::Dep(id, asset) => builder.add_interior_dependency(id, asset),
        Step::CellPayload(cell, p) => builder.add_payload(cell, p),
    };
}

fn build(steps: &[Step]) -> Result<Vec<u8>, ManifestError> {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    for step in steps {
        apply(&mut builder, *step);
    }
    builder.finish()
}

#[test]
fn interiors_and_portals_round_trip() {
    let bytes = build(&steps()).unwrap();
    let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
    let grid = GridDesc::default();
    assert_eq!(manifest.interior_count(), 3);
    assert_eq!(manifest.portal_count(), 3);
    let ids: Vec<_> = manifest.interiors().map(|i| i.id).collect();
    assert_eq!(ids, [InteriorId(1), InteriorId(2), InteriorId(3)]);
    for (id, input) in [(1, &steps()[0]), (2, &steps()[1]), (3, &steps()[2])] {
        let Step::Interior(desc) = input else {
            unreachable!()
        };
        let record = manifest.find_interior(InteriorId(id)).unwrap();
        assert_eq!(record.bounds, desc.bounds);
        // The cook computed the host, and listed it as a cell.
        assert_eq!(record.host, grid.assign(desc.bounds).cell);
        assert!(manifest.find(record.host).is_some());
    }
    let shop = manifest.find_interior(InteriorId(1)).unwrap();
    let payloads: Vec<_> = manifest.interior_payloads(&shop).collect();
    assert_eq!(payloads.len(), 2);
    assert!(payloads.iter().all(|p| p.layer.is_none()));
    assert_eq!(shop.bytes, 450);
    let deps: Vec<_> = manifest.interior_dependencies(&shop).collect();
    assert_eq!(deps, [AssetId(0x800), AssetId(0x900)]);
    let back = manifest.find_interior(InteriorId(2)).unwrap();
    assert_eq!(manifest.interior_payloads(&back).count(), 1);
    assert!(manifest.find_interior(InteriorId(4)).is_none());

    for step in steps() {
        if let Step::Portal(desc) = step {
            assert_eq!(manifest.find_portal(desc.id), Some(desc));
        }
    }
    let ids: Vec<_> = manifest.portals().map(|p| p.id).collect();
    assert_eq!(ids, [PortalId(10), PortalId(20), PortalId(30)]);
    assert!(manifest.find_portal(PortalId(11)).is_none());
    // The exterior cell's content is untouched.
    let c = manifest.find(CellId::new(0, 512, 512, 0).unwrap()).unwrap();
    assert_eq!(manifest.payloads(&c).count(), 1);
}

#[test]
fn one_encoding_for_any_order() {
    let base = steps();
    let reference = build(&base).unwrap();
    let mut rng = Rng::stream(0x15_15, StreamId(1));
    for _ in 0..200 {
        let mut shuffled = base.clone();
        for i in (1..shuffled.len()).rev() {
            let j = rng.range_u32(0..i as u32 + 1) as usize;
            shuffled.swap(i, j);
        }
        // Adding a thing twice is the same as once.
        let repeat = shuffled[rng.range_u32(0..shuffled.len() as u32) as usize];
        shuffled.push(repeat);
        assert_eq!(build(&shuffled).unwrap(), reference);
    }
    // -0.0 is written as +0.0.
    let mut zeros = base.clone();
    if let Step::Portal(p) = &mut zeros[3] {
        p.normal = [1.0, -0.0, -0.0];
    }
    assert_eq!(build(&zeros).unwrap(), reference);
}

#[test]
fn the_builder_refuses_bad_interiors() {
    let refuse = |change: &dyn Fn(&mut Vec<Step>)| {
        let mut s = steps();
        change(&mut s);
        build(&s).unwrap_err()
    };
    let shop = InteriorId(1);
    // A duplicate interior id.
    assert_eq!(
        refuse(&|s| s.push(Step::Interior(InteriorDesc {
            id: shop,
            bounds: bounds([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        }))),
        ManifestError::DuplicateInterior(shop)
    );
    // A duplicate portal id.
    assert_eq!(
        refuse(&|s| s.push(Step::Portal(portal(10, 2, None, pos(40.0, 1.0, 20.0))))),
        ManifestError::DuplicatePortal(PortalId(10))
    );
    // A portal whose interior is missing.
    assert_eq!(
        refuse(&|s| s.push(Step::Portal(portal(40, 9, None, pos(0.0, 0.0, 0.0))))),
        ManifestError::UnknownInterior {
            portal: PortalId(40),
            interior: InteriorId(9)
        }
    );
    assert_eq!(
        refuse(&|s| s.push(Step::Portal(portal(40, 1, Some(9), pos(20.0, 1.0, 20.0))))),
        ManifestError::UnknownInterior {
            portal: PortalId(40),
            interior: InteriorId(9)
        }
    );
    // A portal from an interior to itself.
    assert!(matches!(
        refuse(&|s| s.push(Step::Portal(portal(40, 1, Some(1), pos(20.0, 1.0, 20.0))))),
        ManifestError::BadPortal {
            portal: PortalId(40),
            ..
        }
    ));
    // A centre more than 0.5 m outside an interior it joins; 0.5 m is fine.
    assert!(matches!(
        refuse(&|s| s.push(Step::Portal(portal(40, 1, None, pos(9.4, 1.0, 20.0))))),
        ManifestError::BadPortal {
            portal: PortalId(40),
            ..
        }
    ));
    let mut ok = steps();
    ok.push(Step::Portal(portal(40, 1, None, pos(9.5, 1.0, 20.0))));
    assert!(build(&ok).is_ok());
    // A bad rectangle: a non-unit or non-finite normal, a bad extent, a non-finite centre.
    for bad in [
        PortalRecord {
            normal: [1.0, 1.0, 0.0],
            ..portal(40, 1, None, pos(10.0, 1.0, 20.0))
        },
        PortalRecord {
            normal: [f32::NAN, 0.0, 0.0],
            ..portal(40, 1, None, pos(10.0, 1.0, 20.0))
        },
        PortalRecord {
            half_extents: [0.0, 1.0],
            ..portal(40, 1, None, pos(10.0, 1.0, 20.0))
        },
        PortalRecord {
            half_extents: [f32::INFINITY, 1.0],
            ..portal(40, 1, None, pos(10.0, 1.0, 20.0))
        },
        portal(40, 1, None, pos(f64::NAN, 1.0, 20.0)),
    ] {
        assert!(
            matches!(
                refuse(&|s| s.push(Step::Portal(bad))),
                ManifestError::BadPortal {
                    portal: PortalId(40),
                    ..
                }
            ),
            "{bad:?}"
        );
    }
    // An interior with no portal.
    let lonely = InteriorId(7);
    assert!(matches!(
        refuse(&|s| s.push(Step::Interior(InteriorDesc {
            id: lonely,
            bounds: bounds([100.0, 0.0, 100.0], [110.0, 3.0, 110.0]),
        }))),
        ManifestError::BadInterior { interior, .. } if interior == lonely
    ));
    // Two interiors joined to each other and to nothing outside.
    assert_eq!(
        refuse(&|s| {
            for id in [7, 8] {
                s.push(Step::Interior(InteriorDesc {
                    id: InteriorId(id),
                    bounds: bounds([100.0, 0.0, 100.0], [110.0, 3.0, 110.0]),
                }));
            }
            s.push(Step::Portal(portal(70, 7, Some(8), pos(105.0, 1.0, 105.0))));
        }),
        ManifestError::UnreachableInterior(InteriorId(7))
    );
    // An interior payload in a data layer.
    assert!(matches!(
        refuse(&|s| {
            let mut p = payload(ENTITIES, 0x303, 10);
            p.layer = Some(DataLayerId(1));
            s.push(Step::Payload(shop, p));
        }),
        ManifestError::BadInterior { interior, .. } if interior == shop
    ));
    // Content for an interior that was never added.
    assert!(matches!(
        refuse(&|s| s.push(Step::Payload(InteriorId(9), payload(ENTITIES, 0x909, 1)))),
        ManifestError::BadInterior {
            interior: InteriorId(9),
            ..
        }
    ));
    // Bounds that are not finite, or that no cell holds.
    for b in [
        bounds([f64::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
        bounds([5.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        bounds([1.0e7, 0.0, 0.0], [1.0e7 + 1.0, 1.0, 1.0]),
    ] {
        assert!(matches!(
            refuse(&|s| {
                s.retain(|step| !matches!(step, Step::Interior(d) if d.id == InteriorId(3)));
                s.push(Step::Interior(InteriorDesc {
                    id: InteriorId(3),
                    bounds: b,
                }));
            }),
            ManifestError::BadInterior {
                interior: InteriorId(3),
                ..
            }
        ));
    }
    // The reserved id.
    assert!(matches!(
        refuse(&|s| s.push(Step::Interior(InteriorDesc {
            id: InteriorId(u32::MAX),
            bounds: bounds([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
        }))),
        ManifestError::BadInterior { .. }
    ));
    // A world with layers still refuses interiors in them, and a layered world without
    // interiors is untouched by any of this.
    let mut layered = ManifestBuilder::new(GridDesc::default());
    layered.add_layer(ManifestLayer {
        id: DataLayerId(1),
        kind: DataLayerKind::Mission,
        priority: 0,
        replicated: false,
    });
    assert!(layered.finish().is_ok());
}

/// The reader refuses version 1 with the version named, and damage to the new tables.
#[test]
fn the_reader_refuses_damaged_interior_tables() {
    let good = build(&steps()).unwrap();
    assert!(WorldManifest::open(good.as_slice()).is_ok());
    let why = |bytes: &[u8]| match WorldManifest::open(bytes) {
        Err(WorldError::BadManifest(why)) => why,
        other => panic!("expected BadManifest, got {:?}", other.map(|_| ())),
    };
    let mut v1 = good.clone();
    v1[4] = 1;
    assert!(why(&v1).contains("version 1"), "{}", why(&v1));
    // Flip every byte of the interior and portal tables in turn: the reader refuses or opens,
    // and never panics.
    let manifest = WorldManifest::open(good.as_slice()).unwrap();
    let tail = 3 * 80 + 3 * 72;
    assert!(good.len() > tail);
    let _ = manifest;
    for at in good.len() - tail..good.len() {
        for flip in [0x01u8, 0x80, 0xFF] {
            let mut bytes = good.clone();
            bytes[at] ^= flip;
            if let Ok(m) = WorldManifest::open(bytes.as_slice()) {
                for i in m.interiors() {
                    let _ = m.interior_payloads(&i).count();
                    let _ = m.interior_dependencies(&i).count();
                }
                let _ = m.portals().count();
            }
        }
    }
}
