//! GAME-70: shooter feel on a rig. Each option alone, at any frame rate, out of walls, and none
//! of it in the rig's look.

use std::sync::Arc;

use euc_gameplay_camera::*;
use euc_math::{Vec3, WorldPos};
use euc_physics::{
    BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, PhysicsWorldDesc, QueryFilter, SceneQuery,
    ShapeRef,
};

/// Nothing at all, or a slab whose underside is `ceiling` metres up.
fn scene(ceiling: Option<f32>) -> (PhysicsWorld, Arc<SceneQuery>) {
    let mut physics = PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    if let Some(y) = ceiling {
        let at = WorldPos::ORIGIN.offset(Vec3::new(0.0, y + 0.5, 0.0));
        let body = physics
            .create_body(&BodyDesc::new(BodyKind::Static, at))
            .unwrap();
        let slab = ShapeRef::cuboid(Vec3::new(20.0, 0.5, 20.0));
        physics
            .attach_collider(body, &ColliderDesc::new(slab))
            .unwrap();
    }
    let query = physics.query();
    (physics, query)
}

fn pose(feet_y: f32) -> CameraPose {
    CameraPose {
        shoulder: WorldPos::ORIGIN.offset(Vec3::new(0.55, feet_y + 1.6, 0.0)),
        eye: WorldPos::ORIGIN.offset(Vec3::new(0.0, feet_y + 1.65, 0.0)),
        yaw: 0.3,
        pitch: -0.2,
        aim: 0.0,
    }
}

fn walking(feet_y: f32) -> CameraMotion {
    CameraMotion {
        feet_y: f64::from(feet_y),
        velocity: Vec3::ZERO,
        grounded: true,
    }
}

fn frame(dt: f32, motion: CameraMotion) -> CameraFrame {
    CameraFrame {
        dt,
        motion: Some(motion),
        ..CameraFrame::default()
    }
}

fn rig(feel: CameraFeel) -> CameraRig {
    let mut rig = CameraRig::first_person();
    rig.params.rotation_lag = 0.0;
    rig.params.feel = feel;
    rig
}

fn update(rig: &mut CameraRig, query: &SceneQuery, feet_y: f32, frame: &CameraFrame) -> CameraView {
    rig.update_frame(query, &QueryFilter::default(), &pose(feet_y), frame)
}

fn y(view: &CameraView) -> f32 {
    view.position.relative_to(WorldPos::ORIGIN).y
}

/// How far the view is turned up from the rig's own look, radians.
fn turned_up(view: &CameraView, still: &CameraView) -> f32 {
    let up = |v: &CameraView| v.rotation.rotate(Vec3::new(0.0, 0.0, -1.0)).y.asin();
    up(view) - up(still)
}

#[test]
fn a_rig_with_no_feel_ignores_motion_kicks_and_the_screen() {
    let (_p, q) = scene(None);
    for start in [CameraRig::default(), CameraRig::first_person()] {
        let (mut plain, mut told) = (start.clone(), start);
        for i in 0..60 {
            let feet = (i / 10) as f32 * 0.2;
            let motion = CameraMotion {
                velocity: Vec3::new(9.0, -8.0, 0.0),
                grounded: i % 7 > 2,
                ..walking(feet)
            };
            told.kick(Kick {
                pitch_deg: 3.0,
                yaw_deg: 1.0,
                back_m: 0.1,
            });
            let all = CameraFrame {
                aspect: Some(0.5),
                ..frame(1.0 / 60.0, motion)
            };
            let a = plain.update(&q, &QueryFilter::default(), &pose(feet), 1.0 / 60.0);
            let b = update(&mut told, &q, feet, &all);
            assert_eq!(a, b, "frame {i}");
        }
    }
}

