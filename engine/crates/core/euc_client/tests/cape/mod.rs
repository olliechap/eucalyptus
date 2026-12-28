//! A generated character with a cape for the garment tests: animation's biped, padded with
//! capsules, in a cape of 20 by 30 vertices that hangs from its shoulders. Its walk swings the
//! legs back into the cape and twists the shoulders, so the pins move in model space.

#![allow(dead_code)] // Each test binary uses its own part.

use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle, biped_pose};
use euc_animation::{
    AnimClip, AnimConfig, AnimGraph, AnimGraphInstance, AnimationPlugin, BoundGraph, Pose, Skeleton,
};
use euc_asset_pipeline::ir::{AnimChannelIr, AnimPath, AnimationIr, Interpolation};
use euc_char_render::{
    CharacterCloth, CharacterClothDesc, CharacterFeature, CharacterMeshId, Characters, ClothPart,
    SkinnedCharacter,
};
use euc_client::{
    install_character_cloth, install_character_poses, wear_garment, CharacterClothStats, ClothBody,
    ClothCapsule, ClothQualityFeed,
};
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{
    ClothDesc, ClothMesh, PhysicsPlugin, PhysicsWorldDesc, PreviousTransform, SimJobs,
    TickRecorder, WorldTransform,
};
use euc_renderer::{MaterialId, MeshData, Renderer, RendererDesc};
use euc_rhi::Device;

pub const COLUMNS: u32 = 20;
pub const ROWS: u32 = 30;
/// Metres from the pins to the lower edge.
pub const LENGTH: f32 = 1.0;
/// How far behind the spine it hangs.
pub const BEHIND: f32 = 0.2;
pub const SHOULDERS: f32 = 1.5;
pub const DT: f32 = 1.0 / 60.0;
const PELVIS: u16 = 1;
const SPINE: u16 = 8;

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn capsule(joint: u16, from: Vec3, to: Vec3, radius: f32) -> ClothCapsule {
    ClothCapsule {
        joint,
        from,
        to,
        radius,
    }
}

/// The figure's body.
pub fn capsules() -> Vec<ClothCapsule> {
    let mut out = vec![
        capsule(SPINE, v(0.0, -0.15, 0.0), v(0.0, 0.2, 0.0), 0.14),
        capsule(SPINE, v(-0.16, 0.33, 0.0), v(0.16, 0.33, 0.0), 0.07),
        capsule(PELVIS, v(-0.06, 0.0, 0.0), v(0.06, 0.0, 0.0), 0.13),
        capsule(9, v(0.0, 0.1, 0.0), v(0.0, 0.1, 0.0), 0.11),
    ];
    for thigh in [2, 5] {
        out.push(capsule(thigh, Vec3::ZERO, v(0.0, -0.4, 0.0), 0.085));
        out.push(capsule(thigh + 1, Vec3::ZERO, v(0.0, -0.4, 0.0), 0.06));
    }
    out
}

pub fn skeleton() -> Arc<Skeleton> {
    Arc::new(Skeleton::from_ir(&biped()).unwrap())
}

/// `clip` with the shoulders twisting `twist` radians either way, against the legs.
fn twisted(mut clip: AnimationIr, twist: f32) -> AnimationIr {
    let frames = (clip.duration * 30.0).round() as usize;
    let times: Vec<f32> = (0..=frames)
        .map(|i| clip.duration * i as f32 / frames as f32)
        .collect();
    let values = times.iter().flat_map(|t| {
        let half = 0.5 * twist * (std::f32::consts::TAU * t / clip.duration).sin();
        [0.0, half.sin(), 0.0, half.cos()]
    });
    let path = AnimPath::Rotation;
    clip.channels.push(AnimChannelIr {
        node: u32::from(SPINE),
        path,
        interpolation: Interpolation::Linear,
        components: path.components() as u32,
        values: values.collect(),
        times,
    });
    clip
}

const GRAPH: &str = r#"(
    version: 1,
    name: "caped",
    parameters: [(name: "speed", kind: Float(0.0))],
    nodes: [
        (name: "idle", node: Clip((clip: "idle"))),
        (name: "walk", node: Clip((clip: "walk"))),
        (name: "run", node: Clip((clip: "run"))),
        (name: "moves", node: BlendSpace1D(param: "speed", points: [(0.0, "idle"), (1.4, "walk"), (4.0, "run")], speed_sync: true)),
    ],
    root: "moves",
)"#;

pub fn graph() -> Arc<BoundGraph> {
    graph_on(skeleton())
}

