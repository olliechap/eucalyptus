//! Fading by view (REND-59) and joined shapes (REND-60) on whatever adapter is present
//! (lavapipe in CI). The fade is checked pixel by pixel against its CPU twin,
//! [`ViewFade::share`]. Each test returns early when there is no adapter.

mod common;

use common::{Capture, Frame};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialParams, MeshData, MeshJoiner, PipelineKind,
    Projection, Renderer, RendererDesc, RendererSettings, SightFade, View, ViewFade, ViewId,
    FLAG_CAST_SHADOW, FLAG_NEAR_FADE, FLAG_SIGHT_FADE, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::Device;

const SIZE: u32 = 96;
/// A corner of the world where f32 positions would be off by centimetres.
const FAR: f64 = 200_000.0;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(FAR + x, y, z))
}

struct Rig {
    r: Renderer,
    capture: Capture,
    wall: InstanceId,
}

impl Rig {
    /// A long wall crossing the view at a slant, from beside the camera into the distance, and
    /// a 1 m box behind it.
    fn new(pipeline: PipelineKind) -> Option<Self> {
        let device = Device::headless_for_test()?;
        if pipeline == PipelineKind::VisBuffer && !device.caps().gpu_driven() {
            return None;
        }
        let desc = RendererDesc {
            settings: RendererSettings {
                pipeline,
                ..RendererSettings::default()
            },
            ..RendererDesc::default()
        };
        let mut r = Renderer::new(&device, desc).expect("renderer");
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).unwrap();
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let cube = scene.meshes_mut().single(mesh).unwrap();
        let mut wall = InstanceDesc::new(cube, at(0.0, 0.0, 1.0));
        wall.scale = Vec3::new(20.0, 8.0, 0.1);
        wall.rotation = Quat::from_axis_angle(Vec3::Y, 0.7);
        let wall = scene.spawn(wall).unwrap();
        let mut target = InstanceDesc::new(cube, at(0.0, 0.0, -4.0));
        target.scale = Vec3::ONE;
        scene.spawn(target).unwrap();
        Some(Self { r, capture, wall })
    }

    fn view(fade: ViewFade) -> View {
        View::perspective(ViewId(0), at(0.0, 0.0, 3.0), 1.2, SIZE, SIZE)
            .looking_at(at(0.0, 0.0, 0.0))
            .with_fade(fade)
    }

    fn frame(&mut self, view: &View) -> Frame {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        self.capture.read(self.r.device(), view.id)
    }

    fn flags(&mut self, flags: u32) {
        self.r.scene_mut().set_flags(self.wall, flags).unwrap();
    }
}

