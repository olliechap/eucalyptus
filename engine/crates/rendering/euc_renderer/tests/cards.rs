//! GPU tests of the card batch (REND-64) and of rewritten meshes (REND-65). Each returns early
//! with no adapter.

mod common;

use common::Capture;
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::{
    Card, CardAtlas, CardAtlasId, CardFacing, CardFeature, Cards, InstanceDesc, MaterialParams,
    MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at3(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(euc_math::DVec3::new(x, y, z))
}

struct Rig {
    r: Renderer,
    capture: Capture,
    cards: Cards,
    atlas: CardAtlasId,
}

impl Rig {
    /// A 2x1 atlas: a white cell, then a green one.
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CardFeature::new();
        let cards = feature.cards();
        r.add_feature(Box::new(feature)).unwrap();
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).unwrap();
        let rgba = (0..32)
            .flat_map(|i| {
                if i % 8 < 4 {
                    [255; 4]
                } else {
                    [0, 255, 0, 255]
                }
            })
            .collect();
        let atlas = cards.add_atlas(CardAtlas::new(8, 4, rgba, 2, 1)).unwrap();
        Some(Self {
            r,
            capture,
            cards,
            atlas,
        })
    }

    /// The HDR frame seen from 4 m back along +Z.
    fn frame(&mut self) -> Vec<[f32; 4]> {
        let view = View::perspective(
            ViewId(0),
            at3(0.0, 0.0, 4.0),
            60f32.to_radians(),
            SIZE,
            SIZE,
        );
        self.r.render_and_capture(&[view], ViewId(0)).unwrap();
        self.r.device().wait_idle().unwrap();
        self.capture.read(self.r.device(), ViewId(0)).hdr()
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(CardFeature::NAME)
            .into_iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| v)
    }

    fn cube(&mut self, z: f64) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let mut desc = InstanceDesc::new(geometry, at3(0.0, 0.0, z));
        desc.material = scene.add_material(MaterialParams::default());
        scene.spawn(desc).unwrap();
    }
}

fn at(x: u32, y: u32) -> usize {
    (y * SIZE + x) as usize
}

const MIDDLE: (u32, u32) = (SIZE / 2, SIZE / 2);

fn card(z: f64) -> Card {
    Card::new(at3(0.0, 0.0, z), [1.0, 1.0])
}

fn close(a: [f32; 4], b: [f32; 3]) -> bool {
    (0..3).all(|c| (a[c] - b[c]).abs() <= 0.01 + 0.01 * b[c].abs())
}

#[test]
fn a_card_shows_its_cell_and_colour_at_its_place() {
    let Some(mut rig) = Rig::new() else { return };
    let empty = rig.frame();
    let green = Card {
        cell: 1,
        color: [1.0, 3.0, 1.0, 1.0],
        ..card(0.0)
    };
    rig.cards.set(rig.atlas, &[green]);
    let frame = rig.frame();
    let middle = at(MIDDLE.0, MIDDLE.1);
    assert!(close(frame[middle], [0.0, 3.0, 0.0]), "{:?}", frame[middle]);
    // One metre at 4 m in a 60 degree view of 64 pixels is 13.9 pixels.
    let covered = (0..frame.len()).filter(|&i| frame[i] != empty[i]).count();
    assert!((169..=225).contains(&covered), "{covered}");
    // It stays until set again.
    assert_eq!(rig.frame()[middle], frame[middle]);
    rig.cards.set(rig.atlas, &[]);
    assert_eq!(rig.frame(), empty);
}

#[test]
fn additive_adds_and_blended_covers_far_to_near() {
    let Some(mut rig) = Rig::new() else { return };
    let empty = rig.frame()[at(MIDDLE.0, MIDDLE.1)];
    let glow = Card {
        color: [2.0, 1.0, 0.5, 0.5],
        additive: true,
        ..card(1.0)
    };
    rig.cards.set(rig.atlas, &[glow]);
    let lit = rig.frame()[at(MIDDLE.0, MIDDLE.1)];
    let want = [empty[0] + 1.0, empty[1] + 0.5, empty[2] + 0.25];
    assert!(close(lit, want), "{lit:?} against {want:?}");
    // Listed near first; drawn far first.
    let red = Card {
        color: [1.0, 0.0, 0.0, 0.5],
        ..card(1.0)
    };
    let blue = Card {
        color: [0.0, 0.0, 1.0, 1.0],
        ..card(0.0)
    };
    rig.cards.set(rig.atlas, &[red, blue]);
    let both = rig.frame()[at(MIDDLE.0, MIDDLE.1)];
    assert!(close(both, [0.5, 0.0, 0.5]), "{both:?}");
}

