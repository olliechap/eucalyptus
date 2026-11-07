use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6, PI};
use std::sync::Mutex;

use euc_math::{det, Vec2, Vec3};

use crate::{IsoCamera, IsoProjection};

/// Held by tests that read results whose bits depend on the process-wide strict mode.
pub(crate) static STRICT: Mutex<()> = Mutex::new(());

fn views() -> Vec<IsoProjection> {
    let mut out = Vec::new();
    for yaw_step in 0..8 {
        for pitch in [0.2, FRAC_PI_6, 0.6, FRAC_PI_4, 1.2, FRAC_PI_2] {
            out.push(IsoProjection {
                yaw: yaw_step as f32 * PI / 4.0 + 0.1,
                pitch,
                pixels_per_metre: 16.0,
                origin: Vec2::new(240.0, 135.0),
            });
        }
    }
    out
}

fn points() -> Vec<Vec3> {
    let mut out = Vec::new();
    for i in -3..=3 {
        for j in -3..=3 {
            out.push(Vec3::new(
                i as f32 * 3.7,
                j as f32 * 2.3,
                (i + j) as f32 * 0.4,
            ));
        }
    }
    out
}

#[test]
fn screen_to_plane_inverts_world_to_screen_within_a_pixel() {
    for proj in views() {
        for p in points() {
            let px = proj.world_to_screen(p);
            let back = proj.screen_to_plane(px, p.z);
            let err = (back - Vec2::new(p.x, p.y)).length() * proj.pixels_per_metre;
            assert!(err < 1.0, "{proj:?} {p:?} -> {back:?}, {err} px");
        }
    }
}

#[test]
fn dimetric_preset_draws_tiles_two_to_one() {
    let proj = IsoProjection::dimetric_2to1(32.0);
    // A ground tile's diamond: corners along +x and +y.
    let o = proj.world_to_screen(Vec3::ZERO);
    let ax = proj.world_to_screen(Vec3::new(1.0, 0.0, 0.0)) - o;
    let ay = proj.world_to_screen(Vec3::new(0.0, 1.0, 0.0)) - o;
    for a in [ax, ay] {
        assert!((a.x.abs() - 2.0 * a.y.abs()).abs() < 1e-3, "{a:?}");
    }
    let width = (ax.x - ay.x).abs();
    let height = (ax.y + ay.y).abs();
    assert!((width - 2.0 * height).abs() < 1e-3, "{width} x {height}");
    // Up is straight up the screen.
    let up = proj.world_to_screen(Vec3::new(0.0, 0.0, 1.0)) - o;
    assert!(up.x.abs() < 1e-4 && up.y < 0.0, "{up:?}");
}

#[test]
fn top_down_matches_the_top_down_crates() {
    let proj = IsoProjection::top_down(10.0);
    let px = proj.world_to_screen(Vec3::new(1.5, 2.0, 7.0));
    assert!((px - Vec2::new(15.0, 20.0)).length() < 1e-4, "{px:?}");
}

#[test]
fn ray_through_the_cursor_at_a_height_passes_through_it() {
    for proj in views() {
        for height in [0.0, 0.8, 1.6, -0.5] {
            for (x, y) in [(0.0, 0.0), (17.5, 230.25), (479.0, 269.0), (240.5, 135.5)] {
                let cursor = Vec2::new(x, y);
                let ground = proj.screen_to_plane(cursor, height);
                let hit = proj.world_to_screen(Vec3::new(ground.x, ground.y, height));
                assert!(
                    (hit - cursor).length() < 0.5,
                    "{proj:?} {cursor:?} -> {hit:?}"
                );
            }
        }
    }
}

#[test]
fn depth_is_larger_nearer_the_camera() {
    for proj in views() {
        let toward = proj.basis().toward_camera();
        for p in points() {
            let near = p + toward * 0.5;
            assert!(proj.depth(near) > proj.depth(p));
            // Moving toward the camera does not move the pixel.
            let a = proj.world_to_screen(p);
            let b = proj.world_to_screen(near);
            assert!((a - b).length() < 1e-3, "{a:?} {b:?}");
        }
    }
}

#[test]
fn strict_mode_gives_pinned_bits() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let was = det::is_strict();
    det::set_strict(true);
    let proj = IsoProjection {
        yaw: 0.7,
        pitch: 0.55,
        pixels_per_metre: 24.0,
        origin: Vec2::new(100.0, 50.0),
    };
    let run = || {
        let s = proj.world_to_screen(Vec3::new(3.25, -1.5, 0.75));
        let g = proj.screen_to_plane(Vec2::new(123.0, 77.0), 1.25);
        let d = proj.depth(Vec3::new(3.25, -1.5, 0.75));
        [s.x, s.y, g.x, g.y, d].map(f32::to_bits)
    };
    let first = run();
    let soft = {
        let (cy, sy) = (det::soft::cos(0.7), det::soft::sin(0.7));
        let (cp, sp) = (det::soft::cos(0.55), det::soft::sin(0.55));
        let (x, y, z) = (3.25f32, -1.5f32, 0.75f32);
        let v = sy * x + cy * y;
        [
            (100.0 + (cy * x - sy * y) * 24.0).to_bits(),
            (50.0 + (v * sp - z * cp) * 24.0).to_bits(),
            (v * cp + z * sp).to_bits(),
        ]
    };
    det::set_strict(was);
    assert_eq!(first, run_again(proj));
    assert_eq!([first[0], first[1], first[4]], soft);

    fn run_again(proj: IsoProjection) -> [u32; 5] {
        let was = det::is_strict();
        det::set_strict(true);
        let s = proj.world_to_screen(Vec3::new(3.25, -1.5, 0.75));
        let g = proj.screen_to_plane(Vec2::new(123.0, 77.0), 1.25);
        let d = proj.depth(Vec3::new(3.25, -1.5, 0.75));
        det::set_strict(was);
        [s.x, s.y, g.x, g.y, d].map(f32::to_bits)
    }
}

#[test]
fn camera_follows_a_target_in_screen_pixels() {
    use euc_gameplay_topdown::FollowCamera2d;
    let mut cam = IsoCamera::new(IsoProjection::dimetric_2to1(16.0), Vec2::new(480.0, 270.0));
    let mut follow = FollowCamera2d {
        center: Vec2::ZERO,
        dead_zone: Vec2::new(8.0, 8.0),
        smoothing: 0.0,
        view: cam.view,
        bounds: None,
    };
    let target = Vec3::new(10.0, -4.0, 1.0);
    for _ in 0..3 {
        follow.update(cam.target_px(target), 1.0 / 60.0);
        cam.look_at_px(follow.center);
    }
    let proj = cam.view_projection();
    // The target sits inside the dead zone around the view's centre, on whole-pixel origins.
    let on_screen = proj.world_to_screen(target);
    let off = on_screen - cam.view * 0.5;
    assert!(off.x.abs() <= 9.0 && off.y.abs() <= 9.0, "{off:?}");
    assert_eq!(proj.origin.x.fract(), 0.0);
    assert_eq!(proj.origin.y.fract(), 0.0);
    // Picking through the camera finds the target again.
    let ground = proj.screen_to_plane(on_screen, target.z);
    assert!((ground - Vec2::new(target.x, target.y)).length() < 1.0 / 16.0);
    let [x, y] = cam.origin_px();
    assert_eq!((x as f32, y as f32), (-proj.origin.x, -proj.origin.y));
}
