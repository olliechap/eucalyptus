//! Small neutral fixtures for tests: a two-bone arm, a ten-joint biped (and one with the balls
//! of its feet, and one with arms), and procedural clips built as importer output (`SkeletonIr`, `AnimationIr`).
//! Joint `i` is scene node `i`.

use euc_asset_pipeline::ir::{
    AnimChannelIr, AnimPath, AnimationIr, Interpolation, JointIr, SkeletonIr, Transform,
};

fn joint(name: &str, parent: Option<u32>, at: [f32; 3], node: u32) -> JointIr {
    JointIr {
        name: name.into(),
        parent,
        rest: Transform {
            translation: at,
            ..Transform::IDENTITY
        },
        node,
    }
}

/// Inverse binds for a rest pose with no rotation: minus each joint's model position.
fn inverse_binds(joints: &[JointIr]) -> Vec<[[f32; 4]; 4]> {
    let mut model: Vec<[f32; 3]> = Vec::with_capacity(joints.len());
    for j in joints {
        let base = j.parent.map_or([0.0; 3], |p| model[p as usize]);
        let t = j.rest.translation;
        model.push([base[0] + t[0], base[1] + t[1], base[2] + t[2]]);
    }
    model
        .iter()
        .map(|p| {
            let mut m = Transform::IDENTITY.to_matrix();
            m[3] = [-p[0], -p[1], -p[2], 1.0];
            m
        })
        .collect()
}

/// `base` at the origin and `tip` one metre up +Y.
pub fn two_bone() -> SkeletonIr {
    let joints = vec![
        joint("base", None, [0.0; 3], 0),
        joint("tip", Some(0), [0.0, 1.0, 0.0], 1),
    ];
    SkeletonIr {
        name: "two_bone".into(),
        inverse_bind: inverse_binds(&joints),
        joints,
    }
}

/// A biped facing +Z: root on the floor, pelvis at 0.9 m, two straight 0.4 + 0.4 m legs
/// (ankles 5 cm up), a spine and a head.
pub fn biped() -> SkeletonIr {
    let joints = vec![
        joint("root", None, [0.0; 3], 0),
        joint("pelvis", Some(0), [0.0, 0.9, 0.0], 1),
        joint("thigh_l", Some(1), [0.1, -0.05, 0.0], 2),
        joint("calf_l", Some(2), [0.0, -0.4, 0.0], 3),
        joint("foot_l", Some(3), [0.0, -0.4, 0.0], 4),
        joint("thigh_r", Some(1), [-0.1, -0.05, 0.0], 5),
        joint("calf_r", Some(5), [0.0, -0.4, 0.0], 6),
        joint("foot_r", Some(6), [0.0, -0.4, 0.0], 7),
        joint("spine", Some(1), [0.0, 0.2, 0.0], 8),
        joint("head", Some(8), [0.0, 0.5, 0.0], 9),
    ];
    SkeletonIr {
        name: "biped".into(),
        inverse_bind: inverse_binds(&joints),
        joints,
    }
}

/// [`biped`] with the ball of each foot: `ball_l` and `ball_r`, 12 cm in front of the ankle on
/// the floor, after the biped's ten joints.
pub fn biped_with_balls() -> SkeletonIr {
    let mut ir = biped();
    ir.name = "biped_with_balls".into();
    ir.joints
        .push(joint("ball_l", Some(4), [0.0, -0.05, 0.12], 10));
    ir.joints
        .push(joint("ball_r", Some(7), [0.0, -0.05, 0.12], 11));
    ir.inverse_bind = inverse_binds(&ir.joints);
    ir
}

