//! GPU test of the lens shift through every light path. Returns early with no adapter.

mod common;

use common::{at, base_settings, Block, Rig, Setup};
use euc_lighting::LightDesc;
use euc_math::Vec3;

/// The lens shift moves the picture and nothing else (REND-66): a pixel sees what the pixel a
/// quarter of the screen to its left sees unshifted, with a sun's cascades, a lamp's shadow and
/// the froxels that find it all following.
#[test]
fn a_shifted_lens_shows_the_same_scene_beside_itself() {
    let setup = Setup {
        eye: Vec3::new(0.0, 2.0, 6.0),
        target: Vec3::new(0.0, 0.5, 0.0),
        fov: 0.9,
        sky: 0.2,
        sun: Some(LightDesc::directional(Vec3::new(-0.4, -1.0, -0.3), 4.0)),
        lamp: Some(LightDesc::point(at(Vec3::new(1.0, 1.5, 1.0)), 60.0, 8.0)),
        blocks: vec![
            Block::on_ground(0.0, 0.0, Vec3::new(20.0, 0.1, 20.0), common::plain()),
            Block::on_ground(-1.0, 0.0, Vec3::new(1.0, 1.5, 1.0), common::plain()),
            Block::on_ground(1.5, -0.5, Vec3::new(0.8, 1.0, 0.8), common::plain()),
        ],
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    };
    let Some(mut rig) = Rig::new(&setup, base_settings(), 96, None) else {
        return;
    };
    let plain = rig.shoot(2, 1);
    rig.view.lens_shift = [0.25, -0.125];
    let moved = rig.shoot(2, 1);
    let (dx, dy) = (24, 12);
    let (mut wrong, mut lit) = (0, 0);
    for y in dy..96 {
        for x in 0..96 - dx {
            let (a, b) = (
                plain.hdr[plain.at(x, y)],
                moved.hdr[moved.at(x + dx, y - dy)],
            );
            lit += usize::from(a[0] > 0.3);
            wrong += usize::from((0..3).any(|c| (a[c] - b[c]).abs() > 0.02 + 0.03 * a[c]));
        }
    }
    assert!(lit > 1000, "{lit}");
    // Shadow edges are filtered with noise that stays with the screen's pixels.
    assert!(wrong < 200, "{wrong} of 6048 pixels differ");
}