/// The same on any skeleton whose joints are the scene's nodes 0 to 9, in the biped's order.
pub fn graph_on(skeleton: Arc<Skeleton>) -> Arc<BoundGraph> {
    let clips: Vec<Arc<AnimClip>> = [
        biped_pose("idle", 2.0, 0.0, 0.0),
        twisted(biped_cycle("walk", 1.0, 0.5, 0.0), 0.15),
        twisted(biped_cycle("run", 0.7, 0.9, 0.0), 0.25),
    ]
    .iter()
    .map(|c| Arc::new(AnimClip::from_ir(c, &skeleton).unwrap()))
    .collect();
    AnimGraph::from_ron(GRAPH)
        .unwrap()
        .bind(skeleton, |name| {
            clips.iter().find(|c| c.name == name).cloned()
        })
        .unwrap()
}

/// Appends a closed capsule, skinned to one joint, `grow` fatter than it is.
fn append_capsule(mesh: &mut MeshData, joints: &[Vec3], c: &ClothCapsule, grow: f32) {
    const AROUND: u32 = 20;
    const CAP: u32 = 6;
    let base = mesh.positions.len() as u32;
    let origin = joints[c.joint as usize];
    let up = (c.to - c.from).normalize_or_zero();
    let up = if up == Vec3::ZERO { Vec3::UP } else { up };
    let side = if up.x.abs() < 0.9 {
        v(1.0, 0.0, 0.0)
    } else {
        v(0.0, 1.0, 0.0)
    };
    let x = up.cross(side).normalize_or_zero();
    let z = x.cross(up);
    for ring in 0..2 * CAP {
        let (centre, step) = if ring < CAP {
            (c.from, ring as f32 / (CAP - 1) as f32 - 1.0)
        } else {
            (c.to, (ring - CAP) as f32 / (CAP - 1) as f32)
        };
        let (rise, out) = (step * std::f32::consts::FRAC_PI_2).sin_cos();
        for k in 0..=AROUND {
            let (s, c0) = (std::f32::consts::TAU * k as f32 / AROUND as f32).sin_cos();
            let n = up * rise + (x * c0 + z * s) * out;
            let p = origin + centre + n * (c.radius + grow);
            mesh.positions.push([p.x, p.y, p.z]);
            mesh.normals.push([n.x, n.y, n.z]);
            mesh.uvs.push([0.0; 2]);
            mesh.joints.push([c.joint, 0, 0, 0]);
            mesh.weights.push([1.0, 0.0, 0.0, 0.0]);
        }
    }
    for ring in 0..2 * CAP - 1 {
        for k in 0..AROUND {
            let a = base + ring * (AROUND + 1) + k;
            let (b, d, e) = (a + 1, a + AROUND + 1, a + AROUND + 2);
            mesh.indices.extend([a, d, b, b, d, e]);
        }
    }
}

/// Every joint's rest position in model space.
fn rest_joints() -> Vec<Vec3> {
    let skeleton = skeleton();
    let mut model = vec![euc_math::Transform::IDENTITY; skeleton.len()];
    Pose::rest(&skeleton).model_transforms(&skeleton, &mut model);
    model.iter().map(|t| t.translation).collect()
}

/// The body alone, `grow` fatter than its capsules.
pub fn body_mesh(grow: f32) -> MeshData {
    let mut mesh = MeshData::default();
    for c in &capsules() {
        append_capsule(&mut mesh, &rest_joints(), c, grow);
    }
    mesh
}

/// The body, then the cape as submesh 1, facing away from it. The cape's pins are its first
/// [`COLUMNS`] vertices; every other column has a quarter of its weight on the pelvis.
pub fn figure() -> MeshData {
    let mut mesh = body_mesh(0.0);
    let (first, base) = (mesh.indices.len() as u32, mesh.positions.len() as u32);
    let sheet = ClothMesh::sheet(0.5, LENGTH, COLUMNS, ROWS);
    for (i, p) in sheet.positions.iter().enumerate() {
        let (column, row) = (i as u32 % COLUMNS, i as u32 / COLUMNS);
        mesh.positions.push([-p.x, SHOULDERS + p.y, -BEHIND]);
        mesh.normals.push([0.0, 0.0, -1.0]);
        mesh.uvs.push([
            column as f32 / (COLUMNS - 1) as f32,
            row as f32 / (ROWS - 1) as f32,
        ]);
        mesh.joints.push([SPINE, PELVIS, 0, 0]);
        let pelvis = if column % 2 == 1 { 0.25 } else { 0.0 };
        mesh.weights.push([1.0 - pelvis, pelvis, 0.0, 0.0]);
    }
    mesh.indices
        .extend(sheet.triangles.iter().flatten().map(|i| i + base));
    mesh.submeshes = vec![0..first, first..mesh.indices.len() as u32];
    mesh
}

/// Where linear skinning puts vertex `i` of `mesh`, written apart from the crate's own.
pub fn skin(mesh: &MeshData, i: usize, rows: &[[f32; 12]]) -> Vec3 {
    let (p, w) = (mesh.positions[i], mesh.weights[i]);
    let sum: f32 = w.iter().sum();
    let mut out = [0.0f32; 3];
    for k in 0..4 {
        if w[k] == 0.0 {
            continue;
        }
        let m = rows[mesh.joints[i][k] as usize];
        for (row, out) in out.iter_mut().enumerate() {
            let m = &m[row * 4..row * 4 + 4];
            *out += (m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3]) * (w[k] / sum);
        }
    }
    v(out[0], out[1], out[2])
}

