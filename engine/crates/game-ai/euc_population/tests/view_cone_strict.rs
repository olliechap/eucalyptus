//! POP-12: view cones decide their edge through `euc_math::det`, so in strict mode the same
//! points are seen on every platform, and the crate calls no platform transcendental. Its own
//! binary, as strict mode is process-wide; every test here that needs it turns it on and none
//! turns it off.

use euc_math::{det, DVec3, Vec3, WorldPos};
use euc_population::ViewCone;

/// Half angles from 0.05 rad to just under π, and for each the points 100 m from the eye at
/// the half angle plus `j × 1e-7` rad for `j` in -16..=16: steps of about an ulp of the cosine,
/// so the sweep crosses the edge where the platform's `cos` and `det::soft::cos` can differ.
fn sweep(mut visit: impl FnMut(&ViewCone, WorldPos, WorldPos, f32)) {
    let eye = WorldPos(DVec3::new(12.5, 3.0, -40.25));
    for i in 1..=62u32 {
        let half = 0.05 * i as f32;
        let cone = ViewCone {
            forward: Vec3::new(1.0, 0.0, 0.0),
            half_angle_rad: half,
            range_m: 500.0,
        };
        for j in -16..=16i32 {
            // The test's own geometry stays on `det::soft` too, so its inputs are the same
            // bits everywhere.
            let theta = f64::from(half) + f64::from(j) * 1e-7;
            let pos = WorldPos(DVec3::new(
                eye.0.x + 100.0 * det::soft::cos64(theta),
                eye.0.y,
                eye.0.z + 100.0 * det::soft::sin64(theta),
            ));
            visit(&cone, eye, pos, half);
        }
    }
}

#[test]
fn the_cone_edge_is_det_cos_in_strict_mode() {
    det::set_strict(true);
    let mut seen = 0u32;
    let mut points = 0u32;
    sweep(|cone, eye, pos, half| {
        let dot = pos
            .relative_to(eye)
            .normalize_or_zero()
            .dot(cone.forward.normalize_or_zero());
        assert_eq!(
            cone.sees(eye, pos),
            dot >= det::soft::cos(half),
            "half {half} at {pos:?}"
        );
        seen += u32::from(cone.sees(eye, pos));
        points += 1;
    });
    // Points on both sides of the edges are in the sweep. At this step the f32 dot rounds both
    // ways, so a ray can flip more than once near its edge; `sees` must still agree with it.
    assert!(seen > 0 && seen < points, "{seen} of {points}");
}

/// The strict-mode decisions of the sweep, one bit per point (FNV-1a over the bytes 0 and 1).
/// It changes only when `ViewCone::sees` or `det::soft::cos` change on purpose; regenerate it
/// then and say so. Taken on x86-64 Linux.
const SWEEP_STRICT_HASH: u64 = 0x39d5_3a7f_3e78_9bb4;

#[test]
fn the_cone_edge_decisions_are_pinned_in_strict_mode() {
    det::set_strict(true);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    sweep(|cone, eye, pos, _| {
        hash ^= u64::from(cone.sees(eye, pos));
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    });
    assert_eq!(hash, SWEEP_STRICT_HASH, "strict sweep hash {hash:#018x}");
}

/// The crate's sources call no platform transcendental: simulation and spawn placement go
/// through `euc_math::det` (POP-12). IEEE `sqrt` is exact everywhere and allowed.
#[test]
fn no_platform_transcendentals_in_the_crate() {
    let banned = [
        ".sin()",
        ".cos()",
        ".tan()",
        ".sin_cos()",
        ".asin()",
        ".acos()",
        ".atan()",
        ".atan2(",
        ".exp()",
        ".exp2()",
        ".exp_m1()",
        ".ln()",
        ".ln_1p()",
        ".log(",
        ".log2()",
        ".log10()",
        ".powf(",
        ".powi(",
        ".sinh()",
        ".cosh()",
        ".tanh()",
        ".hypot(",
        ".cbrt()",
    ];
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<_> = std::fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let mut found = Vec::new();
    for path in files {
        assert!(
            path.is_file(),
            "{} is a folder: scan it too",
            path.display()
        );
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for b in banned {
                if code.contains(b) {
                    found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "use euc_math::det instead:\n{}",
        found.join("\n")
    );
}
