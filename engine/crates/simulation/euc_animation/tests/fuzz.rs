//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::*;
use euc_asset_pipeline::AnimSettings;
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const BIPED_RIG: &str = r#"(
    sockets: [
        (name: "visor", joint: "head", translation: (0.0, 0.1, 0.2)),
        (name: "grip", joint: "spine", rotation: (0.0, 0.7071068, 0.0, 0.7071068)),
    ],
    humanoid: {
        "root": "root", "hips": "pelvis", "spine": "spine", "head": "head",
        "upper_leg_l": "thigh_l", "lower_leg_l": "calf_l", "foot_l": "foot_l",
        "upper_leg_r": "thigh_r", "lower_leg_r": "calf_r", "foot_r": "foot_r",
    },
)"#;

fn clips(skeleton: &Skeleton) -> Vec<Vec<u8>> {
    let settings = AnimSettings::default();
    let notify = |time, kind| NotifyDecl { time, kind };
    let notifies = vec![
        notify(0.0, NotifyKind::Footstep("foot_l".into())),
        notify(0.25, NotifyKind::Footstep("foot_r".into())),
        notify(0.4, NotifyKind::Cue("land".into())),
        notify(0.5, NotifyKind::ActionFinished("stride".into())),
    ];
    vec![
        cook_clip(
            &biped_cycle("still", 0.0, 0.0, 0.0),
            skeleton,
            &settings,
            &[],
        )
        .unwrap(),
        cook_clip(
            &biped_cycle("walk", 0.5, 0.6, 1.2),
            skeleton,
            &settings,
            &notifies,
        )
        .unwrap(),
    ]
}

/// What a game does with a loaded clip: samples it, at its ends and between frames.
fn sample_some(clip: &AnimClip, skeleton: &Skeleton) {
    let mut pose = Pose::default();
    for t in [0.0, 0.013, 0.25, 1e6, -1.0] {
        let _ = clip.sample(skeleton, t, &mut pose);
    }
}

#[test]
fn fuzz_decoders() {
    let skeleton = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clip_seeds = clips(&skeleton);
    for seed in &clip_seeds {
        assert!(Mclip::parse(seed).is_ok());
        assert!(AnimClip::from_mclip(seed, &skeleton).is_ok());
    }
    let rigs: Vec<Vec<u8>> = vec![b"()".to_vec(), BIPED_RIG.as_bytes().to_vec()];
    for seed in &rigs {
        assert!(SkeletonRig::read_mskel(seed).is_ok());
    }
    let rig_skeleton = skeleton.clone();
    Fuzzer::new(Some(PROBE))
        // The cook writes a `.mclip` from imported clips, not from a read one: decode only.
        .target(Target::new("anim_mclip", clip_seeds, move |bytes| {
            if let Ok(mclip) = Mclip::parse(bytes) {
                let _ = mclip.root_track.as_ref().map(|t| t.frame_count);
            }
            if let Ok(clip) = AnimClip::from_mclip(bytes, &skeleton) {
                sample_some(&clip, &skeleton);
            }
        }))
        .target(Target::new("anim_mskel", rigs, move |bytes| {
            round_trip(bytes, SkeletonRig::read_mskel, |rig| {
                rig.to_ron().unwrap().into_bytes()
            });
            // A loaded rig is applied to its skin's skeleton next.
            if let Ok(rig) = SkeletonRig::read_mskel(bytes) {
                let mut s = (*rig_skeleton).clone();
                let _ = s.apply_rig(&rig);
            }
        }))
        .run_or_panic();
}