pub fn cape_desc(part: &ClothPart) -> CharacterClothDesc {
    let first = part.vertices().start;
    CharacterClothDesc {
        anchor: SPINE,
        pinned: (first..first + COLUMNS).collect(),
        cloth: ClothDesc::new(ClothMesh::default(), Vec::new()),
    }
}

/// A renderer that holds the figure. `None` without a GPU.
pub struct Figure {
    pub device: Device,
    pub renderer: Renderer,
    pub characters: Characters,
    pub data: MeshData,
    pub mesh: CharacterMeshId,
    pub material: MaterialId,
    pub part: Arc<ClothPart>,
}

impl Figure {
    pub fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        renderer.add_feature(Box::new(feature)).expect("feature");
        let data = figure();
        let mesh = characters
            .add_mesh(&device, renderer.scene_mut(), &data)
            .unwrap();
        let material = renderer
            .scene_mut()
            .add_material(euc_renderer::MaterialParams::default());
        let part = characters.cloth_part(mesh, &data, 1).unwrap();
        Some(Self {
            device,
            renderer,
            characters,
            data,
            mesh,
            material,
            part,
        })
    }
}

/// A world of caped figures, with animation, poses and garments installed as a game does it.
pub struct Stage {
    pub world: World,
    pub quality: ClothQualityFeed,
    pub graph: Arc<BoundGraph>,
    recorder: TickRecorder,
}

impl Stage {
    /// With `workers` job threads, or no job pool.
    pub fn new(characters: &Characters, workers: Option<usize>) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .unwrap();
        // Physics brings a pool of its own when there is none.
        match workers {
            Some(n) => world.insert_resource(SimJobs::new(n)),
            None => drop(world.remove_resource::<SimJobs>()),
        }
        AnimationPlugin {
            config: AnimConfig {
                deterministic: true,
                ..AnimConfig::default()
            },
        }
        .install(&mut world);
        install_character_poses(&mut world);
        let quality = ClothQualityFeed::default();
        install_character_cloth(&mut world, characters, &quality);
        Self {
            world,
            quality,
            graph: graph(),
            recorder: TickRecorder::new(),
        }
    }

    /// An animated figure at `position`, without its cape.
    pub fn spawn(&mut self, mesh: CharacterMeshId, material: MaterialId, p: WorldPos) -> Entity {
        let world = &mut self.world;
        let entity = world.spawn();
        world.insert(entity, WorldTransform::at(p)).unwrap();
        let instance = AnimGraphInstance::new(Arc::clone(&self.graph));
        world.insert(entity, instance).unwrap();
        world.insert(entity, Pose::default()).unwrap();
        world
            .insert(entity, SkinnedCharacter::new(mesh, material))
            .unwrap();
        PreviousTransform::track(world, entity);
        entity
    }

    /// A figure in its cape.
    pub fn caped(&mut self, figure: &Figure, p: WorldPos) -> Entity {
        let entity = self.spawn(figure.mesh, figure.material, p);
        let desc = cape_desc(&figure.part);
        let body = ClothBody::new(capsules());
        wear_garment(&mut self.world, entity, &figure.part, &desc, body).unwrap();
        entity
    }

    pub fn set_speed(&mut self, entity: Entity, speed: f32) {
        let instance = self.world.get_mut::<AnimGraphInstance>(entity).unwrap();
        instance.set_float("speed", speed).unwrap();
    }

    /// One tick, with what the game changes in it.
    pub fn tick(&mut self, game: impl FnOnce(&mut World)) {
        self.recorder.record(&mut self.world);
        game(&mut self.world);
        self.world.run_schedule();
    }

    /// One tick in which `entity` goes `metres` along +z, the way it faces.
    pub fn walk(&mut self, entity: Entity, metres: f32) {
        self.tick(|world| {
            let t = world.get_mut::<WorldTransform>(entity).unwrap();
            t.position = t.position.offset(v(0.0, 0.0, metres));
        });
    }

    pub fn cape(&self, entity: Entity) -> Vec<Vec3> {
        let cloth = self.world.get::<CharacterCloth>(entity).unwrap();
        cloth.positions().to_vec()
    }

    pub fn stats(&self) -> CharacterClothStats {
        let stats = self.world.resource::<CharacterClothStats>();
        stats.cloned().unwrap_or_default()
    }

    /// `(stepped, carried, errors)` of the last tick.
    pub fn counts(&self) -> (u32, u32, u32) {
        let s = self.stats();
        (s.stepped, s.carried, s.errors)
    }
}
