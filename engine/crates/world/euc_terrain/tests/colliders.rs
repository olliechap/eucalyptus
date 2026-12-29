//! TERR-03: the ground's colliders are the sampled surface, with its holes and its materials,
//! and things rest on them.

mod support;

use euc_kernel::JobSystem;
use euc_math::{Quat, Rng, StreamId, Vec3};
use euc_physics::{
    BodyDesc, ColliderDesc, CollisionLayer, MaterialTable, PhysicsMaterial, PhysicsMaterialId,
    PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, SurfaceType,
};
use euc_terrain::{
    HeightfieldTile, StreamedGround, Terrain, TerrainColliders, TerrainError, TerrainLayer,
    TerrainLayerId, TerrainTileKind,
};
use euc_world::CellPayloadKind;
use support::{cell, corner, down, grid, parts, physics, put, world, wp};

fn rng(name: &str) -> Rng {
    Rng::stream(3, StreamId::from_name(name))
}

fn kind(colliders: TerrainColliders) -> TerrainTileKind {
    TerrainTileKind::tiles(grid()).with_colliders(colliders)
}

fn terrain(world: &euc_ecs::World) -> &Terrain {
    world.resource::<Terrain>().unwrap()
}

#[test]
fn the_collider_is_the_sampled_surface() {
    let c = cell(0, 0);
    // Up and down by 1 m from sample to sample: every quad is as twisted as it gets.
    let tile = HeightfieldTile::new(parts(c, 129, -4, 320, |i, j| {
        ((i + j) % 2 * 16 + i % 5 * 3) as u16
    }))
    .unwrap();
    for quad in 0..128 * 128u16 {
        let (i, j) = (quad % 128, quad / 128);
        let h = |i, j| tile.height(i, j).unwrap();
        let ours = 0.5 * (h(i + 1, j) + h(i, j + 1));
        let other = 0.5 * (h(i, j) + h(i + 1, j + 1));
        assert!((ours - other).abs() >= 0.1, "{i} {j} is flat");
    }
    let mut kind = kind(TerrainColliders::new());
    let mut world = world(0, PhysicsWorldDesc::default());
    put(&mut kind, &mut world, &tile);
    let at = corner(c);
    let mut rng = rng("surface");
    let whole = |rng: &mut Rng| f64::from(rng.next_u32() % 128);
    let part = |rng: &mut Rng| 128.0 * f64::from(rng.f32());
    for n in 0..2_000 {
        let (x, z) = match n % 4 {
            0 => (whole(&mut rng) + 0.5, whole(&mut rng) + 0.5),
            1 => (whole(&mut rng), part(&mut rng)),
            2 => (part(&mut rng), whole(&mut rng)),
            _ => (part(&mut rng), part(&mut rng)),
        };
        let (x, z) = (at.x + x, at.z + z);
        let hit = down(&world, x, z).unwrap_or_else(|| panic!("ray {n} fell through"));
        let height = terrain(&world).sample(wp(x, 0.0, z)).height_m;
        let off = (hit.position.0.y - height).abs();
        assert!(off < 1e-3, "ray {n}: {off} m off");
    }
}

/// Gentle seeded hills, with grades up to 20%, by world metres from the first cell's corner.
fn hill(x: f64, z: f64) -> f64 {
    let wave = |per: f64, amp: f64, along: f64| amp * (along / per).sin();
    // The grades add up to 0.05 + 0.08 + 0.065 of the way along each.
    30.0 + wave(40.0, 2.0, x + 7.0) + wave(25.0, 2.0, 0.6 * x + 0.8 * z) + wave(9.0, 0.6, z - 3.0)
}

const STEP: f64 = 1.0 / 512.0;

/// The hills' tile `dx`, `dz` cells on, `lower` steps too low.
fn hill_tile(dx: u32, dz: u32, lower: i32) -> HeightfieldTile {
    let offset = 20 * 512;
    HeightfieldTile::new(parts(cell(dx, dz), 129, -9, offset - lower, |i, j| {
        let (x, z) = (dx as usize * 128 + i, dz as usize * 128 + j);
        ((hill(x as f64, z as f64) / STEP).round() - f64::from(offset)) as u16
    }))
    .unwrap()
}

/// A world with four tiles of hills, `lower` steps lower than [`hill_tile`]'s.
fn hills(lower: i32, desc: PhysicsWorldDesc) -> euc_ecs::World {
    let mut kind = kind(TerrainColliders::new());
    let mut world = world(0, desc);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        put(&mut kind, &mut world, &hill_tile(dx, dz, lower));
    }
    world
}