/// The pattern's threshold at a pixel while it holds still: the shader's, in f32.
fn threshold(x: u32, y: u32) -> f32 {
    let inner = (x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract();
    (52.982_918 * inner).fract()
}

/// Draws the wall solid and faded, and checks every wall pixel the fade left or took against
/// the CPU share at the wall's surface there. Returns `(wall pixels, faded pixels)`.
fn compare(rig: &mut Rig, view: &View, flags: u32) -> (usize, usize) {
    rig.flags(0);
    let solid = rig.frame(view);
    rig.flags(flags);
    let faded = rig.frame(view);
    let slot = rig.r.scene().slot(rig.wall).unwrap() + 1;
    let (before, after) = (solid.ids(), faded.ids());
    let depth = solid.depth();
    let origin = rig.r.scene().origin();
    let inverse = view.view_proj(origin);
    let inverse = inverse.inverse().unwrap();
    let (mut wall, mut gone, mut wrong) = (0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            if before[i] & 0x0fff_ffff != slot {
                assert_eq!(before[i], after[i], "a pixel off the wall changed");
                continue;
            }
            wall += 1;
            let ndc = [
                (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
            ];
            let c = &inverse.cols;
            let row = |k: usize| {
                let v = |i: usize| [c[i].x, c[i].y, c[i].z, c[i].w][k];
                v(0) * ndc[0] + v(1) * ndc[1] + v(2) * depth[i] + v(3)
            };
            let p = Vec3::new(row(0), row(1), row(2)) * (1.0 / row(3));
            let share = view.fade.share(view, origin.offset(p), flags);
            let lost = after[i] & 0x0fff_ffff != slot;
            gone += usize::from(lost);
            // Within rounding of the threshold either answer is right.
            let t = threshold(x, y);
            if (t - share).abs() > 2e-2 && lost != (t < share) {
                wrong += 1;
            }
        }
    }
    assert!(
        wrong * 500 <= wall,
        "{wrong} of {wall} wall pixels differ from the twin"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    (wall, gone)
}

fn sight() -> SightFade {
    SightFade {
        amount: 1.0,
        ..SightFade::to(at(0.0, 0.0, -4.0))
    }
}

#[test]
fn both_pipelines_fade_the_pixels_the_twin_does() {
    for pipeline in [PipelineKind::Deferred, PipelineKind::VisBuffer] {
        let Some(mut rig) = Rig::new(pipeline) else {
            continue;
        };
        // Near alone: the close end of the wall goes, the far end stays.
        let near = Rig::view(ViewFade::near(1.5, 3.0));
        let (wall, gone) = compare(&mut rig, &near, FLAG_NEAR_FADE);
        assert!(
            gone > wall / 20 && gone < wall,
            "{pipeline:?}: {gone} of {wall}"
        );
        // Sight alone: a hole, through which the box shows.
        let hole = Rig::view(ViewFade::default().with_sight(sight()));
        let (wall, gone) = compare(&mut rig, &hole, FLAG_SIGHT_FADE);
        assert!(
            gone > 200 && gone < wall / 2,
            "{pipeline:?}: {gone} of {wall}"
        );
        let ids = rig.frame(&hole).ids();
        let middle = ids[((SIZE / 2) * SIZE + SIZE / 2) as usize] & 0x0fff_ffff;
        assert_ne!(middle, rig.r.scene().slot(rig.wall).unwrap() + 1);
        assert_ne!(middle, 0, "the box is not seen through the hole");
        // Together, and with neither flag.
        let both = Rig::view(ViewFade::near(1.5, 3.0).with_sight(sight()));
        let (_, together) = compare(&mut rig, &both, FLAG_NEAR_FADE | FLAG_SIGHT_FADE);
        assert!(together > gone);
        assert_eq!(compare(&mut rig, &both, FLAG_CAST_SHADOW).1, 0);
        // A view without a fade draws a flagged wall whole.
        let plain = Rig::view(ViewFade::default());
        assert_eq!(
            compare(&mut rig, &plain, FLAG_NEAR_FADE | FLAG_SIGHT_FADE).1,
            0
        );
    }
}

#[test]
fn an_orthographic_view_opens_the_same_hole_its_twin_does() {
    let Some(mut rig) = Rig::new(PipelineKind::Deferred) else {
        return;
    };
    let mut view = Rig::view(ViewFade::near(5.0, 9.0).with_sight(sight()));
    view.projection = Projection::Orthographic {
        height: 6.0,
        near: 0.1,
        far: 50.0,
    };
    let (wall, gone) = compare(&mut rig, &view, FLAG_NEAR_FADE | FLAG_SIGHT_FADE);
    assert!(gone > 200 && gone < wall / 2, "{gone} of {wall}");
}

#[test]
fn the_dots_hold_still_without_jitter_and_move_with_it() {
    let Some(mut rig) = Rig::new(PipelineKind::Deferred) else {
        return;
    };
    rig.flags(FLAG_NEAR_FADE);
    let mut view = Rig::view(ViewFade::near(0.0, 8.0));
    let first = rig.frame(&view).ids();
    assert_eq!(first, rig.frame(&view).ids());
    view.jitter = [0.01, 0.0];
    assert_ne!(rig.frame(&view).ids(), rig.frame(&view).ids());
}

#[test]
fn a_translucent_pane_fades_too() {
    let Some(mut rig) = Rig::new(PipelineKind::Deferred) else {
        return;
    };
    let scene = rig.r.scene_mut();
    let glass = scene.add_material(MaterialParams {
        base_color: [1.0, 0.0, 0.0, 1.0],
        emissive: [4.0, 0.0, 0.0],
        ..MaterialParams::default()
    });
    scene
        .set_material_flags(glass, MATERIAL_FLAG_TRANSLUCENT)
        .unwrap();
    scene.set_material(rig.wall, glass).unwrap();
    let red = |frame: &Frame| frame.hdr().iter().filter(|p| p[0] > 2.0).count();
    let view = Rig::view(ViewFade::near(1.5, 3.0));
    rig.flags(0);
    let solid = red(&rig.frame(&view));
    rig.flags(FLAG_NEAR_FADE);
    let faded = red(&rig.frame(&view));
    assert!(
        solid > 1000 && faded < solid * 19 / 20 && faded > 0,
        "{faded} of {solid}"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Shapes of every kind joined into blocks draw the picture they draw as instances of their own,
/// in fewer instances.
#[test]
fn joined_shapes_draw_what_separate_ones_do() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let path = [Vec3::ZERO, Vec3::Y, Vec3::new(1.0, 1.5, 0.0)];
    let shapes = [
        MeshData::cylinder(0.4, 0.5, 16),
        MeshData::cone(0.4, 0.5, 16),
        MeshData::rounded_box([0.4, 0.5, 0.3], 0.1, 3),
        MeshData::tube(&path, 0.15, 10),
        MeshData::cube(0.4),
    ];
    let places: Vec<(usize, WorldPos, Quat, Vec3)> = (0..40)
        .map(|i| {
            let (x, z) = (f64::from(i % 8) * 1.7 - 6.0, -f64::from(i / 8) * 2.0);
            (
                i as usize % shapes.len(),
                at(x, f64::from(i % 3) * 0.4, z),
                Quat::from_axis_angle(Vec3::new(0.0, 0.6, 0.8), i as f32),
                // The same on every axis: an uneven scale leaves an instance's normals of
                // uneven length, which interpolates them a little differently.
                Vec3::ONE * (0.8 + 0.1 * (i % 4) as f32),
            )
        })
        .collect();
    let view = View::perspective(ViewId(0), at(0.0, 4.0, 8.0), 1.0, SIZE, SIZE)
        .looking_at(at(0.0, 0.0, -4.0));
    let mut frames = Vec::new();
    for join in [false, true] {
        let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
        let capture = Capture::new();
        r.add_feature(Box::new(capture.clone())).unwrap();
        let material = r.scene_mut().add_material(MaterialParams {
            base_color: [0.7, 0.5, 0.3, 1.0],
            ..MaterialParams::default()
        });
        let mut spawned = Vec::new();
        if join {
            let mut joiner = MeshJoiner::new(16.0);
            for &(s, p, q, k) in &places {
                joiner.add(material, &shapes[s], p, q, k).unwrap();
            }
            let joined = joiner.finish();
            assert!(joined.len() < 8, "{} blocks", joined.len());
            assert_eq!(joined.iter().map(|j| j.shapes).sum::<u32>(), 40);
            for j in &joined {
                spawned.push(j.spawn(&device, r.scene_mut(), j.key, 0).unwrap());
            }
        } else {
            for &(s, p, q, k) in &places {
                let meshes = r.scene_mut().meshes_mut();
                let mesh = meshes.upload(&device, &shapes[s]).unwrap();
                let mut desc = InstanceDesc::new(meshes.single(mesh).unwrap(), p);
                (desc.rotation, desc.scale, desc.material) = (q, k, material);
                r.scene_mut().spawn(desc).unwrap();
            }
        }
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .unwrap();
        frames.push(capture.read(&device, ViewId(0)));
        // Taking a joined map down gives every range back.
        let used = r.scene().meshes().usage();
        let empty = Renderer::new(&device, RendererDesc::default()).unwrap();
        for j in spawned {
            j.despawn(r.scene_mut());
        }
        if join {
            assert_ne!(used, empty.scene().meshes().usage());
            assert_eq!(r.scene().meshes().usage(), empty.scene().meshes().usage());
        }
    }
    let [apart, joined] = &frames[..] else {
        unreachable!()
    };
    let (a, b) = (apart.hdr(), joined.hdr());
    let drawn = apart.ids().iter().filter(|&&i| i != 0).count();
    let differ = a
        .iter()
        .zip(&b)
        .filter(|(a, b)| (0..3).any(|k| (a[k] - b[k]).abs() > 0.02 * a[k].abs().max(0.05)))
        .count();
    assert!(drawn > 1000, "{drawn}");
    // A pixel on an edge may fall either way: the two place a vertex in different roundings.
    assert!(differ * 100 < drawn, "{differ} of {drawn} pixels differ");
    assert_eq!(device.take_validation_errors(), Vec::new());
}