#[test]
fn a_step_is_climbed_smoothly_and_a_teleport_is_not() {
    let (_p, q) = scene(None);
    let steps = StepSmoothing::default();
    let mut rig = rig(CameraFeel {
        steps: Some(steps),
        ..CameraFeel::default()
    });
    let dt = 1.0 / 60.0;
    let before = y(&update(&mut rig, &q, 0.0, &frame(dt, walking(0.0))));
    let mut last = before;
    for i in 0..60 {
        let now = y(&update(&mut rig, &q, 0.3, &frame(dt, walking(0.3))));
        assert!(now >= last - 1e-6, "frame {i} went back down");
        assert!(now - last < 0.1, "frame {i} jumped {}", now - last);
        last = now;
    }
    assert!((last - before - 0.3).abs() < 1e-3, "caught up: {last}");
    // Further than a step: followed at once.
    let now = y(&update(&mut rig, &q, 3.0, &frame(dt, walking(3.0))));
    assert!((now - before - 3.0).abs() < 1e-3, "{now}");
}

/// Falls at `speed` and lands; returns the deepest the camera went, and when, over a second.
fn land(rig: &mut CameraRig, q: &SceneQuery, fps: u32, speed: f32, scale: f32) -> (f32, f32) {
    let dt = 1.0 / fps as f32;
    let falling = CameraMotion {
        velocity: Vec3::new(0.0, -speed, 0.0),
        grounded: false,
        ..walking(0.0)
    };
    update(rig, q, 0.0, &frame(dt, falling));
    let (mut deepest, mut at) = (0.0f32, 0.0);
    for i in 0..=fps {
        let landed = CameraFrame {
            motion_scale: scale,
            ..frame(dt, walking(0.0))
        };
        let dip = 1.65 - y(&update(rig, q, 0.0, &landed));
        if dip > deepest {
            (deepest, at) = (dip, i as f32 * dt);
        }
        if i == fps {
            assert!(dip.abs() < 1e-3, "still dipped {dip} after a second");
        }
    }
    (deepest, at)
}

#[test]
fn a_landing_dips_by_its_speed_and_comes_back() {
    let (_p, q) = scene(None);
    let feel = CameraFeel {
        landing: Some(LandingDip::default()),
        ..CameraFeel::default()
    };
    // (8 - 3) m/s at 0.02 m each.
    let (deep, at) = land(&mut rig(feel), &q, 240, 8.0, 1.0);
    assert!((deep - 0.1).abs() < 2e-3, "{deep}");
    assert!((at - 0.07).abs() < 0.01, "{at}");
    // Off a curb it does not dip, a long fall is bounded, and the player's scale is applied.
    assert_eq!(land(&mut rig(feel), &q, 60, 2.0, 1.0).0, 0.0);
    assert!(land(&mut rig(feel), &q, 60, 80.0, 1.0).0 <= 0.2501);
    let half = land(&mut rig(feel), &q, 240, 8.0, 0.5).0;
    assert!((half - 0.05).abs() < 2e-3, "{half}");
    assert_eq!(land(&mut rig(feel), &q, 60, 80.0, 0.0).0, 0.0);
}

#[test]
fn a_kick_turns_the_view_and_not_the_look() {
    let (_p, q) = scene(None);
    let mut kicked = rig(CameraFeel {
        kick: Some(KickFeel::default()),
        ..CameraFeel::default()
    });
    let dt = 1.0 / 240.0;
    let still = update(&mut kicked, &q, 0.0, &frame(dt, walking(0.0)));
    kicked.kick(Kick {
        pitch_deg: 2.0,
        ..Kick::default()
    });
    let mut most = 0.0f32;
    for _ in 0..240 {
        let view = update(&mut kicked, &q, 0.0, &frame(dt, walking(0.0)));
        most = most.max(turned_up(&view, &still));
        assert_eq!((kicked.yaw, kicked.pitch), (0.3, -0.2));
    }
    assert!((most.to_degrees() - 2.0).abs() < 0.05, "{most}");
    assert_eq!(
        update(&mut kicked, &q, 0.0, &frame(dt, walking(0.0))),
        still,
        "back to the look exactly"
    );
    // A long burst stays inside the bound.
    let mut most = 0.0f32;
    for i in 0..480 {
        if i % 12 == 0 {
            kicked.kick(Kick {
                pitch_deg: 8.0,
                yaw_deg: f32::NAN,
                back_m: 0.0,
            });
        }
        let view = update(&mut kicked, &q, 0.0, &frame(dt, walking(0.0)));
        most = most.max(turned_up(&view, &still));
    }
    assert!((5.5..=6.01).contains(&most.to_degrees()), "{most}");
}

