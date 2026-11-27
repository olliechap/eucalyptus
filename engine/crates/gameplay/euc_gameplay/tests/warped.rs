//! Warped moves (ANIM-24): vaults and door approaches as root-motion montages bent onto the
//! movement's own targets. Generic rigs and greyboxes only.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::*;
use euc_ecs::Entity;
use euc_gameplay::harness::{wp, GreyboxBuilder, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_reflect::LocKey;

const GRAPH: &str = r#"(
    version: 1,
    name: "traversal",
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "body", node: Slot(name: "full", input: "idle")),
    ],
    root: "body",
    montages: [
        (name: "vault", clip: "vault", slot: "full", blend_in: 0.05, blend_out: 0.05,
         root_motion: true),
        (name: "door", clip: "door", slot: "full", blend_in: 0.1, blend_out: 0.1,
         root_motion: true, notifies: [(time: 1.2, kind: Cue("open"))]),
        (name: "still", clip: "idle", slot: "full", root_motion: true),
    ],
)"#;

/// A clip on the biped whose root follows `keys` (time, [x, y, z]) in the rig's frame (+Z
/// forward), linearly.
fn rooted(name: &str, duration: f32, keys: &[(f32, [f32; 3])]) -> euc_animation::AnimClip {
    let skel = Skeleton::from_ir(&biped()).unwrap();
    let mut ir = biped_cycle(name, duration, 0.3, 1.0);
    let root = ir
        .channels
        .iter_mut()
        .find(|c| c.node == 0)
        .expect("the cycle moves its root");
    root.times = keys.iter().map(|k| k.0).collect();
    root.values = keys.iter().flat_map(|k| k.1).collect();
    AnimClip::from_ir(&ir, &skel).unwrap()
}

fn graph() -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let idle = AnimClip::from_ir(&biped_pose("idle", 2.0, 0.0, 0.05), &skel).unwrap();
    // Up first, then across, then a little down: a vault's arc. 1.8 m level in 0.6 s.
    let vault = rooted(
        "vault",
        0.6,
        &[
            (0.0, [0.0, 0.0, 0.0]),
            (0.2, [0.0, 1.15, 0.0]),
            (0.45, [0.0, 1.15, 1.4]),
            (0.6, [0.0, 1.05, 1.8]),
        ],
    );
    // A metre's walk up to the door in a second, then still while the hand opens it.
    let door = rooted(
        "door",
        1.5,
        &[
            (0.0, [0.0, 0.0, 0.0]),
            (1.0, [0.0, 0.0, 1.0]),
            (1.5, [0.0, 0.0, 1.0]),
        ],
    );
    let clips: BTreeMap<String, Arc<AnimClip>> = [idle, vault, door]
        .into_iter()
        .map(|c| (c.name.clone(), Arc::new(c)))
        .collect();
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

fn idle() -> MoveIntent {
    MoveIntent::idle_at(FACE_PLUS_X)
}

fn fwd() -> MoveIntent {
    MoveIntent::forward_at(FACE_PLUS_X)
}

/// A world with `greybox`, a grounded pawn at `feet` with the traversal graph, and combat
/// (for interaction).
fn animated(
    workers: usize,
    params: MovementParams,
    greybox: &GreyboxBuilder,
    feet: WorldPos,
    yaw: f32,
) -> TraversalHarness {
    let mut h = TraversalHarness::new(
        workers,
        params,
        greybox,
        RespawnRules { kill_height: -10.0 },
        feet,
        yaw,
    )
    .unwrap();
    for _ in 0..30 {
        h.step(MoveIntent::idle_at(yaw));
    }
    assert!(h.movement().is_some_and(|m| m.grounded));
    AnimationPlugin::default().install(&mut h.world);
    CombatPlugin.install(&mut h.world);
    let pawn = h.pawn;
    h.world
        .insert(pawn, AnimGraphInstance::new(graph()))
        .unwrap();
    h.world.insert(pawn, Pose::default()).unwrap();
    // The fixture rig faces +Z; pawns face -Z.
    h.world
        .insert(pawn, ModelFacing(std::f32::consts::PI))
        .unwrap();
    h
}

fn floor() -> GreyboxBuilder {
    GreyboxBuilder::new().block(wp(-20.0, -1.0, -10.0), wp(40.0, 0.0, 10.0), 0)
}

fn vault_params() -> MovementParams {
    MovementParams {
        // Both boxes are vaulted over, not mantled onto.
        vault_max_depth: 1.3,
        ..MovementParams::default()
    }
}

const BOX_NEAR: f64 = 9.7;
const BOX_TOP: f64 = 0.9;

