//! An origin owned outside the renderer (WPART-07): `Renderer::set_origin` takes the scene
//! origin from world partition's origin policy, and a shift of that origin changes nothing in
//! the picture. GPU tests return early when there is no adapter.

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A few coloured cubes about 7.5 km from the world origin.
fn setup() -> Option<(Device, Renderer)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    for (i, colour) in [
        [0.8, 0.2, 0.2, 1.0],
        [0.2, 0.8, 0.2, 1.0],
        [0.2, 0.2, 0.8, 1.0],
        [0.8, 0.8, 0.2, 1.0],
    ]
    .into_iter()
    .enumerate()
    {
        let material = scene.add_material(MaterialParams {
            base_color: colour,
            ..MaterialParams::default()
        });
        let offset = i as f64 * 1.3 - 2.0;
        let mut desc =
            InstanceDesc::new(geometry, at(5_300.0 + offset, 20.0 + offset * 0.2, 5_300.0));
        desc.material = material;
        scene.spawn(desc).unwrap();
    }
    Some((device, r))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(5_301.5, 21.5, 5_304.0), 1.0, 96, 64)
        .looking_at(at(5_300.0, 20.0, 5_300.0))
}

fn picture(device: &Device, r: &mut Renderer) -> Vec<u8> {
    let view = camera();
    r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    })
    .expect("frame");
    let output = r.output(ViewId(0)).expect("an output");
    device.read_texture(output, 0, 0).expect("readback").bytes
}

#[test]
fn an_origin_shift_does_not_change_the_picture() {
    let Some((device, mut r)) = setup() else {
        return;
    };
    // The origin the policy held before the shift, 1.8 km from the camera, and the grid point
    // it moves to.
    let old = at(4_000.0, 0.0, 4_000.0);
    let new = at(5_000.0, 0.0, 5_000.0);
    r.set_origin(Some(old));
    // Two frames, so anything that keeps history has it.
    picture(&device, &mut r);
    let before = picture(&device, &mut r);
    assert_eq!(r.scene().origin(), old);
    r.set_origin(Some(new));
    let after = picture(&device, &mut r);
    assert_eq!(r.scene().origin(), new);
    let settled = picture(&device, &mut r);

    // The cubes are in the picture.
    let background = &before[..4];
    let drawn = before.chunks(4).filter(|p| *p != background).count();
    assert!(drawn > 200, "{drawn} pixels drawn");

    // No visible jump: a pixel on a cube's edge may move by a rounding step of the old frame
    // (an f32 near 2 km has 0.12 mm steps), nothing more.
    let differing = |a: &[u8], b: &[u8]| {
        a.chunks(4)
            .zip(b.chunks(4))
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
            .count()
    };
    let jumped = differing(&before, &after);
    println!("{drawn} pixels drawn, {jumped} changed across the shift");
    assert!(jumped <= 6, "{jumped} pixels changed across the shift");
    assert!(differing(&after, &settled) <= 6);
}

#[test]
fn a_set_origin_is_kept_until_it_is_handed_back() {
    let Some((device, mut r)) = setup() else {
        return;
    };
    // By itself the renderer moves the origin to the main camera when it is far away.
    picture(&device, &mut r);
    assert_eq!(r.scene().origin(), camera().position);
    assert!(camera().position.distance(WorldPos::ORIGIN) > 2_048.0);

    // An owner's origin is used as given, however far the camera is from it.
    let far = at(-20_000.0, 0.0, 1_000.0);
    r.set_origin(Some(far));
    assert_eq!(r.external_origin(), Some(far));
    picture(&device, &mut r);
    assert_eq!(r.scene().origin(), far);

    // A non-finite origin is ignored, which hands the origin back.
    r.set_origin(Some(at(f64::NAN, 0.0, 0.0)));
    assert_eq!(r.external_origin(), None);
    picture(&device, &mut r);
    assert_eq!(r.scene().origin(), camera().position);
    r.set_origin(Some(far));
    r.set_origin(None);
    picture(&device, &mut r);
    assert_eq!(r.scene().origin(), camera().position);
}
