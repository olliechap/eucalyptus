use euc_math::{Vec2, Vec3};
use euc_reflect::settings::SettingValue;

use crate::frame_tests::hash;
use crate::tests::STRICT;
use crate::{
    Draw, EdgeStyle, IsoFrame, IsoProjection, IsoShading, Paint, Palette, Prim, Ramp, Sun,
    EDGE_OUTLINES,
};

const W: u32 = 128;
const H: u32 = 96;

/// The sun low behind the scene, so shadows fall toward the camera.
fn low_sun() -> Sun {
    Sun {
        direction: Vec3::new(-0.5, -0.5, 0.5),
        ambient: 0.25,
        ..Sun::default()
    }
}

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(64.0, 56.0),
        ..IsoProjection::dimetric_2to1(10.0)
    }
}

fn scene() -> Vec<Draw<'static>> {
    let ramp = Paint::Ramp(0);
    vec![
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.25),
                half: Vec3::new(5.0, 5.0, 0.25),
                yaw: 0.0,
            },
            ramp,
        ),
        // A tower.
        Draw::new(
            Prim::Box {
                center: Vec3::new(-1.0, -1.0, 1.25),
                half: Vec3::new(0.5, 0.5, 1.25),
                yaw: 0.0,
            },
            ramp,
        ),
        // A low block in the tower's shadow.
        Draw::new(
            Prim::Box {
                center: Vec3::new(0.5, 0.5, 0.2),
                half: Vec3::new(0.3, 0.3, 0.2),
                yaw: 0.0,
            },
            ramp,
        ),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(2.0, -2.0, 0.6),
                radius: 0.6,
            },
            ramp,
        ),
    ]
}

fn palette() -> Palette {
    let mut p = Palette::default();
    p.add(Ramp::generate([150, 130, 110, 255], 5, 0.4));
    p
}

fn texel_at(frame: &IsoFrame, p: Vec3) -> &crate::Texel {
    let s = proj().world_to_screen(p);
    frame.texel(s.x as u32, s.y as u32).unwrap()
}

#[test]
fn the_tower_shadows_the_ground_and_the_block() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let draws = scene();
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    frame.shadows(&proj(), &low_sun(), &draws);
    // Along the shadow from the tower's foot toward the camera, past the block.
    let d = low_sun().direction.normalize_or_zero();
    let away = Vec3::new(-d.x, -d.y, 0.0).normalize_or_zero();
    let on_ground = Vec3::new(-1.0, -1.0, 0.0) + away * 3.2 + Vec3::new(0.3, -0.3, 0.0);
    assert!(texel_at(&frame, on_ground).shadowed, "{on_ground:?}");
    // Open ground to the side is lit.
    assert!(!texel_at(&frame, Vec3::new(3.0, 1.0, 0.0)).shadowed);
    // The block's top lies in the shadow too: a shadow on another primitive.
    assert!(texel_at(&frame, Vec3::new(0.5, 0.5, 0.4)).shadowed);
    // The tower's sunlit top is not.
    assert!(!texel_at(&frame, Vec3::new(-1.0, -1.0, 2.5)).shadowed);
    // A sun at the horizon casts nothing.
    let mut flat = IsoFrame::new(W, H);
    flat.draw(&proj(), &draws);
    flat.shadows(
        &proj(),
        &Sun {
            direction: Vec3::new(1.0, 0.0, 0.0),
            ambient: 0.2,
            ..Sun::default()
        },
        &draws,
    );
    assert!(flat.texels().iter().all(|t| !t.shadowed));
}

#[test]
fn edges_outline_silhouettes_and_light_top_rims() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = IsoProjection {
        origin: Vec2::new(16.0, 16.0),
        ..IsoProjection::top_down(10.0)
    };
    let draw = |shading: IsoShading| {
        let mut frame = IsoFrame::new(32, 32);
        frame.draw(
            &proj,
            &[Draw::new(
                Prim::Sphere {
                    center: Vec3::ZERO,
                    radius: 1.0,
                },
                Paint::Flat([100, 100, 100, 255]),
            )],
        );
        frame.edges(&shading, &EdgeStyle::default());
        frame
    };
    let style = EdgeStyle::default();
    let on = draw(IsoShading::default());
    // The disc spans x 6 to 25 on row 16: its ends are outlined, its middle is not.
    let row: Vec<[u8; 4]> = (0..32).map(|x| on.texel(x, 16).unwrap().color).collect();
    assert_eq!(row[6], style.outline);
    assert_eq!(row[25], style.outline);
    assert_eq!(row[16], [100, 100, 100, 255]);
    // The top edge is a rim.
    assert_eq!(on.texel(16, 6).unwrap().color, style.rim);
    assert_eq!(on.texel(16, 25).unwrap().color, style.outline);
    let mut off = IsoShading::default();
    assert!(off.apply_setting(EDGE_OUTLINES, &SettingValue::Bool(false)));
    let plain = draw(off);
    assert!(plain
        .texels()
        .iter()
        .all(|t| t.is_empty() || t.color == [100, 100, 100, 255]));
}

#[test]
fn ambient_occlusion_darkens_the_foot_of_a_wall_not_open_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let draws = scene();
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &draws);
    frame.ambient_occlusion(&proj(), 3, 1.0);
    // In front of the tower (toward the camera, +x +y), at its foot.
    let foot = texel_at(&frame, Vec3::new(-0.4, -0.4, 0.0)).occlusion;
    let open = texel_at(&frame, Vec3::new(3.0, 1.5, 0.0)).occlusion;
    assert!(foot > 20, "{foot}");
    assert_eq!(open, 0);
    // The tower's flat top is open too.
    assert_eq!(texel_at(&frame, Vec3::new(-1.0, -1.0, 2.5)).occlusion, 0);
}

#[test]
fn each_pass_on_and_off_matches_its_hash_golden() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let was = euc_math::det::is_strict();
    euc_math::det::set_strict(true);
    let draws = scene();
    let palette = palette();
    let run = |shadows: bool, edges: bool, ao: bool| {
        let mut frame = IsoFrame::new(W, H);
        frame.draw(&proj(), &draws);
        if shadows {
            frame.shadows(&proj(), &low_sun(), &draws);
        }
        if ao {
            frame.ambient_occlusion(&proj(), 3, 1.0);
        }
        let shading = IsoShading {
            edge_outlines: edges,
            ..IsoShading::default()
        };
        frame.shade(&proj(), &palette, &low_sun(), &shading);
        frame.edges(&shading, &EdgeStyle::default());
        hash(&frame)
    };
    let got = [
        run(false, false, false),
        run(true, false, false),
        run(false, true, false),
        run(false, false, true),
        run(true, true, true),
    ];
    euc_math::det::set_strict(was);
    let mut distinct = got.to_vec();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{got:x?}");
    assert_eq!(
        got,
        [
            0x2ef1d62e86df726f,
            0x73620516f4a4a52,
            0xf52fecde0c3eefea,
            0x19bb6160927769b2,
            0xe5eed29f48262309
        ],
        "{got:#x?}"
    );
}
