//! GAME-48: movement on the tick goes through `euc_math::det`, so in strict mode a scenario's
//! trace is the same bits on every platform. Its own binary, as strict mode is process-wide;
//! every test here turns it on and none turns it off.

use euc_gameplay::{look_angles, look_dir, run_scenario, MoveIntent, MovementParams, Scenario};
use euc_math::{det, Vec2, Vec3};

/// A run up to the vault box on a slant, strafing, then a vault: it turns the yaw away from
/// the course's axes so `forward`, `right`, `yaw_of` and the ledge's slope check all matter.
const SLANTED_VAULT: &str = r#"(
    version: 1,
    name: "slanted vault",
    lane: Vault,
    steps: [
        (ticks: 90, forward: 1.0, right: 0.35, yaw_deg: 7.5),
        (ticks: 200, forward: 1.0, yaw_deg: -3.25, until_x: Some(8.9)),
        (ticks: 1, forward: 1.0, jump: true),
        (ticks: 60, forward: 1.0, right: -0.2, yaw_deg: 11.0),
    ],
    expect: [ReachesMode(Mantling), EndsGrounded],
)"#;

/// The trace hash of [`SLANTED_VAULT`] with the template params in strict mode. It changes only
/// when movement, physics or the course change on purpose; regenerate it then and say so.
const SLANTED_VAULT_STRICT_HASH: u64 = 0x66a6_6993_4b5a_0fb2;

#[test]
fn a_scenarios_trace_hash_is_pinned_in_strict_mode() {
    det::set_strict(true);
    let scenario = Scenario::from_ron(SLANTED_VAULT).unwrap();
    let params = MovementParams::default();
    let a = run_scenario(&scenario, params.clone()).unwrap();
    assert!(a.passed, "{a:?}");
    let b = run_scenario(&scenario, params.clone()).unwrap();
    assert_eq!(a.trace_hash, b.trace_hash);
    assert_eq!(
        a.trace_hash, SLANTED_VAULT_STRICT_HASH,
        "strict trace hash {:#018x}",
        a.trace_hash
    );
}

#[test]
fn movement_trig_equals_the_det_formulas() {
    det::set_strict(true);
    for step in 0..=20_000u32 {
        let yaw = -7.0 + step as f32 * 7e-4;
        let pitch = -1.5 + step as f32 * 1.5e-4;
        let intent = MoveIntent {
            move_axis: Vec2::new(0.6, -0.8),
            look_yaw: yaw,
            look_pitch: pitch,
            ..MoveIntent::default()
        };
        let (s, c) = (det::sin(yaw), det::cos(yaw));
        let bits = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        assert_eq!(
            bits(intent.forward()),
            bits(Vec3::new(-s, 0.0, -c)),
            "{yaw}"
        );
        assert_eq!(bits(intent.right()), bits(Vec3::new(c, 0.0, -s)), "{yaw}");
        let (sp, cp) = (det::sin(pitch), det::cos(pitch));
        let dir = look_dir(yaw, pitch);
        assert_eq!(
            bits(dir),
            bits(Vec3::new(-s * cp, sp, -c * cp)),
            "{yaw} {pitch}"
        );
        let (y, p) = look_angles(dir);
        let flat = (dir.x * dir.x + dir.z * dir.z).sqrt();
        assert_eq!(y.to_bits(), det::atan2(-dir.x, -dir.z).to_bits());
        assert_eq!(p.to_bits(), det::atan2(dir.y, flat).to_bits());
    }
}

/// The crate's sources call no platform transcendental: everything goes through `det`.
/// `Quat::from_axis_angle` is allowed: it is on `det` itself since MATH-14.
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
    let mut found = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    for path in files {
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