/// [`biped`] with arms, after the biped's ten joints: `upperarm_l`, `lowerarm_l` and `hand_l`
/// from a shoulder 40 cm up the spine and 20 cm to the left, each bone 30 cm along +X, and the
/// same on the right along -X.
pub fn biped_with_arms() -> SkeletonIr {
    let mut ir = biped();
    ir.name = "biped_with_arms".into();
    ir.joints.extend([
        joint("upperarm_l", Some(8), [0.2, 0.4, 0.0], 10),
        joint("lowerarm_l", Some(10), [0.3, 0.0, 0.0], 11),
        joint("hand_l", Some(11), [0.3, 0.0, 0.0], 12),
        joint("upperarm_r", Some(8), [-0.2, 0.4, 0.0], 13),
        joint("lowerarm_r", Some(13), [-0.3, 0.0, 0.0], 14),
        joint("hand_r", Some(14), [-0.3, 0.0, 0.0], 15),
    ]);
    ir.inverse_bind = inverse_binds(&ir.joints);
    ir
}

fn x_rotation(angle: f32) -> [f32; 4] {
    let h = angle * 0.5;
    [euc_math::det::sin(h), 0.0, 0.0, euc_math::det::cos(h)]
}

fn keyed(node: u32, path: AnimPath, times: &[f32], values: Vec<f32>) -> AnimChannelIr {
    AnimChannelIr {
        node,
        path,
        interpolation: Interpolation::Linear,
        times: times.to_vec(),
        components: path.components() as u32,
        values,
    }
}

/// A looping leg cycle on the biped, keyed at 30 Hz: thighs swing `swing` radians about X in
/// opposite phase and the knees bend on the forward swing. With `travel` above zero the root
/// moves that far along +Z over the cycle (a root-motion clip).
pub fn biped_cycle(name: &str, duration: f32, swing: f32, travel: f32) -> AnimationIr {
    let frames = ((duration * 30.0).round() as usize).max(1);
    let times: Vec<f32> = (0..=frames)
        .map(|i| duration * i as f32 / frames as f32)
        .collect();
    let phase = |t: f32| std::f32::consts::TAU * t / duration.max(1e-6);
    let thigh = |t: f32, side: f32| x_rotation(side * swing * euc_math::det::sin(phase(t)));
    let calf = |t: f32, side: f32| {
        x_rotation(swing.abs() * (side * euc_math::det::sin(phase(t))).max(0.0))
    };
    let rot =
        |f: &dyn Fn(f32) -> [f32; 4]| -> Vec<f32> { times.iter().flat_map(|t| f(*t)).collect() };
    let mut channels = vec![
        keyed(2, AnimPath::Rotation, &times, rot(&|t| thigh(t, 1.0))),
        keyed(3, AnimPath::Rotation, &times, rot(&|t| calf(t, 1.0))),
        keyed(5, AnimPath::Rotation, &times, rot(&|t| thigh(t, -1.0))),
        keyed(6, AnimPath::Rotation, &times, rot(&|t| calf(t, -1.0))),
    ];
    if travel != 0.0 {
        let values = times
            .iter()
            .flat_map(|t| [0.0, 0.0, travel * t / duration.max(1e-6)])
            .collect();
        channels.push(keyed(0, AnimPath::Translation, &times, values));
    }
    AnimationIr {
        name: name.into(),
        duration,
        channels,
    }
}