#[test]
fn neighbours_leave_no_gap() {
    let world = hills(0, PhysicsWorldDesc::default());
    let at = corner(cell(0, 0));
    let mut rng = rng("gap");
    let edge = (0..500).map(|_| (128.0, 128.0 * f64::from(rng.f32())));
    for (x, z) in edge.chain([(128.0, 128.0)]) {
        let hit = down(&world, at.x + x, at.z + z);
        let hit = hit.unwrap_or_else(|| panic!("a gap at {x}, {z}"));
        let height = terrain(&world).sample(wp(at.x + x, 0.0, at.z + z)).height_m;
        assert!((hit.position.0.y - height).abs() < 1e-3, "{x}, {z}");
    }
}

fn surface(name: &str, surface: u16) -> PhysicsMaterial {
    PhysicsMaterial {
        name: name.into(),
        surface: SurfaceType(surface),
        ..PhysicsMaterial::default()
    }
}

fn layer(id: u16, name: &str, surface: u16) -> TerrainLayer {
    let mut layer = TerrainLayer::new(TerrainLayerId(id), name, [0.5; 3]);
    layer.surface = surface;
    layer
}

#[test]
fn every_quad_reports_its_layers_material() {
    let c = cell(0, 0);
    let layers = vec![
        layer(5, "grass", 4),
        layer(2, "rock", 9),
        layer(7, "sand", 1),
        layer(3, "asphalt", 6),
    ];
    let mut materials = MaterialTable::new();
    for (name, id) in [("rock", 9), ("sand", 1), ("asphalt", 6), ("grass", 4)] {
        materials.add(surface(name, id)).unwrap();
    }
    let mut rng = rng("materials");
    let mut parts = parts(c, 129, -4, 0, |i, j| ((i * 7 + j * 3) % 9) as u16);
    parts.layer_ids = layers.iter().map(|l| l.id).collect();
    parts.quad_material = (0..128 * 128).map(|_| (rng.next_u32() % 4) as u8).collect();
    parts.holes = (0..128 * 128 / 8)
        .map(|_| (rng.next_u32() & rng.next_u32() & rng.next_u32()) as u8)
        .collect();
    let tile = HeightfieldTile::new(parts).unwrap();

    let colliders = TerrainColliders::from_layers(&layers, &materials)
        .unwrap()
        .on_layer(CollisionLayer::new(3).unwrap())
        .with_user_tag(77);
    let mut world = world(
        0,
        PhysicsWorldDesc {
            materials: materials.clone(),
            ..PhysicsWorldDesc::default()
        },
    );
    let mut ground = Terrain::new(grid());
    ground.set_layers(layers).unwrap();
    world.insert_resource(ground);
    put(&mut kind(colliders), &mut world, &tile);

    let (mut cut, at) = (0, corner(c));
    for quad in 0..128 * 128u16 {
        let (qx, qz) = (quad % 128, quad / 128);
        let (x, z) = (at.x + f64::from(qx) + 0.5, at.z + f64::from(qz) + 0.5);
        let hit = down(&world, x, z);
        let ground = terrain(&world).surface_at(wp(x, 0.0, z));
        if tile.is_hole(qx, qz) {
            assert!(hit.is_none() && ground.is_none(), "{qx} {qz} is cut out");
            cut += 1;
            continue;
        }
        let hit = hit.unwrap();
        assert_eq!(
            Some(materials.get(hit.material).surface.0),
            ground,
            "{qx} {qz}"
        );
        assert_eq!(hit.user_tag, 77);
    }
    assert!(cut > 1_000, "{cut}");
    let info = physics(&world).query();
    let hit = (0..128)
        .find_map(|i| down(&world, at.x + f64::from(i) + 0.5, at.z + 0.5))
        .unwrap();
    let info = info.collider_info(hit.collider).unwrap();
    assert_eq!(info.layer.index(), 3);
    // The tile's own is the heaviest layer's: grass, the fourth material added.
    assert_eq!(info.material, PhysicsMaterialId(4));
}

