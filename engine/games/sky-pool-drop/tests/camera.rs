//! The camera keeps Troy framed where the crane crowds it.

use mer_gameplay::MemorySaveStorage;
use mer_math::DVec3;
use sky_pool_drop::bot::Bot;
use sky_pool_drop::camera::Framing;
use sky_pool_drop::round::{Phase, Round};
use sky_pool_drop::session::{Session, SessionDesc, Start};

/// The follow camera's distance from Troy's pivot, in metres.
fn boom(s: &Session) -> Option<f64> {
    let feet = s.feet().0;
    let pivot = DVec3::new(feet.x, feet.y + 1.6, feet.z);
    let c = s.camera_view()?.position.0;
    Some(((c.x - pivot.x).powi(2) + (c.y - pivot.y).powi(2) + (c.z - pivot.z).powi(2)).sqrt())
}

/// From the top of the tier one and tier two ladders the walk heads east, with the mast's
/// lattice behind Troy. The camera passes through the lattice, so it never pops in against the
/// mast's outline and into Troy's back.
#[test]
fn the_camera_holds_its_distance_from_the_top_of_the_ladder_onto_the_tie_in() {
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::default(),
    )
    .unwrap();
    for round in [Round::TierOne, Round::TierTwo] {
        s.start_round(round, Start::Hoist).unwrap();
        let mut bot = Bot::new(round, Start::Hoist);
        let mut closest = f64::MAX;
        let mut walked = 0;
        let mut jumped = false;
        for _ in 0..60 * 120 {
            let input = bot.act(&s);
            s.step(input);
            jumped |= s.phase == Phase::Falling;
            // From the checkpoint to the far end of the tie-in, with the mast behind Troy.
            let on_tie_in = s.feet().0.x < 12.0;
            if s.checkpoint_reached && s.phase == Phase::Walking && !jumped && on_tie_in {
                walked += 1;
                closest = closest.min(boom(&s).unwrap());
            }
            if s.phase == Phase::Over {
                break;
            }
        }
        // The round lands, so the next one unlocks.
        assert_eq!(s.phase, Phase::Over, "{round:?} did not finish");
        assert!(
            walked > 60,
            "{round:?}: the bot never walked from the checkpoint"
        );
        assert!(
            closest > 3.0,
            "{round:?}: the camera came within {closest:.2} m"
        );
    }
}

/// Whether `point` is inside a view's frustum, `margin` short of its edges, for a 16:9 frame.
fn in_view(view: &mer_gameplay::CameraView, point: DVec3, margin: f32) -> bool {
    let c = view.position.0;
    let rel = mer_math::Vec3::new(
        (point.x - c.x) as f32,
        (point.y - c.y) as f32,
        (point.z - c.z) as f32,
    );
    let r = view.rotation;
    let inv = mer_math::Quat {
        w: r.w,
        x: -r.x,
        y: -r.y,
        z: -r.z,
    };
    let local = inv.rotate(rel);
    if local.z >= 0.0 {
        return false;
    }
    let half_v = (view.fov_deg.to_radians() * 0.5).tan() * (1.0 - margin);
    let half_h = half_v * 16.0 / 9.0;
    (local.y / -local.z).abs() <= half_v && (local.x / -local.z).abs() <= half_h
}

/// At every round's jump spot the camera rises and pulls out: Troy and the pool are both in
/// frame and the camera is well clear of him, even with the lift core right behind the tier
/// one grating.
#[test]
fn the_jump_spot_frames_troy_and_the_pool_in_every_round() {
    let mut s = Session::new(
        SessionDesc::shipped(0, 7).unwrap(),
        MemorySaveStorage::default(),
    )
    .unwrap();
    let pool = s.scene.marker("pool.centre").unwrap().pos;
    let pool = DVec3::new(pool[0], pool[1], pool[2]);
    for round in Round::ALL {
        s.start_round(round, Start::Hoist).unwrap();
        let mut bot = Bot::new(round, Start::Hoist);
        let (mut settled, mut checked, mut closest) = (0, 0, f64::MAX);
        let mut jumped = false;
        for _ in 0..60 * 120 {
            let input = bot.act(&s);
            s.step(input);
            jumped |= s.phase == Phase::Falling;
            if !jumped && s.camera.framing == Framing::Jump {
                settled += 1;
                // After the 0.6 s blend into the framing.
                if settled > 40 {
                    let view = s.camera_view().unwrap();
                    let feet = s.feet().0;
                    let chest = DVec3::new(feet.x, feet.y + 1.0, feet.z);
                    assert!(
                        in_view(&view, chest, 0.05),
                        "{round:?}: Troy is out of frame"
                    );
                    assert!(
                        in_view(&view, pool, 0.05),
                        "{round:?}: the pool is out of frame"
                    );
                    closest = closest.min(boom(&s).unwrap());
                    checked += 1;
                }
            } else {
                settled = 0;
            }
            if s.phase == Phase::Over {
                break;
            }
        }
        assert_eq!(s.phase, Phase::Over, "{round:?} did not finish");
        assert!(
            checked > 10,
            "{round:?}: the jump framing settled for {checked} ticks"
        );
        assert!(
            closest > 2.0,
            "{round:?}: the camera came within {closest:.2} m"
        );
        println!("{round:?}: {checked} ticks at the jump spot, closest {closest:.2} m");
    }
}