#[test]
fn speed_widens_the_view_and_aiming_takes_it_away() {
    let (_p, q) = scene(None);
    let mut rig = rig(CameraFeel {
        speed_fov: Some(SpeedFov::default()),
        ..CameraFeel::default()
    });
    rig.params.aim = Some(AimParams::default());
    let running = CameraMotion {
        // A fall is not speed over the ground.
        velocity: Vec3::new(0.0, -50.0, -20.0),
        ..walking(0.0)
    };
    let first = update(&mut rig, &q, 0.0, &frame(1.0 / 60.0, running));
    assert!(first.fov_deg < 71.0, "eased: {}", first.fov_deg);
    for _ in 0..240 {
        update(&mut rig, &q, 0.0, &frame(1.0 / 60.0, running));
    }
    let wide = update(&mut rig, &q, 0.0, &frame(1.0 / 60.0, running));
    assert!((wide.fov_deg - 78.0).abs() < 1e-3, "{}", wide.fov_deg);
    let aimed = CameraPose {
        aim: 1.0,
        ..pose(0.0)
    };
    let filter = QueryFilter::default();
    let view = rig.update_frame(&q, &filter, &aimed, &frame(1.0 / 60.0, running));
    assert!((view.fov_deg - 55.0).abs() < 1e-3, "{}", view.fov_deg);
}

#[test]
fn a_tall_screen_shows_enough_from_side_to_side() {
    let (_p, q) = scene(None);
    let mut rig = CameraRig::default();
    rig.params.rotation_lag = 0.0;
    rig.params.aim = Some(AimParams::default());
    rig.params.feel.tall_screen = Some(TallScreen::default());
    let mut at = |aspect: f32, aim: f32| {
        let f = CameraFrame {
            aspect: Some(aspect),
            ..CameraFrame::default()
        };
        let pose = CameraPose { aim, ..pose(0.0) };
        let view = rig.update_frame(&q, &QueryFilter::default(), &pose, &f);
        let half = (view.fov_deg.to_radians() * 0.5).tan() * aspect;
        let across = (half.atan() * 2.0).to_degrees();
        let back = view.position.relative_to(pose.shoulder).length();
        (view.fov_deg, across, back)
    };
    let (wide_fov, _, wide_back) = at(16.0 / 9.0, 0.0);
    assert_eq!(wide_fov, 70.0);
    assert!((wide_back - 3.2).abs() < 1e-3);
    let (fov, across, back) = at(9.0 / 16.0, 0.0);
    assert!(fov > 70.0 && fov <= 90.0, "{fov}");
    assert!((across - 50.0).abs() < 0.1, "{across}");
    assert!((back - 4.0).abs() < 1e-3, "{back}");
    // Aiming still zooms, and a sliver of a window stays inside the bound.
    assert!(at(9.0 / 16.0, 1.0).0 < fov);
    assert_eq!(at(0.1, 0.0).0, 90.0);
    assert_eq!(at(f32::NAN, 0.0).0, 70.0);
}

#[test]
fn every_frame_rate_follows_the_same_curve() {
    let (_p, q) = scene(None);
    let run = |fps: u32| {
        let mut rig = rig(CameraFeel::shooter());
        let dt = 1.0 / fps as f32;
        let mut seen = Vec::new();
        for i in 0..fps * 2 {
            // Up a ramp at a metre a second, faster and faster.
            let t = i as f32 * dt;
            let motion = CameraMotion {
                velocity: Vec3::new(0.0, 0.0, -12.0),
                ..walking(t)
            };
            let view = update(&mut rig, &q, t, &frame(dt, motion));
            if i == 0 {
                rig.kick(Kick {
                    pitch_deg: 3.0,
                    yaw_deg: 1.0,
                    back_m: 0.1,
                });
            }
            if (i * 10) % fps == 0 {
                seen.push(view);
            }
        }
        seen
    };
    let (slow, fast) = (run(30), run(240));
    assert_eq!(slow.len(), fast.len());
    for (i, (a, b)) in slow.iter().zip(&fast).enumerate() {
        assert!((y(a) - y(b)).abs() < 1e-3, "{i}: {} {}", y(a), y(b));
        assert!(turned_up(a, b).abs() < 1e-3, "{i}");
        // The first frame's own length is the only difference: it eases in from there.
        assert!(
            (a.fov_deg - b.fov_deg).abs() < 1.0,
            "{i}: {} {}",
            a.fov_deg,
            b.fov_deg
        );
    }
}