/// A biped locomotion clip keyed at 30 Hz: the legs as [`biped_cycle`]; the root's speed goes
/// linearly from `speed_start` to `speed_end` (m/s) while it turns `turn` radians about +Y,
/// starting along +Z; position integrated at the key times.
pub fn biped_locomotion(
    name: &str,
    duration: f32,
    swing: f32,
    speed_start: f32,
    speed_end: f32,
    turn: f32,
) -> AnimationIr {
    let mut ir = biped_cycle(name, duration, swing, 0.0);
    let frames = ((duration * 30.0).round() as usize).max(1);
    let times: Vec<f32> = (0..=frames)
        .map(|i| duration * i as f32 / frames as f32)
        .collect();
    let span = duration.max(1e-6);
    let yaw = |t: f32| turn * t / span;
    let speed = |t: f32| speed_start + (speed_end - speed_start) * t / span;
    // Midpoint rule in 16 steps a key, summed in f64.
    const STEPS: usize = 16;
    let mut positions = Vec::with_capacity(times.len() * 3);
    let (mut x, mut z) = (0.0f64, 0.0f64);
    positions.extend([0.0, 0.0, 0.0]);
    for pair in times.windows(2) {
        let h = (pair[1] - pair[0]) / STEPS as f32;
        for k in 0..STEPS {
            let s = pair[0] + h * (k as f32 + 0.5);
            let (v, a) = (speed(s), yaw(s));
            x += f64::from(v * euc_math::det::sin(a) * h);
            z += f64::from(v * euc_math::det::cos(a) * h);
        }
        positions.extend([x as f32, 0.0, z as f32]);
    }
    let rotations = times
        .iter()
        .flat_map(|t| {
            let h = yaw(*t) * 0.5;
            [0.0, euc_math::det::sin(h), 0.0, euc_math::det::cos(h)]
        })
        .collect();
    ir.channels
        .push(keyed(0, AnimPath::Translation, &times, positions));
    ir.channels
        .push(keyed(0, AnimPath::Rotation, &times, rotations));
    ir
}

/// A held pose on the biped: thighs at `thigh` radians about X, knees bent by `knee`.
pub fn biped_pose(name: &str, duration: f32, thigh: f32, knee: f32) -> AnimationIr {
    let times = [0.0, duration];
    let hold = |q: [f32; 4]| -> Vec<f32> { q.iter().chain(q.iter()).copied().collect() };
    AnimationIr {
        name: name.into(),
        duration,
        channels: vec![
            keyed(2, AnimPath::Rotation, &times, hold(x_rotation(thigh))),
            keyed(3, AnimPath::Rotation, &times, hold(x_rotation(knee))),
            keyed(5, AnimPath::Rotation, &times, hold(x_rotation(thigh))),
            keyed(6, AnimPath::Rotation, &times, hold(x_rotation(knee))),
        ],
    }
}

/// A walker graph for [`biped`]: a `speed` blend space from `idle` to `walk` and a `still`
/// toggle into a `main` machine's `still` state.
pub const WALKER_GRAPH: &str = r#"(
    version: 1,
    name: "walker",
    parameters: [(name: "speed", kind: Float(0.0)), (name: "still", kind: Bool(false))],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk", notifies: [(time: 0.1, kind: Footstep("foot_l"))]))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk")], speed_sync: true)),
        (name: "main", node: Machine("main")),
    ],
    machines: [(
        name: "main",
        default: "moves",
        states: [(name: "moves", node: "moves"), (name: "still", node: "idle")],
        transitions: [
            (from: "moves", to: "still", duration: 0.2, when: [IsTrue("still")]),
            (from: "still", to: "moves", duration: 0.2, when: [IsFalse("still")]),
        ],
    )],
    root: "main",
)"#;

/// [`WALKER_GRAPH`] bound to the [`biped`] with its `idle` and `walk` clips, and foot IK for
/// the biped's legs.
pub fn walker() -> (std::sync::Arc<crate::BoundGraph>, crate::FootIk) {
    use std::sync::Arc;
    let skeleton = Arc::new(crate::Skeleton::from_ir(&biped()).expect("the biped is valid"));
    let clips: Vec<Arc<crate::AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        biped_cycle("walk", 1.0, 0.5, 0.0),
    ]
    .iter()
    .map(|c| Arc::new(crate::AnimClip::from_ir(c, &skeleton).expect("the clips fit the biped")))
    .collect();
    let graph = crate::AnimGraph::from_ron(WALKER_GRAPH)
        .expect("the walker graph parses")
        .bind(Arc::clone(&skeleton), |name| {
            clips.iter().find(|c| c.name == name).cloned()
        })
        .expect("the walker graph binds");
    let foot = crate::FootIk::from_names(
        &skeleton,
        "pelvis",
        ["thigh_l", "calf_l", "foot_l"],
        ["thigh_r", "calf_r", "foot_r"],
    )
    .expect("the biped has legs");
    (graph, foot)
}