/// What a vault run saw.
struct VaultRun {
    /// The plan's landing point, from a pawn without montages.
    planned: Option<WorldPos>,
    /// Where a warped move ended, and how.
    ended: Option<WarpedMoveEnded>,
    /// The lowest feet height while the capsule was over the box.
    lowest_over_box: f64,
    trace_hash: u64,
}

/// Walks a pawn at the box `depth` deep and jumps into it; with `montages` the vault is warped.
fn vault(workers: usize, depth: f64, montages: Option<TraversalMontages>) -> VaultRun {
    let boxes = floor().block(
        wp(BOX_NEAR, 0.0, -2.0),
        wp(BOX_NEAR + depth, BOX_TOP, 2.0),
        0,
    );
    let mut h = animated(
        workers,
        vault_params(),
        &boxes,
        wp(0.0, 0.0, 0.0),
        FACE_PLUS_X,
    );
    let pawn = h.pawn;
    if let Some(m) = montages {
        h.world.insert(pawn, m).unwrap();
    }
    let radius = f64::from(vault_params().radius);
    let mut run = VaultRun {
        planned: None,
        ended: None,
        lowest_over_box: f64::INFINITY,
        trace_hash: 0,
    };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut jumped = false;
    for _ in 0..240 {
        let intent = if !jumped && h.position().0.x >= 8.9 {
            jumped = true;
            fwd().with_jump()
        } else {
            fwd()
        };
        let s = h.step(intent);
        if let Some(plan) = h.movement().and_then(|m| m.mantle) {
            run.planned.get_or_insert(plan.to);
        }
        for e in h.world.read_events::<WarpedMoveEnded>() {
            run.ended.get_or_insert(e);
        }
        let x = s.position.0.x;
        if x > BOX_NEAR - radius && x < BOX_NEAR + depth + radius {
            run.lowest_over_box = run.lowest_over_box.min(s.position.0.y);
        }
        for v in [s.position.0.x, s.position.0.y, s.position.0.z] {
            for b in v.to_bits().to_le_bytes() {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    assert!(jumped);
    run.trace_hash = hash;
    run
}

fn vault_montages() -> TraversalMontages {
    TraversalMontages {
        vault: Some(WarpedMontage::new("vault", [0.0, 0.6])),
        mantle: None,
    }
}

#[test]
fn one_vault_montage_lands_on_the_plan_over_two_depths() {
    for depth in [0.6, 1.2] {
        let path = vault(0, depth, None);
        let planned = path.planned.expect("the path vaults");
        assert!(path.ended.is_none());
        let warped = vault(0, depth, Some(vault_montages()));
        assert!(warped.planned.is_none(), "the warp replaced the path");
        let ended = warped.ended.expect("the warped vault ended");
        assert_eq!(ended.kind, WarpedMoveKind::Vault);
        assert_eq!(ended.end, WarpedMoveEnd::Finished);
        let miss = ended.at.relative_to(planned).length();
        assert!(miss < 0.01, "depth {depth}: landed {miss} m from the plan");
        // Over the box the feet never sank into it.
        assert!(
            warped.lowest_over_box > BOX_TOP - 0.01,
            "depth {depth}: feet at {} over the box",
            warped.lowest_over_box
        );
    }
}

#[test]
fn warped_vaults_repeat_across_worker_counts() {
    let a = vault(0, 0.6, Some(vault_montages()));
    let b = vault(4, 0.6, Some(vault_montages()));
    assert_eq!(a.trace_hash, b.trace_hash);
    assert!(a.ended.is_some());
}

#[test]
fn a_warp_that_cannot_be_placed_keeps_the_path() {
    // A montage the graph does not have: the pawn vaults on the planned path.
    let unknown = TraversalMontages {
        vault: Some(WarpedMontage::new("cartwheel", [0.0, 0.6])),
        mantle: None,
    };
    let run = vault(0, 0.6, Some(unknown));
    assert!(run.planned.is_some());
    assert!(run.ended.is_none());

    // Directly: refusals, each leaving the pawn as it was.
    let mut h = animated(
        0,
        MovementParams::default(),
        &floor(),
        wp(0.0, 0.0, 0.0),
        FACE_PLUS_X,
    );
    let pawn = h.pawn;
    let before = h.movement().unwrap().mode;
    let ahead = wp(1.0, 0.0, 0.0);
    let try_ = |h: &mut TraversalHarness, m: WarpedMontage, to: WorldPos| {
        start_warped_move(
            &mut h.world,
            pawn,
            WarpedMoveKind::Other,
            &m,
            to,
            FACE_PLUS_X,
            Vec3::ZERO,
            None,
        )
    };
    assert_eq!(
        try_(&mut h, WarpedMontage::new("cartwheel", [0.0, 1.0]), ahead),
        Err(WarpRefusal::NoMontage)
    );
    assert_eq!(
        try_(&mut h, WarpedMontage::new("door", [0.5, 2.0]), ahead),
        Err(WarpRefusal::BadWindow)
    );
    // No level motion in the window cannot reach a metre ahead.
    assert_eq!(
        try_(&mut h, WarpedMontage::new("still", [0.0, 1.0]), ahead),
        Err(WarpRefusal::OutOfScale)
    );
    // A metre's walk is not stretched to eight.
    assert_eq!(
        try_(
            &mut h,
            WarpedMontage::new("door", [0.0, 1.0]),
            wp(8.0, 0.0, 0.0)
        ),
        Err(WarpRefusal::OutOfScale)
    );
    assert_eq!(h.movement().unwrap().mode, before);
    assert!(h.world.get::<WarpedMove>(pawn).is_none());
    assert!(h.world.get::<MotionWarp>(pawn).is_none());
    h.world.insert(pawn, ExternalStep).unwrap();
    assert_eq!(
        try_(&mut h, WarpedMontage::new("door", [0.0, 1.0]), ahead),
        Err(WarpRefusal::Predicted)
    );
}

// ----- Doors -----

const DOOR_X: f64 = 5.0;

/// A door at x = 5 whose +Z faces -X, with its handle 0.4 m along its +X (world -Z... turned)
/// at 1 m.
fn door_transform() -> WorldTransform {
    WorldTransform {
        position: wp(DOOR_X, 1.0, 0.0),
        rotation: Quat::from_axis_angle(Vec3::UP, -std::f32::consts::FRAC_PI_2),
    }
}

fn door_use() -> WarpedUse {
    WarpedUse {
        approach: WarpedMontage::new("door", [0.0, 1.0]),
        handle: Vec3::new(0.4, 0.0, 0.0),
        stand_off_m: 0.6,
        cue: "open".into(),
    }
}

fn spawn_door(h: &mut TraversalHarness) -> Entity {
    let door = h.world.spawn();
    h.world.insert(door, door_transform()).unwrap();
    h.world
        .insert(
            door,
            Interactable {
                prompt: LocKey::from_id("prompt.door"),
                hold_secs: 0.0,
                range_m: 4.0,
                required_tags: Vec::new(),
                action: InteractAction::Toggle { on: false },
                enabled: true,
            },
        )
        .unwrap();
    h.world.insert(door, door_use()).unwrap();
    let i = Interactor {
        reach_m: 4.0,
        ..Interactor::default()
    };
    h.world.insert(h.pawn, i).unwrap();
    door
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let a = a.rem_euclid(tau);
    if a > std::f32::consts::PI {
        a - tau
    } else {
        a
    }
}

/// The stand point and facing for a pawn on the -X side of the door.
fn stand() -> (WorldPos, f32) {
    use_stand_point(&door_transform(), &door_use(), wp(0.0, 0.0, 0.0))
}

#[test]
fn the_stand_point_is_in_front_of_the_handle_on_the_users_side() {
    let t = door_transform();
    let handle = t.position.offset(t.rotation.rotate(door_use().handle));
    let (at, yaw) = stand();
    assert!((at.0.x - (handle.0.x - 0.6)).abs() < 1e-5, "{at:?}");
    assert!((at.0.z - handle.0.z).abs() < 1e-5, "{at:?}");
    assert_eq!(at.0.y, 0.0);
    // Facing +X, toward the handle.
    assert!(wrap(yaw - FACE_PLUS_X).abs() < 1e-5, "{yaw}");
    // From the far side it flips.
    let (far, far_yaw) = use_stand_point(&t, &door_use(), wp(9.0, 0.0, 0.0));
    assert!((far.0.x - (handle.0.x + 0.6)).abs() < 1e-5, "{far:?}");
    assert!(wrap(far_yaw - FACE_PLUS_X - std::f32::consts::PI).abs() < 1e-5);
}

/// Every `Interacted` and `WarpedMoveEnded` of the run, and the pawn's feet and yaw when the
/// door opened.
struct DoorRun {
    outcomes: Vec<InteractOutcome>,
    ended: Vec<WarpedMoveEnded>,
    opened_at: Option<(WorldPos, f32)>,
    max_x: f64,
    montage_after: Option<f32>,
    /// The feet's height when the use was asked for.
    start_y: f64,
}

fn approach(greybox: GreyboxBuilder, start: WorldPos, yaw: f32) -> DoorRun {
    let mut h = animated(0, MovementParams::default(), &greybox, start, yaw);
    let door = spawn_door(&mut h);
    let pawn = h.pawn;
    let start_y = h.position().0.y;
    request_use(&mut h.world, pawn, door);
    let mut run = DoorRun {
        start_y,
        outcomes: Vec::new(),
        ended: Vec::new(),
        opened_at: None,
        max_x: f64::NEG_INFINITY,
        montage_after: None,
    };
    for _ in 0..150 {
        let s = h.step(MoveIntent::idle_at(yaw));
        run.max_x = run.max_x.max(s.position.0.x);
        for e in h.world.read_events::<Interacted>() {
            assert_eq!((e.user, e.target), (pawn, door));
            if matches!(e.outcome, InteractOutcome::Toggled { .. }) {
                let t = h.world.get::<WorldTransform>(pawn).unwrap();
                let facing = h.movement().unwrap().facing_yaw;
                // The entity's rotation is the facing.
                let q = Quat::from_axis_angle(Vec3::UP, facing);
                assert!((q.dot(t.rotation).abs() - 1.0).abs() < 1e-5);
                run.opened_at = Some((t.position, facing));
            }
            run.outcomes.push(e.outcome);
        }
        run.ended.extend(h.world.read_events::<WarpedMoveEnded>());
    }
    run.montage_after = h
        .world
        .get::<AnimGraphInstance>(pawn)
        .unwrap()
        .montage_time("door");
    assert!(h.world.get::<WarpedMove>(pawn).is_none());
    assert!(h.world.get::<MotionWarp>(pawn).is_none());
    assert!(h.movement().unwrap().grounded, "handed back and landed");
    run
}

#[test]
fn a_door_montage_starts_at_the_handle_from_three_angles() {
    let (at, yaw) = stand();
    for angle_deg in [-50.0f32, 0.0, 50.0] {
        // 1.5 m out from the stand point, swung round it; facing 30° off the door.
        let swing = Quat::from_axis_angle(Vec3::UP, angle_deg.to_radians());
        let start = at.offset(swing.rotate(Vec3::new(-1.5, 0.0, 0.0)));
        let run = approach(floor(), start, FACE_PLUS_X + 0.5);
        assert_eq!(
            run.outcomes,
            [
                InteractOutcome::Approaching,
                InteractOutcome::Toggled { on: true }
            ],
            "from {angle_deg}°"
        );
        let (feet, facing) = run.opened_at.unwrap();
        let miss = feet.relative_to(at);
        let level = (miss.x * miss.x + miss.z * miss.z).sqrt();
        assert!(level < 0.01, "from {angle_deg}°: {level} m off");
        // The stand point is at the feet's height (one skin over the floor).
        let up = feet.0.y - run.start_y;
        assert!(up.abs() < 0.01, "from {angle_deg}°: {up} m up");
        let turn = wrap(facing - yaw).abs().to_degrees();
        assert!(turn < 1.0, "from {angle_deg}°: {turn}° off");
        assert_eq!(run.ended.len(), 1);
        assert_eq!(run.ended[0].end, WarpedMoveEnd::Finished);
    }
}

#[test]
fn a_blocked_warp_ends_without_tunnelling() {
    let (at, _) = stand();
    let start = at.offset(Vec3::new(-1.5, 0.0, 0.0));
    // A wall across the way, 0.2 m thick, halfway.
    let wall_x = at.0.x - 0.75;
    let walled = floor().block(wp(wall_x - 0.1, 0.0, -3.0), wp(wall_x + 0.1, 2.5, 3.0), 0);
    let run = approach(walled, start, FACE_PLUS_X);
    assert_eq!(
        run.outcomes,
        [InteractOutcome::Approaching, InteractOutcome::Refused]
    );
    assert_eq!(run.ended.len(), 1);
    assert_eq!(run.ended[0].end, WarpedMoveEnd::Blocked);
    let radius = f64::from(MovementParams::default().radius);
    assert!(
        run.max_x < wall_x - 0.1 - radius + 0.02,
        "the capsule reached x {} past the wall's face {}",
        run.max_x + radius,
        wall_x - 0.1
    );
    assert!(run.opened_at.is_none());
    assert_eq!(run.montage_after, None, "the montage was stopped");
}

#[test]
fn a_use_without_a_graph_acts_at_once() {
    let mut h = TraversalHarness::new(
        0,
        MovementParams::default(),
        &floor(),
        RespawnRules { kill_height: -10.0 },
        wp(3.0, 0.0, 0.0),
        FACE_PLUS_X,
    )
    .unwrap();
    CombatPlugin.install(&mut h.world);
    let door = spawn_door(&mut h);
    let pawn = h.pawn;
    h.step(idle());
    request_use(&mut h.world, pawn, door);
    h.step(idle());
    let events = h.world.read_events::<Interacted>();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, InteractOutcome::Toggled { on: true });
}
