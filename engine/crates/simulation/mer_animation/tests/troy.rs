//! A real rig: the Troy stand-in (65 joints, 30 clips). The file is not in the repository, so
//! the test is ignored and skips when the file is missing. Run it with
//! `cargo test -p mer_animation --test troy -- --ignored --nocapture`, or point
//! `MER_TROY_GLB` at another copy.

use mer_animation::*;
use mer_asset_pipeline::{import_gltf_scene, AnimSettings};
use mer_math::{DVec3, Quat, Transform, WorldPos};

const DEFAULT_PATH: &str = "/home/user/spd-assets/ready/meshes/troy/troy_standin.glb";

fn max_dev(m: &Mat3x4, want: &Mat3x4) -> f32 {
    let mut d = 0.0f32;
    for r in 0..3 {
        for c in 0..4 {
            d = d.max((m.rows[r][c] - want.rows[r][c]).abs());
        }
    }
    d
}

#[test]
#[ignore = "needs the Troy stand-in on disk"]
fn troy_imports_samples_and_skins() {
    let path = std::env::var("MER_TROY_GLB").unwrap_or_else(|_| DEFAULT_PATH.to_string());
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("skipped: {path} is missing");
        return;
    };
    let scene = import_gltf_scene("troy_standin.glb", &bytes, &mut |p| {
        Err(mer_asset_pipeline::AssetError::Gltf(format!(
            "no external file {p}"
        )))
    })
    .unwrap();
    eprintln!(
        "skins {}, clips {}, warnings {:?}",
        scene.skins.len(),
        scene.animations.len(),
        scene.warnings
    );
    let skel = Skeleton::from_scene(&scene, 0).unwrap();
    eprintln!(
        "skeleton {} joints, root motion joint {} ({})",
        skel.len(),
        skel.root_motion_joint,
        skel.names[skel.root_motion_joint as usize]
    );
    assert_eq!(skel.len(), 65);
    assert_eq!(scene.animations.len(), 30);

    // The rest pose reproduces the bind pose: every palette entry is the skeleton's origin.
    let rest = Pose::rest(&skel);
    let mut palette = SkinningPalette::default();
    rest.write_palette(
        &skel,
        Placement::new(WorldPos(DVec3::new(0.0, 0.0, 0.0)), Quat::IDENTITY),
        WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        &mut palette,
    );
    let origin = Mat3x4::from_transform(&skel.origin);
    let bind_dev = palette
        .current
        .iter()
        .map(|m| max_dev(m, &origin))
        .fold(0.0, f32::max);
    eprintln!("rest palette deviation from the origin: {bind_dev:.2e}");
    assert!(bind_dev < 1e-3, "{bind_dev}");

    let hips = skel
        .names
        .iter()
        .position(|n| {
            let n = n.to_ascii_lowercase();
            n.contains("pelvis") || n.contains("hips")
        })
        .unwrap_or(0);
    eprintln!("hips joint {hips} ({})", skel.names[hips]);

    let settings = AnimSettings::default();
    let mut keyed = Pose::rest(&skel);
    let mut cooked = Pose::rest(&skel);
    let mut model = vec![Transform::IDENTITY; skel.len()];
    let (mut worst_t, mut worst_r) = (0.0f32, 0.0f32);
    for ir in &scene.animations {
        let clip = AnimClip::from_ir(ir, &skel).unwrap();
        let packed = AnimClip::cook(ir, &skel, &settings).unwrap();
        assert!(packed.is_compressed());
        let delta = clip.root_delta(&skel, 0.0, clip.duration_s);
        // How far the hips travel over the clip, in model space.
        clip.sample(&skel, 0.0, &mut keyed).unwrap();
        keyed.model_transforms(&skel, &mut model);
        let hips_start = model[hips].translation;
        clip.sample(&skel, clip.duration_s, &mut keyed).unwrap();
        keyed.model_transforms(&skel, &mut model);
        let hips_moved = model[hips].translation - hips_start;
        eprintln!(
            "{:<20} {:5.2} s, {} tracks, {} skipped, root {:+.2?} m yaw {:+.2}, hips {:+.2?} m",
            clip.name,
            clip.duration_s,
            clip.track_count(),
            clip.skipped_tracks,
            delta.translation_m,
            delta.yaw_rad,
            [hips_moved.x, hips_moved.y, hips_moved.z]
        );
        for step in 0..=20 {
            let t = clip.duration_s * step as f32 / 20.0;
            clip.sample(&skel, t, &mut keyed).unwrap();
            packed.sample(&skel, t, &mut cooked).unwrap();
            keyed.model_transforms(&skel, &mut model);
            assert!(
                model
                    .iter()
                    .all(|m| m.translation.length().is_finite() && m.translation.length() < 10.0),
                "{} at {t}",
                clip.name
            );
            for j in 0..skel.len() {
                let dt = (keyed.translation[j] - cooked.translation[j]).length();
                let (a, b) = (keyed.rotation[j], cooked.rotation[j]);
                let dot = (a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w)
                    .abs()
                    .min(1.0);
                worst_t = worst_t.max(dt);
                worst_r = worst_r.max(2.0 * dot.acos());
            }
            keyed.write_palette(
                &skel,
                Placement::new(WorldPos(DVec3::new(100.0, 0.0, -40.0)), Quat::IDENTITY),
                WorldPos(DVec3::new(98.0, 1.6, -36.0)),
                &mut palette,
            );
            assert!(palette.is_finite(), "{} at {t}", clip.name);
        }
    }
    eprintln!("cooked vs keyed: translation {worst_t:.2e} m, rotation {worst_r:.2e} rad");
    assert!(worst_t < 5e-3 && worst_r < 1e-2);
}