#[test]
fn a_layers_material_is_found_by_its_surface() {
    let mut materials = MaterialTable::new();
    let first = materials.add(surface("wet rock", 9)).unwrap();
    let second = materials.add(surface("dry rock", 9)).unwrap();
    let layers = [
        layer(1, "rock", 9),
        layer(2, "cliff", 9),
        layer(3, "earth", 0),
    ];
    // Four strips of quads: rock, cliff, earth and a layer the colliders do not know.
    let mut strips = parts(cell(0, 0), 129, 0, 0, |_, _| 0);
    strips.layer_ids = [1, 2, 3, 8].map(TerrainLayerId).to_vec();
    strips.quad_material = (0..128 * 128).map(|at| (at % 128 / 32) as u8).collect();
    let strips = HeightfieldTile::new(strips).unwrap();
    let found = |colliders: TerrainColliders| {
        let mut world = world(0, PhysicsWorldDesc::default());
        put(&mut kind(colliders), &mut world, &strips);
        let at = corner(cell(0, 0));
        [16.5, 48.5, 80.5, 112.5].map(|x| down(&world, at.x + x, at.z + 9.5).unwrap().material)
    };
    let default = PhysicsMaterialId::DEFAULT;
    let by_surface = TerrainColliders::from_layers(&layers, &materials).unwrap();
    assert_eq!(found(by_surface.clone()), [first, first, default, default]);
    let cliff = by_surface.with_material(TerrainLayerId(2), second);
    assert_eq!(found(cliff), [first, second, default, default]);
    assert_eq!(found(TerrainColliders::new()), [default; 4]);
    // A surface that no material has is refused by the layer's name.
    let err = TerrainColliders::from_layers(&[layer(4, "ice", 30)], &materials).unwrap_err();
    assert_eq!(
        err,
        TerrainError::NoSurfaceMaterial {
            layer: "ice".into(),
            surface: 30
        }
    );
    assert!(err.to_string().contains("\"ice\""), "{err}");
}

#[test]
fn a_hero_tile_gets_its_collider() {
    let c = cell(0, 0);
    let mut heights = rng("hero");
    let steps: Vec<u16> = (0..513 * 513)
        .map(|_| (heights.next_u32() % 200) as u16)
        .collect();
    let tile = HeightfieldTile::new(parts(c, 513, -9, 0, |i, j| steps[j * 513 + i])).unwrap();
    let mut world = world(0, PhysicsWorldDesc::default());
    put(&mut kind(TerrainColliders::new()), &mut world, &tile);
    let at = corner(c);
    for _ in 0..200 {
        let (x, z) = (heights.f32(), heights.f32());
        let (x, z) = (at.x + 128.0 * f64::from(x), at.z + 128.0 * f64::from(z));
        let hit = down(&world, x, z).unwrap();
        let height = terrain(&world).sample(wp(x, 0.0, z)).height_m;
        assert!((hit.position.0.y - height).abs() < 1e-3);
    }
}

#[test]
fn a_sweep_that_starts_in_the_ground_reports_a_cell_it_touches() {
    // A checkerboard of two materials, and a capsule sunk a little into quad (40, 60).
    let mut board = parts(cell(0, 0), 129, 0, 0, |_, _| 0);
    board.layer_ids = vec![TerrainLayerId(0), TerrainLayerId(1)];
    board.quad_material = (0..128 * 128)
        .map(|at| u8::from(at != 60 * 128 + 40))
        .collect();
    let colliders = TerrainColliders::new()
        .with_material(TerrainLayerId(0), PhysicsMaterialId(1))
        .with_material(TerrainLayerId(1), PhysicsMaterialId(2));
    let mut world = world(0, PhysicsWorldDesc::default());
    let board = HeightfieldTile::new(board).unwrap();
    put(&mut kind(colliders), &mut world, &board);
    let at = corner(cell(0, 0));
    let hit = physics(&world).query().sweep(
        &ShapeRef::capsule(0.5, 0.2),
        wp(at.x + 40.5, 0.65, at.z + 60.5),
        Quat::IDENTITY,
        Vec3::new(0.0, -1.0, 0.0),
        1.0,
        &QueryFilter::default(),
    );
    let hit = hit.unwrap();
    assert!(hit.penetrating, "{hit:?}");
    assert_eq!(hit.material, PhysicsMaterialId(1), "{hit:?}");
}

/// A place in metres, for the ground's own arithmetic.
#[derive(Clone, Copy)]
struct V([f64; 3]);

impl V {
    fn dot(self, o: V) -> f64 {
        (0..3).map(|k| self.0[k] * o.0[k]).sum()
    }

    fn cross(self, o: V) -> V {
        let (a, b) = (self.0, o.0);
        V([0, 1, 2].map(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3]))
    }
}

impl std::ops::Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V([0, 1, 2].map(|k| self.0[k] + o.0[k]))
    }
}

impl std::ops::Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V([0, 1, 2].map(|k| self.0[k] - o.0[k]))
    }
}

impl std::ops::Mul<f64> for V {
    type Output = V;
    fn mul(self, by: f64) -> V {
        V(self.0.map(|c| c * by))
    }
}

