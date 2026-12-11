//! REND-51: lighting's per-view state (its view buffers, froxels, captured textures and the
//! forward and volume records) goes with a view the renderer has stopped drawing, and
//! (REND-50) stays through the renderer's grace for a view drawn round-robin. Runs on
//! whatever adapter is present (lavapipe in CI) and returns early without one.

use euc_math::Vec3;
use euc_renderer::{FrameInput, Renderer, ViewId, VIEW_KEEP_FRAMES};

mod common;

use common::*;

/// Two views then one, three times: after the grace the device's live textures and buffers
/// are back at the one-view counts. With `forget_view` emptied, the second view's state stays
/// and the counts climb.
#[test]
fn a_view_no_longer_drawn_frees_its_lighting_state() {
    // A floor and a block under the sky, in the shared rig, which captures the lit HDR,
    // depth, SSR trace and GI source per view, so the captured textures are per-view state too.
    let setup = Setup {
        blocks: vec![
            Block::on_ground(0.0, 0.0, Vec3::new(8.0, 0.1, 8.0), plain()),
            Block::on_ground(0.5, -1.0, Vec3::new(1.0, 1.0, 1.0), plain()),
        ],
        sun: None,
        lamp: None,
        sky: 0.2,
        eye: Vec3::new(0.0, 2.0, 4.0),
        target: Vec3::new(0.0, 0.0, -1.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    };
    let Some(rig) = Rig::new(&setup, base_settings(), 64, None) else {
        return;
    };
    let mut r = rig.r;
    let first = rig.view;
    let mut second = setup.view(48);
    second.id = ViewId(7);
    let frame = |r: &mut Renderer, both: bool| {
        let views = if both {
            vec![first.clone(), second.clone()]
        } else {
            vec![first.clone()]
        };
        r.render(&FrameInput {
            views: &views,
            time: 0.0,
        })
        .expect("frame");
    };
    for _ in 0..=VIEW_KEEP_FRAMES + 1 {
        frame(&mut r, false);
    }
    let one = live(&r);
    for round in 0..3 {
        frame(&mut r, true);
        let both = live(&r);
        assert!(
            both.0 > one.0 && both.1 > one.1,
            "round {round}: two views {both:?} against one {one:?}"
        );
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            frame(&mut r, false);
        }
        assert_eq!(live(&r), one, "round {round}: back to the one-view counts");
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// REND-50: a second view drawn every `VIEW_KEEP_FRAMES` frames (a cube capture one face a
/// frame, split-screen views alternating) keeps its lighting state: once settled, a cycle makes
/// no texture or buffer, where a two-frame grace rebuilt its view buffers, shadow maps and
/// denoiser parameters every cycle.
#[test]
fn a_view_drawn_every_eighth_frame_keeps_its_lighting_state() {
    let setup = Setup {
        blocks: vec![
            Block::on_ground(0.0, 0.0, Vec3::new(8.0, 0.1, 8.0), plain()),
            Block::on_ground(0.5, -1.0, Vec3::new(1.0, 1.0, 1.0), plain()),
        ],
        sun: None,
        lamp: None,
        sky: 0.2,
        eye: Vec3::new(0.0, 2.0, 4.0),
        target: Vec3::new(0.0, 0.0, -1.0),
        fov: 1.0,
        probes: None,
        tilted_floor: None,
        areas: Vec::new(),
        emitters: Vec::new(),
    };
    let Some(rig) = Rig::new(&setup, base_settings(), 64, None) else {
        return;
    };
    let mut r = rig.r;
    let first = rig.view;
    let mut second = setup.view(48);
    second.id = ViewId(7);
    let cycle = |r: &mut Renderer| {
        for i in 0..VIEW_KEEP_FRAMES {
            let views = if i == 0 {
                vec![first.clone(), second.clone()]
            } else {
                vec![first.clone()]
            };
            r.render(&FrameInput {
                views: &views,
                time: 0.0,
            })
            .expect("frame");
        }
    };
    for _ in 0..2 {
        cycle(&mut r);
    }
    let settled = live(&r);
    let made = created(&r);
    for round in 0..3 {
        cycle(&mut r);
        assert_eq!(live(&r), settled, "round {round}: the same live counts");
        assert_eq!(created(&r), made, "round {round}: nothing new was made");
    }
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// Live textures and buffers once the GPU is idle and freed handles are gone.
fn live(r: &Renderer) -> (u32, u32) {
    let device = r.device();
    device.wait_idle().expect("idle");
    device.collect_garbage();
    let m = device.memory_report();
    (m.textures, m.buffers)
}

/// Textures and buffers the device has made so far.
fn created(r: &Renderer) -> (u64, u64) {
    let m = r.device().memory_report();
    (m.textures_created, m.buffers_created)
}