#[test]
fn a_ceiling_stops_a_smoothed_step_and_a_cut_drops_everything() {
    let (_p, q) = scene(Some(2.0));
    let mut under = rig(CameraFeel::shooter());
    let dt = 1.0 / 60.0;
    // Down half a metre: the camera would be left 2.1 m up, inside the slab.
    update(&mut under, &q, 0.5, &frame(dt, walking(0.5)));
    let view = update(&mut under, &q, 0.1, &frame(dt, walking(0.1)));
    let radius = under.params.collision_radius;
    assert!(y(&view) <= 2.0 - radius + 1e-3, "{}", y(&view));

    let (_p, q) = scene(None);
    let mut cut = rig(CameraFeel::shooter());
    let still = update(&mut cut, &q, 0.0, &frame(dt, walking(0.0)));
    cut.kick(Kick {
        pitch_deg: 4.0,
        yaw_deg: 2.0,
        back_m: 0.2,
    });
    let moving = CameraMotion {
        velocity: Vec3::new(0.0, 0.0, -9.0),
        ..walking(0.4)
    };
    assert_ne!(update(&mut cut, &q, 0.4, &frame(dt, moving)), still);
    cut.started = false;
    assert_eq!(update(&mut cut, &q, 0.0, &frame(dt, walking(0.0))), still);
}

#[test]
fn feel_is_checked_saved_and_missing_from_old_rigs() {
    let mut params = CameraParams {
        feel: CameraFeel::shooter(),
        ..CameraParams::default()
    };
    assert!(params.validate().is_ok());
    let text = serde_json::to_string(&params).unwrap();
    assert_eq!(serde_json::from_str::<CameraParams>(&text).unwrap(), params);
    let old: CameraParams = serde_json::from_str(r#"{"fov_deg": 80.0}"#).unwrap();
    assert_eq!(old.feel, CameraFeel::default());
    let one: CameraFeel = serde_json::from_str(r#"{"landing": {"max_m": 0.1}}"#).unwrap();
    assert_eq!(one.landing.unwrap().max_m, 0.1);
    assert!(one.kick.is_none());

    params.feel.landing = Some(LandingDip {
        bottom_s: 0.0,
        ..LandingDip::default()
    });
    assert!(params.validate().is_err());
    params.feel = CameraFeel::shooter();
    params.feel.speed_fov = Some(SpeedFov {
        to_mps: 1.0,
        ..SpeedFov::default()
    });
    assert!(params.validate().is_err());
    // Values no one checked still draw a finite view.
    let bad = CameraFeel {
        steps: Some(StepSmoothing {
            time_s: -1.0,
            max_step_m: -1.0,
        }),
        landing: Some(LandingDip {
            bottom_s: 0.0,
            max_m: -1.0,
            ..LandingDip::default()
        }),
        kick: Some(KickFeel {
            peak_s: 0.0,
            max_deg: -1.0,
            max_back_m: f32::NAN,
        }),
        speed_fov: params.feel.speed_fov,
        tall_screen: None,
    };
    let (_p, q) = scene(None);
    let mut rig = rig(bad);
    for i in 0..30 {
        let motion = CameraMotion {
            velocity: Vec3::new(5.0, -9.0, 0.0),
            grounded: i % 4 > 1,
            ..walking(i as f32 * 0.1)
        };
        let view = update(&mut rig, &q, 0.0, &frame(1.0 / 60.0, motion));
        assert!(y(&view).is_finite() && view.fov_deg.is_finite());
    }
}