#[test]
fn depth_hides_a_card_unless_it_asks_not_to() {
    let Some(mut rig) = Rig::new() else { return };
    rig.cube(1.0);
    let bare = rig.frame()[at(MIDDLE.0, MIDDLE.1)];
    let behind = Card {
        color: [0.0, 5.0, 0.0, 1.0],
        ..card(0.0)
    };
    rig.cards.set(rig.atlas, &[behind]);
    assert_eq!(rig.frame()[at(MIDDLE.0, MIDDLE.1)], bare);
    let on_top = Card {
        depth_test: false,
        ..behind
    };
    rig.cards.set(rig.atlas, &[on_top]);
    let seen = rig.frame()[at(MIDDLE.0, MIDDLE.1)];
    assert!(close(seen, [0.0, 5.0, 0.0]), "{seen:?}");
}

#[test]
fn turn_and_facing_place_the_corners() {
    let Some(mut rig) = Rig::new() else { return };
    let empty = rig.frame();
    // Pixels a long card covers along the middle row and the middle column.
    let mut spans = |card: Card| {
        rig.cards.set(rig.atlas, &[card]);
        let f = rig.frame();
        let row = (0..SIZE)
            .filter(|&x| f[at(x, MIDDLE.1)] != empty[at(x, MIDDLE.1)])
            .count();
        let column = (0..SIZE)
            .filter(|&y| f[at(MIDDLE.0, y)] != empty[at(MIDDLE.0, y)])
            .count();
        (row, column)
    };
    let tall = Card {
        size: [0.25, 2.0],
        color: [9.0; 4],
        ..card(0.0)
    };
    let upright = spans(tall);
    assert!(upright.0 <= 5 && upright.1 >= 26, "{upright:?}");
    let on_side = spans(Card {
        turn: std::f32::consts::FRAC_PI_2,
        ..tall
    });
    assert!(on_side.0 >= 26 && on_side.1 <= 5, "{on_side:?}");
    let along = spans(Card {
        facing: CardFacing::Along(Vec3::new(3.0, 0.0, 0.0)),
        ..tall
    });
    assert!(along.0 >= 26 && along.1 <= 5, "{along:?}");
    // Turned flat, a fixed card is edge on.
    let flat = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
    let edge = spans(Card {
        facing: CardFacing::Fixed(flat),
        ..tall
    });
    assert!(edge.1 <= 1, "{edge:?}");
}

#[test]
fn two_thousand_cards_share_a_draw() {
    let Some(mut rig) = Rig::new() else { return };
    let list: Vec<Card> = (0..2000)
        .map(|i| {
            let f = f64::from(i);
            Card {
                position: at3((f * 0.37).sin(), (f * 0.73).cos(), (f * 0.11).sin()),
                cell: i % 2,
                additive: i % 3 == 0,
                ..Card::new(WorldPos::default(), [0.05, 0.05])
            }
        })
        .collect();
    rig.cards.set(rig.atlas, &list);
    rig.frame();
    assert_eq!(rig.counter("cards"), 2000);
    assert_eq!(rig.counter("draws"), 1);
}

#[test]
fn a_rewritten_mesh_draws_its_new_shape_and_bounds() {
    let Some(mut rig) = Rig::new() else { return };
    let device = rig.r.device().clone();
    let scene = rig.r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.1))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let mut desc = InstanceDesc::new(geometry, WorldPos::default());
    desc.material = scene.add_material(MaterialParams::default());
    let id = scene.spawn(desc).unwrap();
    let covered = |rig: &mut Rig| {
        rig.frame();
        let ids = rig.capture.read(rig.r.device(), ViewId(0)).ids();
        ids.iter().filter(|&&i| i != ids[0]).count()
    };
    let small = covered(&mut rig);
    // Stretched out of its old bounds to the right.
    let mut long = MeshData::cube(0.1);
    for p in &mut long.positions {
        p[0] = if p[0] > 0.0 { 1.5 } else { 1.0 };
    }
    let scene = rig.r.scene_mut();
    scene.update_mesh(&device, mesh, &long).unwrap();
    let (centre, radius) = scene.bounds(id).unwrap();
    assert!((centre.x - 1.25).abs() < 1e-5 && radius < 0.3);
    let moved = covered(&mut rig);
    assert!(moved > small, "{moved} against {small}");
    // Another vertex count is another mesh.
    let plane = MeshData::plane(1.0, 1.0);
    assert!(rig
        .r
        .scene_mut()
        .update_mesh(&device, mesh, &plane)
        .is_err());
}