/// The nearest point to `p` on the triangle `a`, `b`, `c` (Ericson, Real-Time Collision
/// Detection, 5.1.5).
fn nearest(p: V, [a, b, c]: [V; 3]) -> V {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let scale = 1.0 / (va + vb + vc);
    a + ab * (vb * scale) + ac * (vc * scale)
}

const RADIUS: f64 = 0.25;

/// Drops `count` balls on the hills, whose colliders are `lower` steps too low, and gives the
/// worst error of a ball's distance to the ground and whether one ended under it.
fn dropped(count: u32, lower: i32) -> (f64, bool) {
    let mut world = hills(lower, PhysicsWorldDesc::default());
    let at = corner(cell(0, 0));
    let tiles = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dz)| hill_tile(dx, dz, 0));
    // The ground's height at a sample of the four tiles, from the tiles alone.
    let height = |i: u32, j: u32| {
        let (dx, dz) = ((i / 128).min(1), (j / 128).min(1));
        let tile = &tiles[(dz * 2 + dx) as usize];
        tile.height((i - dx * 128) as u16, (j - dz * 128) as u16)
            .unwrap()
    };
    let mut rng = rng("balls");
    let physics = world.resource_mut::<PhysicsWorld>().unwrap();
    let mut balls = Vec::new();
    for n in 0..count {
        // 7.5 m apart, so that none meets another.
        let mut off = || 3.0 * f64::from(rng.f32());
        let (x, z) = (
            8.0 + f64::from(n % 32) * 7.5 + off(),
            8.0 + f64::from(n / 32) * 7.5 + off(),
        );
        let desc = BodyDesc {
            angular_damping: 5.0,
            ..BodyDesc::dynamic(wp(at.x + x, hill(x, z) + 1.0 + RADIUS, at.z + z))
        };
        let ball = physics.create_body(&desc).unwrap();
        let shape = ColliderDesc::new(ShapeRef::sphere(RADIUS as f32));
        physics.attach_collider(ball, &shape).unwrap();
        balls.push(ball);
    }
    let jobs = JobSystem::new(0);
    for _ in 0..300 {
        physics.step(&jobs, 1.0 / 60.0);
    }
    let (mut worst, mut is_under) = (0.0f64, false);
    for ball in balls {
        let p = physics.body_pose(ball).unwrap().0 .0;
        let p = V([p.x - at.x, p.y, p.z - at.z]);
        let corner = |i: u32, j: u32| V([f64::from(i), height(i, j), f64::from(j)]);
        let mut gap = f64::INFINITY;
        for j in p.0[2] as u32 - 1..=p.0[2] as u32 + 1 {
            for i in p.0[0] as u32 - 1..=p.0[0] as u32 + 1 {
                let (a, b) = (corner(i + 1, j), corner(i, j + 1));
                for t in [[corner(i, j), b, a], [b, corner(i + 1, j + 1), a]] {
                    let near = nearest(p, t);
                    let d = (p - near).dot(p - near).sqrt();
                    if d < gap {
                        gap = d;
                        // The triangles face up, so what is over one is over its plane.
                        is_under |= (t[1] - t[0]).cross(t[2] - t[0]).dot(p - t[0]) <= 0.0;
                    }
                }
            }
        }
        worst = worst.max((gap - RADIUS).abs());
    }
    (worst, is_under)
}

#[test]
fn spheres_rest_on_the_ground() {
    let (worst, is_under) = dropped(1_000, 0);
    println!("worst: {:.2} mm", worst * 1e3);
    assert!(worst < 0.01 && !is_under, "{worst} m, under: {is_under}");
    // The control: colliders 2 cm lower than the ground.
    let (worst, _) = dropped(50, (0.02 / STEP).round() as i32);
    assert!(worst > 0.01, "{worst} m");
}

#[test]
fn a_kind_without_colliders_puts_none_in_physics() {
    let mut plain = TerrainTileKind::tiles(grid());
    let mut far = TerrainTileKind::far_tiles(grid()).with_colliders(TerrainColliders::new());
    let mut world = world(0, PhysicsWorldDesc::default());
    put(&mut plain, &mut world, &hill_tile(0, 0, 0));
    let up = euc_world::CellId::new(1, cell(0, 0).x() / 2, cell(0, 0).y() / 2, 0).unwrap();
    let mut coarse = parts(up, 129, 0, 0, |_, _| 0);
    coarse.spacing_m = 2.0;
    put(&mut far, &mut world, &HeightfieldTile::new(coarse).unwrap());
    assert_eq!(terrain(&world).far_cells().count(), 1);
    assert_eq!(physics(&world).static_batches(), 0);
    assert!(world.resource::<StreamedGround>().is_none());
    plain.on_deactivate(cell(0, 0), &mut world);
}
