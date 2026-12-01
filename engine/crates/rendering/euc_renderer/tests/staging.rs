//! The renderer's uploads through the RHI staging ring (RHI-06), on whatever adapter is present
//! (lavapipe in CI). Each test returns early when there is no adapter.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    GeometryId, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::{Device, DeviceDesc, StagingBacking, StagingDesc};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn renderer_on(backing: StagingBacking) -> Option<Renderer> {
    // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
    let device = Device::for_test(Device::headless_with(&DeviceDesc {
        staging: StagingDesc {
            backing,
            ..StagingDesc::default()
        },
        ..DeviceDesc::for_test()
    }))?;
    Some(Renderer::new(&device, RendererDesc::default()).expect("renderer"))
}

/// A unit cube's geometry and a default material.
fn cube(r: &mut Renderer) -> (GeometryId, MaterialId) {
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    (geometry, scene.add_material(MaterialParams::default()))
}

fn add_cube(r: &mut Renderer, position: WorldPos, scale: Vec3) -> InstanceId {
    let (geometry, material) = cube(r);
    spawn(r, (geometry, material), position, scale)
}

fn spawn(
    r: &mut Renderer,
    (geometry, material): (GeometryId, MaterialId),
    position: WorldPos,
    scale: Vec3,
) -> InstanceId {
    let scene = r.scene_mut();
    let mut desc = InstanceDesc::new(geometry, position);
    desc.material = material;
    desc.scale = scale;
    scene.spawn(desc).unwrap()
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 3.0, 8.0), 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN)
}

#[test]
fn frame_uploads_go_through_the_staging_ring() {
    let Some(mut r) = renderer_on(StagingBacking::Auto) else {
        return;
    };
    let shape = cube(&mut r);
    let ids: Vec<InstanceId> = (0..1000)
        .map(|i| {
            let position = at((i % 40) as f64 * 0.3, 0.0, -((i / 40) as f64) * 0.3);
            spawn(&mut r, shape, position, Vec3::new(0.2, 0.2, 0.2))
        })
        .collect();
    let view = camera();
    for frame in 1..=3u32 {
        for (i, &id) in ids.iter().enumerate() {
            let x = (i % 40) as f64 * 0.3 + f64::from(frame) * 0.01;
            r.scene_mut()
                .set_transform(
                    id,
                    at(x, 0.0, -((i / 40) as f64) * 0.3),
                    Quat::IDENTITY,
                    Vec3::new(0.2, 0.2, 0.2),
                )
                .unwrap();
        }
        r.render_and_capture(std::slice::from_ref(&view), view.id)
            .expect("frame");
        let report = r.last_report();
        let staging = report.staging;
        assert!(
            report.scene.uploaded_bytes > 0,
            "frame {frame}: {:?}",
            report.scene
        );
        assert!(
            staging.frame_bytes >= report.scene.uploaded_bytes,
            "frame {frame}: {staging:?} {:?}",
            report.scene
        );
        assert!(
            // One slice a range: a range of slot records or of full instances (REND-34).
            staging.frame_slices >= report.scene.upload_ranges,
            "frame {frame}: {staging:?} {:?}",
            report.scene
        );
        let errors = r.device().take_validation_errors();
        assert!(errors.is_empty(), "frame {frame}: {errors:?}");
        if frame == 3 {
            assert!(staging.pooled_chunks <= 4, "{staging:?}");
        }
    }
}

/// A floor and two cubes under the default light, two frames, as RGBA8.
fn shot(backing: StagingBacking) -> Option<Vec<u8>> {
    let mut r = renderer_on(backing)?;
    add_cube(&mut r, at(0.0, -0.5, 0.0), Vec3::new(10.0, 1.0, 10.0));
    add_cube(&mut r, at(-0.8, 0.5, 0.0), Vec3::ONE);
    add_cube(&mut r, at(0.9, 0.5, -0.6), Vec3::new(0.7, 0.7, 0.7));
    let view = camera();
    r.render_and_capture(std::slice::from_ref(&view), view.id)
        .expect("frame");
    let image = r
        .render_and_capture(std::slice::from_ref(&view), view.id)
        .expect("frame")
        .to_rgba8()
        .expect("rgba8");
    let errors = r.device().take_validation_errors();
    assert!(errors.is_empty(), "{backing:?}: {errors:?}");
    Some(image)
}

#[test]
fn staging_backings_render_identical_frames() {
    let Some(mapped) = shot(StagingBacking::Mapped) else {
        return;
    };
    let through = shot(StagingBacking::WriteThrough).expect("second device");
    assert!(mapped == through, "the backings rendered different frames");
    assert!(mapped.iter().any(|&b| b != 0));
}
