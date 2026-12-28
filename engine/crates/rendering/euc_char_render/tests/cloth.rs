//! Simulated garments on characters (CHAR-11): rebuilt normals against surfaces with a known
//! one, and frames on whatever adapter is present (lavapipe here). No goldens: a garment is
//! compared with the skinned character, or with a mesh made in its shape. Each test returns
//! early when there is no adapter.

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use euc_char_render::{
    AnimTexture, CharacterCloth, CharacterClothDesc, CharacterDesc, CharacterError,
    CharacterFeature, CharacterId, CharacterLod, CharacterLodChain, CharacterLods, CharacterMeshId,
    CharacterParts, CharacterPose, Characters, ClothPart, ClothPose, ClothSheen, ClothStats,
    CrowdCharacter, CrowdFrame, Crowds, PartLook, SkinnedCharacter, SkinnedVertex, CLOTH_MODEL_ID,
};
use euc_ecs::{World, WorldDesc};
use euc_geometry::{Skinning, SkinningFeature, SKIN_PASS};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    CASCADE_SHADOWS,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    ClothCollider, ClothDesc, ClothMesh, ClothShape, PreviousTransform, TickAlpha, TickRecorder,
    VisualOffset, WorldTransform,
};
use euc_renderer::{
    decode_model_word, FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc,
    View, ViewId, GBUFFER_ALBEDO, GBUFFER_DEPTH, GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION,
    GBUFFER_NORMAL, MATERIAL_FLAG_TWO_SIDED,
};
use euc_rhi::Device;

const W: u32 = 96;
const H: u32 = 96;
const DT: f32 = 1.0 / 60.0;
const MAIN: ViewId = ViewId(0);
const SHADOW: ViewId = ViewId(1);
const GBUFFER: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
];
/// The cape of [`figure`]: its submesh and its grid.
const CAPE: u32 = 1;
const COLUMNS: u32 = 9;
const ROWS: u32 = 17;
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

type Rows = [[f32; 12]; 2];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn v3(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// Appends `part` as a submesh, each vertex moved and weighted by `place`.
fn append(mesh: &mut MeshData, part: &MeshData, place: impl Fn(Vec3) -> (Vec3, f32)) {
    let base = mesh.positions.len() as u32;
    let first = mesh.indices.len() as u32;
    for p in &part.positions {
        // The second number is joint 1's share; joint 0 has the rest.
        let (p, upper) = place(v3(*p));
        mesh.positions.push([p.x, p.y, p.z]);
        mesh.joints.push([0, 1, 0, 0]);
        mesh.weights.push([1.0 - upper, upper, 0.0, 0.0]);
    }
    mesh.normals.extend(&part.normals);
    mesh.uvs.extend(&part.uvs);
    if part.tangents.is_empty() {
        let none = [1.0, 0.0, 0.0, 1.0];
        mesh.tangents
            .extend(std::iter::repeat_n(none, part.positions.len()));
    } else {
        mesh.tangents.extend(&part.tangents);
    }
    mesh.indices.extend(part.indices.iter().map(|i| i + base));
    mesh.submeshes.push(first..mesh.indices.len() as u32);
}

/// A flat cape `columns` × `rows`, 0.5 m by 1 m, facing +z, its top at `y = 0`.
fn sheet(columns: u32, rows: u32) -> MeshData {
    let cloth = ClothMesh::sheet(0.5, 1.0, columns, rows);
    let n = cloth.positions.len();
    MeshData {
        positions: cloth.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
        normals: vec![[0.0, 0.0, 1.0]; n],
        uvs: (0..rows)
            .flat_map(|r| {
                (0..columns).map(move |c| {
                    [
                        c as f32 / (columns - 1) as f32,
                        r as f32 / (rows - 1) as f32,
                    ]
                })
            })
            .collect(),
        tangents: vec![[1.0, 0.0, 0.0, -1.0]; n],
        indices: cloth.triangles.iter().flatten().copied().collect(),
        ..MeshData::default()
    }
}

/// A body, a cape 0.25 m behind it (+z, toward the camera) hanging from 1.5 m, and a hat, so the
/// cape's vertices are in the middle of the mesh. The body bends from joint 0 to joint 1; the
/// cape is on joint 1, with a quarter of every other column on joint 0. Every coordinate is a
/// multiple of 2^-10 m.
fn figure(columns: u32, rows: u32) -> MeshData {
    let mut mesh = MeshData::default();
    append(&mut mesh, &MeshData::cube(1.0), |p| {
        let y = 0.75 + p.y * 0.75;
        (v(p.x * 0.1875, y, p.z * 0.125), y / 1.5)
    });
    append(&mut mesh, &sheet(columns, rows), |p| {
        let column = ((p.x + 0.25) * 2.0 * (columns - 1) as f32).round() as u32;
        let upper = if column % 2 == 1 { 0.75 } else { 1.0 };
        (v(p.x, p.y + 1.5, 0.25), upper)
    });
    append(&mut mesh, &MeshData::cube(0.125), |p| {
        (v(p.x, p.y + 1.75, p.z), 1.0)
    });
    mesh
}

/// The cape's vertices in [`figure`], and its top row.
fn cape_run() -> std::ops::Range<usize> {
    24..24 + (COLUMNS * ROWS) as usize
}
fn top_row() -> Vec<u32> {
    (24..24 + COLUMNS).collect()
}

/// Joint 0 still, joint 1 turned by `angle` about the up axis 0.3 m from the farthest pin, and
/// moved by `sway`.
fn turned(angle: f32, sway: Vec3) -> Rows {
    // Pins are at z 0.25 and up to 0.25 m either side.
    let pivot = v(0.0, 1.5, 0.25 - (0.3f32 * 0.3 - 0.25 * 0.25).sqrt());
    let (s, c) = angle.sin_cos();
    let offset = pivot
        - v(
            c * pivot.x + s * pivot.z,
            pivot.y,
            c * pivot.z - s * pivot.x,
        )
        + sway;
    [
        IDENTITY,
        [
            c, 0.0, s, offset.x, 0.0, 1.0, 0.0, offset.y, -s, 0.0, c, offset.z,
        ],
    ]
}

fn still_pose() -> Rows {
    [IDENTITY; 2]
}

fn pose(rows: &Rows) -> ClothPose<'_> {
    pose_at(WorldPos::ORIGIN, Quat::IDENTITY, rows)
}

fn pose_at(position: WorldPos, rotation: Quat, rows: &Rows) -> ClothPose<'_> {
    ClothPose {
        position,
        rotation,
        scale: Vec3::ONE,
        rows,
    }
}

fn cape_desc() -> CharacterClothDesc {
    CharacterClothDesc {
        anchor: 1,
        pinned: top_row(),
        cloth: ClothDesc::new(ClothMesh::default(), Vec::new()),
    }
}

/// Linear skinning of a mesh's vertex, written apart from the crate's own.
fn skin(mesh: &MeshData, i: usize, rows: &Rows) -> [f32; 3] {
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
    out
}

struct Rig {
    r: Renderer,
    characters: Characters,
    crowds: Crowds,
    lighting: Option<LightingHandle>,
}

impl Rig {
    fn new() -> Option<Self> {
        Self::make(false)
    }

    /// With lighting, which captures the G-buffer and one sun cascade.
    fn lit() -> Option<Self> {
        Self::make(true)
    }

    fn make(lit: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let (characters, crowds) = (feature.characters(), feature.crowds());
        let lighting = lit.then(|| LightingFeature::new().with_casters(feature.casters()));
        r.add_feature(Box::new(feature)).expect("characters");
        let lighting = lighting.map(|lighting| {
            let handle = lighting.handle();
            r.add_feature(Box::new(lighting)).expect("lighting");
            handle.set_settings(LightingSettings {
                ao: AoMethod::Off,
                gi_method: GiMethod::Baked,
                cascades: 1,
                shadow_distance_m: 12.0,
                shadow_resolution: 512,
                contact_shadows: false,
                ..LightingSettings::default()
            });
            let mut sun = LightDesc::directional(v(0.1, -1.0, -0.3).normalize_or_zero(), 5.0);
            sun.contact_shadows = false;
            handle.set_light(1, sun);
            handle.request_capture(&GBUFFER);
            handle.request_capture(&[CASCADE_SHADOWS]);
            handle
        });
        Some(Self {
            r,
            characters,
            crowds,
            lighting,
        })
    }

    fn mesh(&mut self, data: &MeshData) -> CharacterMeshId {
        let device = self.r.device().clone();
        self.characters
            .add_mesh(&device, self.r.scene_mut(), data)
            .unwrap()
    }

    fn material(&mut self) -> MaterialId {
        let scene = self.r.scene_mut();
        let m = scene.add_material(MaterialParams {
            base_color: [0.8, 0.1, 0.1, 1.0],
            ..MaterialParams::default()
        });
        scene
            .set_material_flags(m, MATERIAL_FLAG_TWO_SIDED)
            .unwrap();
        m
    }

    fn spawn(&mut self, mesh: CharacterMeshId, position: WorldPos) -> CharacterId {
        let material = self.material();
        let desc = CharacterDesc::new(mesh, material, position);
        self.characters.spawn(self.r.scene_mut(), desc).unwrap()
    }

    fn cape(&self, mesh: CharacterMeshId, data: &MeshData) -> Arc<ClothPart> {
        self.characters.cloth_part(mesh, data, CAPE).unwrap()
    }

    fn set_pose(&mut self, id: CharacterId, rows: &Rows) {
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, rows)
            .unwrap();
    }

    fn frame(&mut self, views: &[View]) {
        self.r.render(&FrameInput { views, time: 0.0 }).unwrap();
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    fn vertices(&self, id: CharacterId) -> Vec<SkinnedVertex> {
        self.characters.read_skinned(self.r.device(), id).unwrap()
    }

    /// One captured texture of `view`'s last frame, as stored.
    fn capture(&self, view: ViewId, name: &str) -> Vec<u8> {
        let lighting = self.lighting.as_ref().expect("a lit rig");
        lighting
            .read_capture(self.r.device(), view, name)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .bytes
    }

    fn gbuffer(&self, view: ViewId) -> BTreeMap<&'static str, Vec<u8>> {
        GBUFFER.map(|n| (n, self.capture(view, n))).into()
    }

    /// The main view's lit frame.
    fn image(&self) -> Vec<u8> {
        self.r.capture(MAIN).unwrap().bytes
    }

    fn stats(&self) -> (u32, u32) {
        let ClothStats { drawn, skinned, .. } = self.characters.cloth_stats();
        (drawn, skinned)
    }
}

/// In front of the cape, which is toward it.
fn camera() -> View {
    View::perspective(MAIN, at(0.5, 1.25, 3.0), 1.0, W, H).looking_at(at(0.0, 1.0, 0.0))
}

fn shadow_view() -> View {
    View::shadow(SHADOW, at(0.0, 1.0, 5.0), 3.0, 10.0, 128)
}

/// Texels of a `Depth32Float` or `R32Float` image something was drawn at.
fn drawn_texels(depth: &[u8]) -> usize {
    depth
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|d| f32::from_le_bytes(**d) > 0.0)
        .count()
}

/// Same bytes, without printing them all when they are not.
fn assert_same(a: &[u8], b: &[u8], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    let differ = a.iter().zip(b).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "{what}: bytes that differ of {}", a.len());
}

fn assert_same_gbuffer(a: &Rig, b: &Rig, what: &str) {
    let (a, b) = (a.gbuffer(MAIN), b.gbuffer(MAIN));
    for (name, bytes) in &a {
        assert_same(bytes, &b[name], &format!("{what}: {name}"));
    }
    assert!(drawn_texels(&a[GBUFFER_DEPTH]) > 100, "{what}: it is seen");
}

fn bits(vertices: &[SkinnedVertex]) -> Vec<[u32; 15]> {
    vertices
        .iter()
        .map(|v| {
            let mut out = [0; 15];
            let words = v
                .position
                .iter()
                .chain(&v.normal)
                .chain(&v.uv)
                .chain(&v.previous)
                .chain(&v.tangent);
            for (o, w) in out.iter_mut().zip(words) {
                *o = w.to_bits();
            }
            out
        })
        .collect()
}

fn positions(vertices: &[SkinnedVertex]) -> Vec<[u32; 3]> {
    vertices
        .iter()
        .map(|v| v.position.map(f32::to_bits))
        .collect()
}

fn previous(vertices: &[SkinnedVertex]) -> Vec<[u32; 3]> {
    vertices
        .iter()
        .map(|v| v.previous.map(f32::to_bits))
        .collect()
}

/// Steps `cloth` once in a wind that lifts it off the back.
fn blow(cloth: &mut CharacterCloth, rows: &Rows) {
    cloth.step(&pose(rows), DT, v(1.0, 0.5, 4.0), &[]).unwrap();
}

// ---------- Normals ----------

type D3 = [f64; 3];

fn d3(p: [f32; 3]) -> D3 {
    p.map(f64::from)
}
fn sub(a: D3, b: D3) -> D3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: D3, b: D3) -> D3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
/// Degrees between two directions; from the cross product too, since a cosine near 1 rounds.
fn degrees(a: D3, b: D3) -> f64 {
    let c = cross(a, b);
    dot(c, c).sqrt().atan2(dot(a, b)).to_degrees()
}

/// `(columns + 1) × (rows + 1)` vertices of `surface(u, v)` over the unit square, whose normal
/// is `cross(d/dv, d/du)`; `alternate` turns every other diagonal.
struct Grid {
    columns: usize,
    rows: usize,
    alternate: bool,
}

impl Grid {
    fn points(&self, surface: impl Fn(f64, f64) -> D3) -> Vec<D3> {
        let mut out = Vec::new();
        for r in 0..=self.rows {
            for c in 0..=self.columns {
                out.push(surface(
                    c as f64 / self.columns as f64,
                    r as f64 / self.rows as f64,
                ));
            }
        }
        out
    }

    fn mesh(&self, surface: impl Fn(f64, f64) -> D3, normal: impl Fn(usize) -> D3) -> MeshData {
        let points = self.points(surface);
        let mut mesh = MeshData {
            positions: points.iter().map(|p| p.map(|x| x as f32)).collect(),
            normals: (0..points.len())
                .map(|i| normal(i).map(|x| x as f32))
                .collect(),
            uvs: self
                .points(|u, v| [u, v, 0.0])
                .iter()
                .map(|p| [p[0] as f32, p[1] as f32])
                .collect(),
            tangents: vec![[1.0, 0.0, 0.0, 1.0]; points.len()],
            joints: vec![[0; 4]; points.len()],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; points.len()],
            ..MeshData::default()
        };
        for r in 0..self.rows {
            for c in 0..self.columns {
                let a = (r * (self.columns + 1) + c) as u32;
                let (b, d) = (a + 1, a + self.columns as u32 + 1);
                let e = d + 1;
                mesh.indices.extend(if self.alternate && (r + c) % 2 == 1 {
                    [a, d, b, b, d, e]
                } else {
                    [a, d, e, a, e, b]
                });
            }
        }
        mesh
    }
}

/// Rebuilds `part` at `positions` from `out`.
fn rebuilt(part: &ClothPart, positions: &[Vec3], out: &mut [SkinnedVertex]) {
    part.rebuild(positions, false, out);
    for (i, v) in out.iter().enumerate() {
        assert!(
            v.normal.iter().chain(&v.tangent).all(|x| x.is_finite()),
            "vertex {i}: {v:?}"
        );
        assert!((v3(v.normal).length() - 1.0).abs() < 1e-5, "vertex {i}");
    }
}

/// What [`ClothPart::rebuild`] starts from: the mesh as authored.
fn authored(mesh: &MeshData) -> Vec<SkinnedVertex> {
    (0..mesh.positions.len())
        .map(|i| SkinnedVertex {
            position: mesh.positions[i],
            normal: mesh.normals[i],
            uv: mesh.uvs[i],
            previous: mesh.positions[i],
            tangent: mesh.tangents[i],
        })
        .collect()
}

fn to_v3(points: &[D3]) -> Vec<Vec3> {
    points.iter().map(|p| v3(p.map(|x| x as f32))).collect()
}

#[test]
fn rebuilt_normals_are_within_five_degrees() {
    let Some(mut rig) = Rig::new() else { return };
    let mut part_of = |mesh: &MeshData| {
        let id = rig.mesh(mesh);
        rig.characters.cloth_part(id, mesh, 0).unwrap()
    };

    // The moving sheet. Its bound is the mesh's own: a face's slopes are divided differences
    // along its legs, each within `2 a k² h` of a corner's.
    let (a, k, cells) = (0.05f64, TAU, 80usize);
    let h = 1.0 / cells as f64;
    let bound = (2.0 * 2.0f64.sqrt() * a * k * k * h).to_degrees();
    assert!(bound < 5.0, "the tessellation is fine enough: {bound}");
    let height = |x: f64, z: f64, phase: f64| a * (k * x - phase).sin() * (k * z).cos();
    for alternate in [false, true] {
        let grid = Grid {
            columns: cells,
            rows: cells,
            alternate,
        };
        let mesh = grid.mesh(|x, z| [x, 0.0, z], |_| [0.0, 1.0, 0.0]);
        let part = part_of(&mesh);
        let mut out = authored(&mesh);
        let (mut worst, mut worst_tangent, mut stale) = (0.0f64, 0.0f64, 0.0f64);
        let mut first: Vec<D3> = Vec::new();
        for step in 0..=20 {
            let phase = f64::from(step) * 0.05;
            let points = grid.points(|x, z| [x, height(x, z, phase), z]);
            rebuilt(&part, &to_v3(&points), &mut out);
            if step == 0 {
                first = out.iter().map(|v| d3(v.normal)).collect();
            }
            for (i, (p, v)) in points.iter().zip(&out).enumerate() {
                let e = 1e-5;
                let slope = |dx: f64, dz: f64| {
                    let y = |s: f64| height(p[0] + s * dx, p[2] + s * dz, phase);
                    (y(1.0) - y(-1.0)) / (2.0 * e)
                };
                let (dx, dz) = (slope(e, 0.0), slope(0.0, e));
                let true_normal = [-dx, 1.0, -dz];
                worst = worst.max(degrees(d3(v.normal), true_normal));
                let [x, y, z, sign] = v.tangent;
                worst_tangent = worst_tangent.max(degrees(d3([x, y, z]), [1.0, dx, 0.0]));
                assert_eq!(sign, 1.0);
                if step == 20 {
                    stale = stale.max(degrees(first[i], true_normal));
                }
            }
        }
        println!(
            "sheet (alternate {alternate}): normals {worst:.3} of {bound:.3} degrees, \
             tangents {worst_tangent:.3} of {:.3}; normals a radian old {stale:.1}",
            2.0 * bound
        );
        assert!(worst <= bound, "{worst} over {bound}");
        assert!(worst_tangent <= 2.0 * bound, "{worst_tangent}");
        // The control: normals that do not follow the sheet fail.
        assert!(stale > 5.0, "{stale}");
    }

    // A plane on the slant.
    let grid = Grid {
        columns: 20,
        rows: 20,
        alternate: true,
    };
    let slant = |u: f64, w: f64| [u, 0.3 * u - 0.2 * w, w];
    let mesh = grid.mesh(slant, |_| [-0.3, 1.0, 0.2]);
    let mut out = authored(&mesh);
    rebuilt(&part_of(&mesh), &to_v3(&grid.points(slant)), &mut out);
    let worst = out
        .iter()
        .map(|v| degrees(d3(v.normal), [-0.3, 1.0, 0.2]))
        .fold(0.0, f64::max);
    println!("plane: {worst:.2e} of 1e-3 degrees");
    assert!(worst <= 1e-3, "{worst}");

    // A cylinder and a sphere: closed, so the seam and the poles have several vertices a place.
    // An average of a vertex's faces is no farther off than the farthest face, which is the
    // bound, taken from the mesh.
    let around = |u: f64| {
        let turn = if u >= 1.0 { 0.0 } else { u } * TAU;
        (turn.cos(), turn.sin())
    };
    let cylinder = |u: f64, w: f64| {
        let (c, s) = around(u);
        [0.3 * s, w, 0.3 * c]
    };
    let ball = |u: f64, w: f64| {
        let (c, s) = around(u);
        let (up, out) = if w <= 0.0 {
            (-1.0, 0.0)
        } else if w >= 1.0 {
            (1.0, 0.0)
        } else {
            let t = (w - 0.5) * TAU * 0.5;
            (t.sin(), t.cos())
        };
        [0.3 * out * s, 0.3 * up, 0.3 * out * c]
    };
    type Shape<'a> = (&'a str, &'a dyn Fn(f64, f64) -> D3, fn(D3) -> D3);
    let shapes: [Shape<'_>; 2] = [
        ("cylinder", &cylinder, |p| [p[0], 0.0, p[2]]),
        ("sphere", &ball, |p| p),
    ];
    for (name, surface, normal) in shapes {
        let grid = Grid {
            columns: 96,
            rows: 48,
            alternate: true,
        };
        let points = grid.points(surface);
        let mut mesh = grid.mesh(surface, |i| normal(points[i]));
        // Counter-clockwise from outside.
        for t in mesh.indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
        let mut bound = 0.0f64;
        for t in mesh.indices.as_chunks::<3>().0 {
            let [p, q, r] = t.map(|i| points[i as usize]);
            let face = cross(sub(q, p), sub(r, p));
            if dot(face, face).sqrt() < 1e-12 {
                continue;
            }
            for corner in [p, q, r] {
                bound = bound.max(degrees(face, normal(corner)));
            }
        }
        assert!(bound < 5.0, "{name}: {bound}");
        let mut out = authored(&mesh);
        rebuilt(&part_of(&mesh), &to_v3(&points), &mut out);
        let worst = out
            .iter()
            .zip(&points)
            .map(|(v, p)| degrees(d3(v.normal), normal(*p)))
            .fold(0.0, f64::max);
        println!("{name}: {worst:.3} of {bound:.3} degrees");
        assert!(worst <= bound, "{name}: {worst} over {bound}");
    }
}

/// A flat sheet whose middle column is a texture seam, with a second layer at the same places
/// facing the other way.
fn doubled() -> MeshData {
    let mut mesh = MeshData::default();
    for (x0, u0) in [(-0.5f32, 0.0f32), (0.0, 0.5)] {
        let base = mesh.positions.len() as u32;
        for r in 0..5 {
            for c in 0..5 {
                mesh.positions
                    .push([x0 + c as f32 * 0.125, -(r as f32) * 0.125, 0.0]);
                mesh.uvs.push([u0 + c as f32 * 0.1, r as f32 * 0.25]);
            }
        }
        for r in 0..4 {
            for c in 0..4 {
                let a = base + r * 5 + c;
                mesh.indices.extend([a, a + 5, a + 6, a, a + 6, a + 1]);
            }
        }
    }
    let n = mesh.positions.len();
    mesh.normals = vec![[0.0, 0.0, 1.0]; n];
    let front = mesh.indices.clone();
    mesh.positions.extend_from_within(..);
    mesh.uvs.extend_from_within(..);
    mesh.normals.extend(vec![[0.0, 0.0, -1.0]; n]);
    for t in front.as_chunks::<3>().0 {
        mesh.indices
            .extend([t[0], t[2], t[1]].map(|i| i + n as u32));
    }
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; 2 * n];
    mesh.joints = vec![[0; 4]; 2 * n];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; 2 * n];
    mesh
}

#[test]
fn seams_share_bits_and_back_layers_do_not_cancel() {
    let Some(mut rig) = Rig::new() else { return };
    let mesh = doubled();
    let id = rig.mesh(&mesh);
    let part = rig.characters.cloth_part(id, &mesh, 0).unwrap();
    let bent: Vec<Vec3> = part
        .positions()
        .iter()
        .map(|p| v(p.x, p.y, 0.3 * (4.0 * p.x + 3.0 * p.y).sin()))
        .collect();
    let mut out = authored(&mesh);
    rebuilt(&part, &bent, &mut out);
    let layer = out.len() / 2;
    let (mut seams, mut turned) = (0, 0);
    for i in 0..layer {
        for j in 0..i {
            if part.positions()[i] == part.positions()[j] {
                assert_eq!(out[i].normal, out[j].normal, "seam {i} and {j}");
                assert_ne!(out[i].uv, out[j].uv);
                seams += 1;
            }
        }
        // The back has its own normal, facing the other way.
        let (front, back) = (v3(out[i].normal), v3(out[i + layer].normal));
        assert!(front.dot(back) < -0.999, "{i}: {front:?} {back:?}");
        turned += u32::from(front.z < 0.95);
    }
    assert_eq!(seams, 5);
    assert!(turned > 10, "the sheet is bent: {turned}");
}

/// A vertex shared by a face of area 12 facing +z and one of area 3.5 facing +x: twice the areas
/// are 24 and 7, so its normal is exactly (7, 0, 24) / 25. A plain mean, or one weighted by the
/// faces' angles, which are both right angles, would be halfway between them.
#[test]
fn a_normal_weighs_its_faces_by_area() {
    let Some(mut rig) = Rig::new() else { return };
    let mesh = MeshData {
        positions: vec![
            [0.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [0.0, 4.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 7.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 5],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 0.0], [0.0, 1.0]],
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; 5],
        joints: vec![[0; 4]; 5],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; 5],
        indices: vec![0, 1, 2, 0, 3, 4],
        ..MeshData::default()
    };
    let id = rig.mesh(&mesh);
    let part = rig.characters.cloth_part(id, &mesh, 0).unwrap();
    let mut out = authored(&mesh);
    rebuilt(&part, part.positions(), &mut out);
    assert_eq!(out[0].normal, [7.0 / 25.0, 0.0, 24.0 / 25.0]);
    for (i, face) in [(1, [0.0, 0.0, 1.0]), (3, [1.0, 0.0, 0.0])] {
        assert_eq!([out[i].normal, out[i + 1].normal], [face; 2]);
    }
}

#[test]
fn degenerate_triangles_keep_the_last_normal() {
    let Some(mut rig) = Rig::new() else { return };
    let mesh = doubled();
    let id = rig.mesh(&mesh);
    let part = rig.characters.cloth_part(id, &mesh, 0).unwrap();
    let point = vec![v(0.25, 0.5, 0.125); mesh.positions.len()];
    // From the start: the authored normals and tangents stay.
    let mut out = authored(&mesh);
    rebuilt(&part, &point, &mut out);
    for (v, n) in out.iter().zip(&mesh.normals) {
        assert_eq!(v.normal, *n);
        assert_eq!(v.tangent, [1.0, 0.0, 0.0, 1.0]);
    }
    // After a bent frame: its normals stay.
    let bent: Vec<Vec3> = part
        .positions()
        .iter()
        .map(|p| v(p.x, p.y, 0.5 * p.x))
        .collect();
    rebuilt(&part, &bent, &mut out);
    let last = bits(&out);
    rebuilt(&part, &point, &mut out);
    for (now, last) in bits(&out).iter().zip(&last) {
        assert_eq!(now[3..6], last[3..6]);
    }
    // One corner collapsed: vertices with a triangle left use it, and nothing is NaN.
    let mut corner = part.positions().to_vec();
    corner[0] = corner[6];
    corner[1] = corner[6];
    rebuilt(&part, &corner, &mut out);
}

// ---------- Frames ----------

#[test]
fn a_flat_garment_at_rest_is_the_skinned_frame() {
    let data = figure(COLUMNS, ROWS);
    let (Some(mut with), Some(mut without)) = (Rig::lit(), Rig::lit()) else {
        return;
    };
    for (rig, cloth) in [(&mut with, true), (&mut without, false)] {
        let mesh = rig.mesh(&data);
        let id = rig.spawn(mesh, WorldPos::ORIGIN);
        if cloth {
            let rows = still_pose();
            let cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows));
            rig.characters
                .set_cloth(id, Some((&cape.unwrap(), 1.0)))
                .unwrap();
        }
        rig.frame(&[camera()]);
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (u32::from(cloth), 0));
    }
    assert_same_gbuffer(&with, &without, "at rest");
    let run = cape_run().len() as u32;
    let (a, b) = (
        with.characters.skinning().stats(),
        without.characters.skinning().stats(),
    );
    assert_eq!((a.vertices, a.deformed), (b.vertices - run, run));
    assert_eq!((a.instances, b.instances, b.deformed), (1, 1, 0));
}

/// Steps between two stored values of an `Rgba16Float` target.
fn half_steps(a: [u8; 2], b: [u8; 2]) -> i32 {
    // Sign and magnitude to a number line.
    let line = |h: [u8; 2]| {
        let h = i32::from(u16::from_le_bytes(h));
        if h & 0x8000 != 0 {
            -(h & 0x7fff)
        } else {
            h
        }
    };
    (line(a) - line(b)).abs()
}

#[test]
fn a_garment_draws_as_the_mesh_baked_there() {
    let data = figure(COLUMNS, ROWS);
    let (Some(mut cloth_rig), Some(mut baked_rig)) = (Rig::lit(), Rig::lit()) else {
        return;
    };
    let rows = still_pose();
    let mesh = cloth_rig.mesh(&data);
    let id = cloth_rig.spawn(mesh, WorldPos::ORIGIN);
    let mut cape =
        CharacterCloth::new(cloth_rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    for _ in 0..40 {
        blow(&mut cape, &rows);
    }
    cloth_rig
        .characters
        .set_cloth(id, Some((&cape, 1.0)))
        .unwrap();
    let views = [camera(), shadow_view()];
    for _ in 0..3 {
        cloth_rig.frame(&views);
    }
    assert_eq!(cloth_rig.stats(), (1, 0));

    let drawn = cloth_rig.vertices(id);
    let mut baked = data.clone();
    let mut moved = 0.0f32;
    for i in cape_run() {
        moved = moved.max((v3(drawn[i].position) - v3(data.positions[i])).length());
        baked.positions[i] = drawn[i].position;
        baked.normals[i] = drawn[i].normal;
        baked.tangents[i] = drawn[i].tangent;
    }
    assert!(moved > 0.2, "the wind took it {moved} m");
    let mesh = baked_rig.mesh(&baked);
    baked_rig.spawn(mesh, WorldPos::ORIGIN);
    for _ in 0..3 {
        baked_rig.frame(&views);
    }

    let (a, b) = (cloth_rig.gbuffer(MAIN), baked_rig.gbuffer(MAIN));
    assert!(drawn_texels(&a[GBUFFER_DEPTH]) > 100);
    assert_same(&a[GBUFFER_DEPTH], &b[GBUFFER_DEPTH], "G-buffer depth");
    let worst = a[GBUFFER_NORMAL]
        .as_chunks::<2>()
        .0
        .iter()
        .zip(b[GBUFFER_NORMAL].as_chunks::<2>().0)
        .map(|(a, b)| half_steps(*a, *b))
        .max()
        .unwrap();
    println!("the normal target differs by {worst} steps at most");
    assert!(worst <= 1, "{worst}");
    let [a, b] = [&cloth_rig, &baked_rig].map(|r| r.r.capture(SHADOW).unwrap().bytes);
    assert!(drawn_texels(&a) > 100, "the shadow view has it");
    assert_same(&a, &b, "shadow view");
    let [a, b] = [&cloth_rig, &baked_rig].map(|r| r.capture(MAIN, CASCADE_SHADOWS));
    assert!(drawn_texels(&a) > 100, "the cascade has it");
    assert_same(&a, &b, "cascade");
}

#[test]
fn characters_without_cloth_are_untouched() {
    let data = figure(COLUMNS, ROWS);
    let away = at(0.0, 0.0, 8.0);
    // The second view sees only the garmented character.
    let second =
        View::perspective(ViewId(2), at(0.5, 1.25, 11.0), 1.0, W, H).looking_at(at(0.0, 1.0, 8.0));
    // Behind the first camera, which looks along -z from z 3.
    let views = [camera(), second];
    // Alone; beside a character with a garment; beside the same one without.
    let mut rigs = Vec::new();
    for (beside, cloth) in [(false, false), (true, true), (true, false)] {
        let Some(mut rig) = Rig::lit() else { return };
        let mesh = rig.mesh(&data);
        let plain = rig.spawn(mesh, WorldPos::ORIGIN);
        let other = beside.then(|| rig.spawn(mesh, away));
        let part = rig.cape(mesh, &data);
        let start = turned(0.0, Vec3::ZERO);
        let mut cape =
            CharacterCloth::new(part, &cape_desc(), &pose_at(away, Quat::IDENTITY, &start))
                .unwrap();
        for tick in 0..6 {
            let rows = turned(tick as f32 * 0.05, v(0.0, tick as f32 * 0.01, 0.0));
            rig.set_pose(plain, &rows);
            if let Some(other) = other {
                rig.set_pose(other, &rows);
                if cloth {
                    let pose = pose_at(away, Quat::IDENTITY, &rows);
                    cape.step(&pose, DT, v(0.0, 0.0, 5.0), &[]).unwrap();
                    rig.characters.set_cloth(other, Some((&cape, 1.0))).unwrap();
                }
            }
            rig.frame(&views);
        }
        assert_eq!(rig.stats(), (u32::from(cloth), 0));
        rigs.push((rig, plain, other));
    }
    let [(alone, plain, _), (cloth, _, with), (skinned, _, without)] = &rigs[..] else {
        unreachable!()
    };
    assert_same_gbuffer(alone, cloth, "beside a garment");
    assert_same(&alone.image(), &cloth.image(), "the lit frame");
    assert_eq!(
        bits(&alone.vertices(*plain)),
        bits(&cloth.vertices(*plain)),
        "vertices"
    );
    let (a, b) = (
        alone.characters.skinning().stats(),
        cloth.characters.skinning().stats(),
    );
    let (all, run) = (data.positions.len() as u32, cape_run().len() as u32);
    let mut rest = b;
    (rest.instances, rest.deformed) = (b.instances - 1, b.deformed - run);
    rest.vertices -= all - run;
    assert_eq!(a, rest, "stats without the garment's instance");
    // Its own body and hat are skinned as ever.
    let (with, without) = (
        bits(&cloth.vertices(with.unwrap())),
        bits(&skinned.vertices(without.unwrap())),
    );
    for i in (0..with.len()).filter(|i| !cape_run().contains(i)) {
        assert_eq!(with[i], without[i], "vertex {i} of the garmented character");
    }
    assert_ne!(with, without, "the garment moved");
}

#[test]
fn a_character_that_is_all_cloth_is_drawn() {
    let Some(mut rig) = Rig::lit() else { return };
    let mut data = MeshData::default();
    append(&mut data, &sheet(COLUMNS, ROWS), |p| {
        (v(p.x, p.y + 1.5, 0.25), 1.0)
    });
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let part = rig.characters.cloth_part(mesh, &data, 0).unwrap();
    assert_eq!(part.vertices(), 0..COLUMNS * ROWS);
    let desc = CharacterClothDesc {
        pinned: (0..COLUMNS).collect(),
        ..cape_desc()
    };
    let rows = still_pose();
    let mut cape = CharacterCloth::new(part, &desc, &pose(&rows)).unwrap();
    for _ in 0..3 {
        blow(&mut cape, &rows);
        rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
        rig.frame(&[camera(), shadow_view()]);
    }
    let stats = rig.characters.skinning().stats();
    assert_eq!(
        (stats.instances, stats.vertices, stats.deformed),
        (1, 0, COLUMNS * ROWS)
    );
    let passes = &rig.r.last_report().passes;
    assert!(
        !passes.iter().any(|p| p.ends_with(SKIN_PASS)),
        "no empty dispatch: {passes:?}"
    );
    assert!(drawn_texels(&rig.capture(MAIN, GBUFFER_DEPTH)) > 100);
    assert!(drawn_texels(&rig.r.capture(SHADOW).unwrap().bytes) > 100);
    assert!(drawn_texels(&rig.capture(MAIN, CASCADE_SHADOWS)) > 100);
}

#[test]
fn ecs_garments_draw_like_handle_ones() {
    let data = figure(COLUMNS, ROWS);
    let (Some(mut handle), Some(mut ecs)) = (Rig::lit(), Rig::lit()) else {
        return;
    };
    let mesh = handle.mesh(&data);
    let id = handle.spawn(mesh, WorldPos::ORIGIN);
    assert_eq!(ecs.mesh(&data), mesh);
    let material = ecs.material();
    let rows = still_pose();
    let new =
        |rig: &Rig| CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    let mut cape = new(&handle);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    world.insert(entity, new(&ecs)).unwrap();
    for tick in 0..4u8 {
        let rows = turned(f32::from(tick) * 0.1, Vec3::ZERO);
        blow(&mut cape, &rows);
        handle.set_pose(id, &rows);
        world
            .insert(entity, CharacterPose { rows: rows.into() })
            .unwrap();
        blow(world.get_mut::<CharacterCloth>(entity).unwrap(), &rows);
        for alpha in [0.25, 1.0] {
            handle
                .characters
                .set_cloth(id, Some((&cape, alpha)))
                .unwrap();
            handle.frame(&[camera()]);
            world.insert_resource(TickAlpha(alpha));
            ecs.r.extract(&world);
            ecs.frame(&[camera()]);
            assert_eq!((handle.stats(), ecs.stats()), ((1, 0), (1, 0)));
            assert_same_gbuffer(&handle, &ecs, &format!("tick {tick} at {alpha}"));
        }
    }
    // Taken away, it is skinned again.
    let _ = world.remove::<CharacterCloth>(entity);
    handle.characters.set_cloth(id, None).unwrap();
    ecs.r.extract(&world);
    for rig in [&mut handle, &mut ecs] {
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (0, 0));
        assert_eq!(rig.characters.skinning().stats().deformed, 0);
    }
    assert_same_gbuffer(&handle, &ecs, "removed");
    let skinned = handle.vertices(id);
    let rows = turned(0.3, Vec3::ZERO);
    assert_eq!(skinned.len(), data.positions.len());
    for (i, vertex) in skinned.iter().enumerate() {
        let expected = v3(skin(&data, i, &rows));
        assert!((v3(vertex.position) - expected).length() < 1e-5, "{i}");
    }
    // A garment the handle gave an entity's character is not the extract's to take away.
    let given = CharacterId(0);
    ecs.characters.set_cloth(given, Some((&cape, 1.0))).unwrap();
    ecs.r.extract(&world);
    ecs.frame(&[camera()]);
    assert_eq!(ecs.stats(), (1, 0));
}

/// The component's path: a tracked entity that snaps shows no motion for its garment, whose cloth
/// is carried and stepped in the same tick, on the frame that draws it there.
#[test]
fn an_ecs_garment_that_snaps_has_no_motion() {
    let Some(mut rig) = Rig::lit() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let material = rig.material();
    let start = still_pose();
    let cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&start)).unwrap();
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    let still_rows = CharacterPose { rows: start.into() };
    world.insert(entity, still_rows).unwrap();
    world.insert(entity, cape).unwrap();
    assert!(PreviousTransform::track(&mut world, entity));
    let mut recorder = TickRecorder::new();
    let mut tick = |world: &mut World, x: f64, snap: bool| {
        recorder.record(world);
        let place = at(x, 0.0, 0.0);
        world.get_mut::<WorldTransform>(entity).unwrap().position = place;
        let rows = if snap {
            turned(0.3, Vec3::ZERO)
        } else {
            still_pose()
        };
        world.get_mut::<CharacterPose>(entity).unwrap().rows = rows.into();
        let pose = pose_at(place, Quat::IDENTITY, &rows);
        if snap {
            PreviousTransform::snap(world, entity);
        }
        let cape = world.get_mut::<CharacterCloth>(entity).unwrap();
        if snap {
            cape.teleport(&pose).unwrap();
        }
        cape.step(&pose, DT, v(1.0, 0.5, 4.0), &[]).unwrap();
    };
    // The garment as drawn, and how many texels of the motion target are not zero.
    let mut draw = |world: &mut World, alpha: f32| {
        world.insert_resource(TickAlpha(alpha));
        rig.r.extract(world);
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (1, 0));
        assert!(drawn_texels(&rig.capture(MAIN, GBUFFER_DEPTH)) > 100);
        let motion = rig.capture(MAIN, GBUFFER_MOTION);
        let moving = motion
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|t| {
                t.as_chunks::<2>()
                    .0
                    .iter()
                    .any(|h| u16::from_le_bytes(*h) & 0x7fff != 0)
            })
            .count();
        (rig.vertices(CharacterId(0))[cape_run()].to_vec(), moving)
    };
    tick(&mut world, 0.0, false);
    draw(&mut world, 1.0);
    tick(&mut world, 0.05, false);
    let (before, moving) = draw(&mut world, 0.5);
    assert_ne!(previous(&before), positions(&before), "a tick moves it");
    assert!(moving > 100, "{moving} texels move");

    tick(&mut world, -0.25, true);
    let (snapped, moving) = draw(&mut world, 0.5);
    assert_ne!(positions(&snapped), positions(&before));
    assert_eq!(previous(&snapped), positions(&snapped), "the snap's frame");
    assert_eq!(moving, 0, "texels that move on the snap's frame");

    // Later frames have motion again, from where the snap's frame drew it.
    let (after, _) = draw(&mut world, 1.0);
    assert_eq!(previous(&after), positions(&snapped));
    assert_ne!(positions(&after), positions(&snapped));
}

#[test]
fn pins_stay_on_the_skeleton() {
    let Some(mut rig) = Rig::new() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let step = 10f32.to_radians();
    let start = turned(0.0, Vec3::ZERO);
    let mut cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&start)).unwrap();
    let bound = 0.3 * (1.0 - (step * 0.5).cos()) + 1e-5;
    let mut worst = 0.0f32;
    for tick in 1..=12 {
        let angle = tick as f32 * step;
        blow(&mut cape, &turned(angle, Vec3::ZERO));
        for alpha in [0.25, 0.5, 0.75, 1.0] {
            let rows = turned(angle - (1.0 - alpha) * step, Vec3::ZERO);
            rig.set_pose(id, &rows);
            rig.characters.set_cloth(id, Some((&cape, alpha))).unwrap();
            rig.frame(&[camera()]);
            let drawn = rig.vertices(id);
            for i in top_row() {
                let (got, want) = (drawn[i as usize].position, skin(&data, i as usize, &rows));
                if alpha == 1.0 {
                    assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits), "pin {i}");
                }
                let off = (v3(got) - v3(want)).length();
                worst = worst.max(off);
                assert!(off <= bound, "pin {i} at {alpha}: {off} m over {bound}");
            }
        }
    }
    println!(
        "pins between ticks: {:.4} mm of {:.4}",
        worst * 1e3,
        bound * 1e3
    );
}

/// A pin on a texture seam holds both of its sides, at the same bits, whatever each is weighted
/// to: they follow the side that was named first.
#[test]
fn a_pinned_seam_stays_closed() {
    let Some(mut rig) = Rig::new() else { return };
    // The front layer alone: two halves of 5 by 5 vertices that meet at x = 0.
    let mut data = doubled();
    let half = data.indices.len() / 2;
    data.indices.truncate(half);
    data.positions.truncate(50);
    data.normals.truncate(50);
    data.uvs.truncate(50);
    data.tangents.truncate(50);
    data.joints = vec![[0, 1, 0, 0]; 50];
    data.weights = (0..50)
        .map(|i| {
            if i < 25 {
                [0.0, 1.0, 0.0, 0.0]
            } else {
                [0.5, 0.5, 0.0, 0.0]
            }
        })
        .collect();
    let (left, right) = (4u32, 25u32);
    assert_eq!(
        data.positions[left as usize],
        data.positions[right as usize]
    );
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let part = rig.characters.cloth_part(mesh, &data, 0).unwrap();
    for pinned in [vec![left], vec![right], vec![right, left]] {
        let mut desc = cape_desc();
        desc.pinned = pinned.clone();
        let mut cloth =
            CharacterCloth::new(part.clone(), &desc, &pose(&turned(0.0, Vec3::ZERO))).unwrap();
        for tick in 1..=5 {
            let rows = turned(tick as f32 * 0.1, Vec3::ZERO);
            blow(&mut cloth, &rows);
            rig.set_pose(id, &rows);
            for alpha in [0.5, 1.0] {
                rig.characters.set_cloth(id, Some((&cloth, alpha))).unwrap();
                rig.frame(&[camera()]);
                assert_eq!(rig.stats(), (1, 0));
                let drawn = positions(&rig.vertices(id));
                let sides = [left, right].map(|i| drawn[i as usize]);
                assert_eq!(sides[0], sides[1], "{pinned:?}, tick {tick} at {alpha}");
                if alpha == 1.0 {
                    let named = skin(&data, pinned[0] as usize, &rows);
                    assert_eq!(sides[0], named.map(f32::to_bits), "{pinned:?}, tick {tick}");
                }
            }
        }
    }
}

/// A refused step, whatever refused it, leaves the last tick's shape at every alpha instead of
/// the way to it from the tick before, and the next good step blends on from there.
#[test]
fn a_refused_step_holds_the_last_shape() {
    let Some(mut rig) = Rig::new() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let rows = still_pose();
    let bad_scale = ClothPose {
        scale: Vec3::ZERO,
        ..pose(&rows)
    };
    // The frame's own check passes, and the simulation refuses the target.
    let mut bad_rows = rows;
    bad_rows[0][3] = f32::NAN;
    let bad_place = pose_at(at(f64::NAN, 0.0, 0.0), Quat::IDENTITY, &rows);
    let still_air = Vec3::ZERO;
    type Refusal<'a> = &'a dyn Fn(&mut CharacterCloth) -> Result<(), CharacterError>;
    let refusals: [(&str, Refusal<'_>); 7] = [
        ("wind", &|c| {
            c.step(&pose(&rows), DT, Vec3::ONE * f32::NAN, &[])
        }),
        ("dt", &|c| c.step(&pose(&rows), f32::NAN, still_air, &[])),
        ("scale", &|c| c.step(&bad_scale, DT, still_air, &[])),
        ("a pin", &|c| c.step(&pose(&bad_rows), DT, still_air, &[])),
        ("position", &|c| c.step(&bad_place, DT, still_air, &[])),
        ("a teleport", &|c| c.teleport(&bad_place)),
        ("a reset", &|c| c.reset(&bad_place)),
    ];
    let mut cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    let cape = &mut cape;
    let mut draw = |cape: &CharacterCloth, alpha: f32| {
        rig.characters.set_cloth(id, Some((cape, alpha))).unwrap();
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (1, 0));
        rig.vertices(id)[cape_run()].to_vec()
    };
    for (why, refuse) in refusals {
        for _ in 0..5 {
            blow(cape, &rows);
        }
        let last = draw(cape, 1.0);
        assert_ne!(
            positions(&draw(cape, 0.0)),
            positions(&last),
            "{why}: it moves"
        );
        for _ in 0..2 {
            assert!(refuse(cape).is_err(), "{why}");
            for alpha in [0.0, 0.5, 1.0] {
                assert_eq!(
                    positions(&draw(cape, alpha)),
                    positions(&last),
                    "{why} at {alpha}"
                );
            }
        }
        // Recovered: from the held shape to the new one.
        blow(cape, &rows);
        assert_eq!(
            positions(&draw(cape, 0.0)),
            positions(&last),
            "{why}: after"
        );
        let now = draw(cape, 1.0);
        assert_ne!(positions(&now), positions(&last), "{why}: it moves again");
        let half: Vec<[u32; 3]> = last
            .iter()
            .zip(&now)
            .map(|(a, b)| v3(a.position).lerp(v3(b.position), 0.5))
            .map(|p| [p.x, p.y, p.z].map(f32::to_bits))
            .collect();
        assert_eq!(positions(&draw(cape, 0.5)), half, "{why}: halfway after");
    }
}

/// The skinning pass shared with a `SkinningFeature`. Added after the characters it changes
/// nothing. Added before them it has skinned the frame when the garment is ready, so the garment
/// is skinned with the character and counted, and never drawn a frame late.
#[test]
fn a_shared_pass_prepared_first_skins_the_garment() {
    let data = figure(COLUMNS, ROWS);
    for shared_first in [false, true] {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let skinning = Skinning::new();
        let characters = Characters::with_skinning(skinning.clone());
        let feature = CharacterFeature::with_characters(characters.clone());
        let crowds = feature.crowds();
        let shared = SkinningFeature::new(skinning.clone());
        if shared_first {
            r.add_feature(Box::new(shared)).expect("skinning");
            r.add_feature(Box::new(feature)).expect("characters");
        } else {
            r.add_feature(Box::new(feature)).expect("characters");
            r.add_feature(Box::new(shared)).expect("skinning");
        }
        let mut rig = Rig {
            r,
            characters,
            crowds,
            lighting: None,
        };
        let mesh = rig.mesh(&data);
        let id = rig.spawn(mesh, WorldPos::ORIGIN);
        let start = still_pose();
        let mut cape =
            CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&start)).unwrap();
        for tick in 1..=4 {
            let rows = turned(tick as f32 * 0.1, Vec3::ZERO);
            blow(&mut cape, &rows);
            rig.set_pose(id, &rows);
            rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
            rig.frame(&[camera()]);
            let run = cape_run().len() as u32;
            let (stats, deformed) = if shared_first {
                ((0, 1), 0)
            } else {
                ((1, 0), run)
            };
            assert_eq!(rig.stats(), stats, "tick {tick}");
            assert_eq!(skinning.stats().deformed, deformed, "tick {tick}");
            // The whole mesh, or all but the free part of the garment, is where this frame's
            // pose skins it.
            let drawn = rig.vertices(id);
            let off = |i: usize| (v3(drawn[i].position) - v3(skin(&data, i, &rows))).length();
            let pins_end = top_row().len() + cape_run().start;
            let end = if shared_first { drawn.len() } else { pins_end };
            for i in 0..end {
                assert!(off(i) < 1e-5, "tick {tick}: vertex {i} is {} m off", off(i));
            }
            let free = cape_run().map(off).fold(0.0, f32::max);
            assert_eq!(free > 1e-3, !shared_first, "tick {tick}: {free} m");
        }
    }
}

#[test]
fn frames_between_ticks_blend_and_follow_the_visual_offset() {
    let Some(mut rig) = Rig::new() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let material = rig.material();
    let rows = still_pose();
    let cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    world.insert(entity, cape).unwrap();
    let id = CharacterId(0);
    let mut draw = |world: &World| {
        rig.r.extract(world);
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (1, 0));
        rig.vertices(id)[cape_run()].to_vec()
    };
    for _ in 0..5 {
        blow(world.get_mut::<CharacterCloth>(entity).unwrap(), &rows);
    }
    let before = draw(&world);
    blow(world.get_mut::<CharacterCloth>(entity).unwrap(), &rows);
    // No alpha at all is the last tick.
    let last = draw(&world);
    assert_ne!(positions(&before), positions(&last));
    let mut at_alpha = |world: &mut World, alpha: f32| {
        world.insert_resource(TickAlpha(alpha));
        draw(world)
    };
    let one = at_alpha(&mut world, 1.0);
    assert_eq!(positions(&one), positions(&last));
    let zero = at_alpha(&mut world, 0.0);
    assert_eq!(positions(&zero), positions(&before));
    let quarter = at_alpha(&mut world, 0.25);
    let lerped: Vec<[u32; 3]> = before
        .iter()
        .zip(&last)
        .map(|(a, b)| v3(a.position).lerp(v3(b.position), 0.25))
        .map(|p| [p.x, p.y, p.z].map(f32::to_bits))
        .collect();
    assert_eq!(positions(&quarter), lerped);
    // An offset moves the character, garment and all, and no vertex on it.
    world
        .insert(
            entity,
            VisualOffset {
                translation: v(0.3, -0.1, 0.2),
                rotation: Quat::from_axis_angle(Vec3::Y, 0.4),
            },
        )
        .unwrap();
    assert_eq!(positions(&at_alpha(&mut world, 0.25)), positions(&quarter));
}

/// An entity animation demotes to a crowd member and promotes again (CHAR-07): the member is drawn
/// without a garment, as one that never had one is, and the character gets it back where the cloth
/// is by then, with no motion from before and nothing given twice.
#[test]
fn a_demoted_character_gets_its_garment_back() {
    let (Some(mut rig), Some(mut bare), Some(mut fresh)) = (Rig::lit(), Rig::lit(), Rig::lit())
    else {
        return;
    };
    let data = figure(COLUMNS, ROWS);
    let start = still_pose();
    let mesh = fresh.mesh(&data);
    let mut worlds = Vec::new();
    for (rig, dressed) in [(&mut rig, true), (&mut bare, false)] {
        let device = rig.r.device().clone();
        assert_eq!(rig.mesh(&data), mesh);
        let material = rig.material();
        let mut atlas = AnimTexture::new(2, 30.0).unwrap();
        atlas.add_clip(5, 1.0, 1, &start).unwrap();
        let atlas = rig.crowds.add_atlas(&device, atlas).unwrap();
        let crowd = rig
            .crowds
            .add_mesh(&device, rig.r.scene_mut(), &data, atlas)
            .unwrap();
        let mut world = World::new(WorldDesc::default());
        let entity = world.spawn();
        let character = SkinnedCharacter::new(mesh, material);
        world.insert(entity, character).unwrap();
        let member = CrowdCharacter::new(crowd, material);
        world.insert(entity, member).unwrap();
        let place = WorldTransform::at(WorldPos::ORIGIN);
        world.insert(entity, place).unwrap();
        let rows = CharacterPose { rows: start.into() };
        world.insert(entity, rows).unwrap();
        if dressed {
            let part = rig.cape(mesh, &data);
            let cape = CharacterCloth::new(part, &cape_desc(), &pose(&start)).unwrap();
            world.insert(entity, cape).unwrap();
        }
        worlds.push((world, entity));
    }
    let (mut bare_world, bare_entity) = worlds.pop().unwrap();
    let (mut world, entity) = worlds.pop().unwrap();
    let as_member = CrowdFrame {
        clip_key: 5,
        phase: 0.0,
        facing: 0.0,
    };
    let vertices = data.positions.len() as u32;
    let cape = cape_run().len() as u32;
    let draw = |rig: &mut Rig, world: &World| {
        rig.r.extract(world);
        rig.frame(&[camera()]);
    };
    let step = |world: &mut World| blow(world.get_mut(entity).unwrap(), &start);
    // The character's id is new each time it is promoted.
    let garment = |rig: &Rig, id: u32| rig.vertices(CharacterId(id))[cape_run()].to_vec();
    // What the pass skinned and was given, the garments, and the crowd.
    let counts = |rig: &Rig| {
        let s = rig.characters.skinning().stats();
        let crowd = rig.crowds.stats();
        ((s.vertices, s.deformed), rig.stats(), crowd.drawn)
    };
    let dressed = ((vertices - cape, cape), (1, 0), 0);

    for _ in 0..6 {
        step(&mut world);
        draw(&mut rig, &world);
        assert_eq!(counts(&rig), dressed);
    }
    let mut last = garment(&rig, 0);
    assert_ne!(previous(&last), positions(&last), "it was moving");
    draw(&mut bare, &bare_world);

    // The id each promotion makes, how many frames the entity is a member for before it, and
    // whether its cloth is stepped meanwhile.
    for (id, frames, stepped) in [(1, 3, false), (2, 1, true), (3, 2, true)] {
        world.insert(entity, as_member).unwrap();
        bare_world.insert(bare_entity, as_member).unwrap();
        for k in 0..frames {
            if stepped {
                step(&mut world);
            }
            draw(&mut rig, &world);
            draw(&mut bare, &bare_world);
            assert_eq!(counts(&rig), ((0, 0), (0, 0), 1), "member {k} before {id}");
            assert_eq!(rig.characters.len(), 0);
            assert_same_gbuffer(&rig, &bare, &format!("member {k} before {id}"));
        }
        world.remove::<CrowdFrame>(entity).unwrap();
        bare_world.remove::<CrowdFrame>(bare_entity).unwrap();
        let cloth = world.get_mut::<CharacterCloth>(entity).unwrap();
        if !stepped {
            cloth.teleport(&pose(&start)).unwrap();
        }
        blow(cloth, &start);
        let cloth = cloth.clone();
        draw(&mut rig, &world);
        draw(&mut bare, &bare_world);
        assert_eq!(counts(&rig), dressed, "promoted as {id}");
        assert_eq!((rig.characters.len(), rig.crowds.len()), (1, 0));
        let back = garment(&rig, id);
        assert_eq!(previous(&back), positions(&back), "no streak as {id}");
        assert_ne!(positions(&back), positions(&last), "the cloth moved on");

        // It is the frame of a character that never was a member, given the same cloth.
        let twin = fresh.spawn(mesh, WorldPos::ORIGIN);
        fresh.set_pose(twin, &start);
        fresh
            .characters
            .set_cloth(twin, Some((&cloth, 1.0)))
            .unwrap();
        fresh.frame(&[camera()]);
        let (a, b) = (
            bits(&rig.vertices(CharacterId(id))),
            bits(&fresh.vertices(twin)),
        );
        let differ = a.iter().zip(&b).position(|(a, b)| a != b);
        assert_eq!((a.len(), differ), (b.len(), None), "vertices as {id}");
        for name in [GBUFFER_DEPTH, GBUFFER_NORMAL, GBUFFER_MOTION] {
            let (a, b) = (rig.capture(MAIN, name), fresh.capture(MAIN, name));
            assert_same(&a, &b, &format!("{name} as {id}"));
        }
        fresh.characters.despawn(fresh.r.scene_mut(), twin);

        // The next frame moves from there.
        step(&mut world);
        draw(&mut rig, &world);
        last = garment(&rig, id);
        assert_eq!(previous(&last), positions(&back), "motion again as {id}");
        assert_ne!(positions(&last), positions(&back));
        // And a frame without a tick is still, so nothing given before is drawn.
        draw(&mut rig, &world);
        let held = garment(&rig, id);
        assert_eq!(previous(&held), positions(&held));
        assert_eq!(counts(&rig), dressed);
    }

    // Demoted, then given no cloth while a member: skinned when it is promoted.
    world.insert(entity, as_member).unwrap();
    draw(&mut rig, &world);
    let _ = world.remove::<CharacterCloth>(entity);
    world.remove::<CrowdFrame>(entity).unwrap();
    draw(&mut rig, &world);
    assert_eq!(counts(&rig), ((vertices, 0), (0, 0), 0));
}

#[test]
fn motion_is_zero_when_still_first_or_teleported() {
    let Some(mut rig) = Rig::new() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let rows = still_pose();
    let mut cape = CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    let aside =
        View::perspective(MAIN, at(0.5, 1.25, 3.0), 1.0, W, H).looking_at(at(0.5, 1.25, 9.0));
    let mut draw = |rig: &mut Rig, step: bool, view: View| {
        if step {
            blow(&mut cape, &rows);
        }
        rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
        rig.frame(&[view]);
        rig.vertices(id)[cape_run()].to_vec()
    };
    let still = |v: &[SkinnedVertex], why: &str| {
        assert_eq!(previous(v), positions(v), "{why}");
    };
    // This frame's motion is exactly from where the last frame drew it.
    let moved = |last: &mut Vec<SkinnedVertex>, now: Vec<SkinnedVertex>, why: &str| {
        assert_eq!(previous(&now), positions(last), "{why}");
        assert_ne!(positions(&now), positions(last), "{why}");
        *last = now;
    };
    let mut last = draw(&mut rig, true, camera());
    still(&last, "the first frame");
    moved(&mut last, draw(&mut rig, true, camera()), "a tick");
    moved(&mut last, draw(&mut rig, true, camera()), "another");
    let held = draw(&mut rig, false, camera());
    still(&held, "nothing stepped");
    // Without a new call the last one holds.
    rig.frame(&[camera()]);
    still(&rig.vertices(id)[cape_run()], "nothing set");
    assert_eq!(rig.stats(), (1, 0));

    // A teleport: the garment steps in the same frame and shows no motion for it.
    rig.characters
        .teleport(
            rig.r.scene_mut(),
            id,
            at(0.1, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    last = draw(&mut rig, true, camera());
    still(&last, "teleported");
    moved(
        &mut last,
        draw(&mut rig, true, camera()),
        "after the teleport",
    );

    // Out of sight for two frames.
    for _ in 0..2 {
        draw(&mut rig, true, aside.clone());
        assert_eq!(rig.stats(), (0, 0), "out of sight");
    }
    last = draw(&mut rig, true, camera());
    still(&last, "seen again");
    moved(&mut last, draw(&mut rig, true, camera()), "seen twice");

    // Into the crowd LOD and back: each side of the switch is still, and near is no switch.
    let chain = |edge: [f32; 3]| CharacterLodChain {
        distances_m: edge,
        ..CharacterLodChain::default()
    };
    let near = chain([0.5, 100.0, 200.0]);
    rig.characters.set_lod_chain(near);
    moved(&mut last, draw(&mut rig, true, camera()), "hero to near");
    assert_eq!(rig.characters.lod(id), Some(CharacterLod::Near));
    rig.characters.set_lod_chain(chain([0.25, 0.5, 200.0]));
    let crowd = draw(&mut rig, true, camera());
    assert_eq!(rig.characters.lod(id), Some(CharacterLod::Crowd));
    assert_eq!(rig.stats(), (0, 1));
    still(&crowd, "skinned from the garment");
    rig.characters.set_lod_chain(near);
    let back = draw(&mut rig, true, camera());
    assert_eq!(rig.stats(), (1, 0));
    still(&back, "back from the crowd");
}

#[test]
fn cloth_100_km_away_is_bit_identical() {
    let data = figure(COLUMNS, ROWS);
    let mut runs = Vec::new();
    for base in [0.0, 100_000.0] {
        let Some(mut rig) = Rig::lit() else { return };
        rig.r.set_origin(Some(at(base, 0.0, 0.0)));
        let mesh = rig.mesh(&data);
        let id = rig.spawn(mesh, at(base, 0.0, 0.0));
        let mut cape = CharacterCloth::new(
            rig.cape(mesh, &data),
            &cape_desc(),
            &pose_at(at(base, 0.0, 0.0), Quat::IDENTITY, &still_pose()),
        )
        .unwrap();
        let mut frames = Vec::new();
        for tick in 1..=120u32 {
            // 1.4 m/s in steps of 24/1024 m, turning and swaying.
            let x = base + f64::from(tick * 24) / 1024.0;
            let position = at(x, f64::from(tick % 16) / 1024.0, 0.0);
            let t = tick as f32 * DT;
            let rows = turned(0.5 * (t * 4.0).sin(), v(0.0, 0.03 * (t * 9.0).sin(), 0.0));
            let rotation = Quat::from_axis_angle(Vec3::Y, 0.3 * t);
            let torso = ClothCollider {
                velocity: v(24.0 / 1024.0 / DT, 0.0, 0.0),
                ..ClothCollider::new(
                    ClothShape::Capsule {
                        half_height: 0.5,
                        radius: 0.15625,
                    },
                    at(x, 0.75, 0.0),
                )
            };
            cape.step(
                &pose_at(position, rotation, &rows),
                DT,
                v(-1.0, 0.0, 2.0),
                &[torso],
            )
            .unwrap();
            if tick % 10 != 0 {
                continue;
            }
            rig.characters.set_cloth(id, Some((&cape, 0.5))).unwrap();
            rig.set_pose(id, &rows);
            rig.characters
                .set_transform(rig.r.scene_mut(), id, position, rotation, Vec3::ONE)
                .unwrap();
            let eye = View::perspective(MAIN, at(x + 0.5, 1.25, 3.0), 1.0, W, H)
                .looking_at(at(x, 1.0, 0.0));
            rig.frame(&[eye]);
            assert_eq!(rig.stats(), (1, 0));
            frames.push((bits(&rig.vertices(id)), rig.gbuffer(MAIN)));
        }
        runs.push(frames);
    }
    assert_eq!(runs[0].len(), 12);
    for (k, (here, there)) in runs[0].iter().zip(&runs[1]).enumerate() {
        let differ = here.0.iter().zip(&there.0).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "vertices of frame {k}");
        for (name, bytes) in &here.1 {
            assert_same(bytes, &there.1[name], &format!("frame {k}: {name}"));
        }
        assert!(drawn_texels(&here.1[GBUFFER_DEPTH]) > 100, "frame {k}");
    }
}

/// The body stands at the origin and its garment, held by nothing, has blown 14 m along x.
#[test]
fn a_cape_past_the_bounds_is_seen_and_cast() {
    let Some(mut rig) = Rig::lit() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    let rows = still_pose();
    let mut desc = cape_desc();
    desc.pinned.clear();
    desc.cloth.gravity = Vec3::ZERO;
    let mut cape = CharacterCloth::new(rig.cape(mesh, &data), &desc, &pose(&rows)).unwrap();
    let mut x = 0.0f64;
    while x < 14.0 {
        cape.step(&pose(&rows), DT, v(60.0, 0.0, 0.0), &[]).unwrap();
        rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
        let drawn = rig.characters.bounds(rig.r.scene(), id).unwrap();
        // The bounds hold the body at 0 and the garment at x.
        x = f64::from(drawn.0.x) * 2.0;
    }
    let instance = rig.characters.instance(id).unwrap();
    // Only the cape: the body is 14 m to the left of what the camera frames.
    let at_cape = |eye: WorldPos, target: WorldPos| {
        View::perspective(MAIN, eye, 0.7, W, H).looking_at(target)
    };
    let seen = at_cape(at(x, 1.0, 4.0), at(x, 1.0, 0.0));
    // Looking down at the ground under it: it is above the frustum and between it and the sun.
    let under = at_cape(at(x, -7.0, 4.0), at(x, -9.0, 0.0));

    for bounded in [true, false] {
        rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
        if !bounded {
            // The control: without the garment's sphere the posed one culls it.
            rig.characters.skinning().set_extra_bounds(instance, None);
        }
        for _ in 0..3 {
            rig.frame(std::slice::from_ref(&seen));
        }
        let texels = drawn_texels(&rig.capture(MAIN, GBUFFER_DEPTH));
        println!("bounded {bounded}: {texels} texels in view");
        assert_eq!(texels > 20, bounded, "{texels} texels in view");
        // Its three submeshes, or none.
        assert_eq!(rig.characters.drawn(MAIN), 3 * u32::from(bounded));
        if bounded {
            assert_eq!(rig.stats(), (1, 0));
            let (centre, radius) = rig.characters.bounds(rig.r.scene(), id).unwrap();
            for v in rig.vertices(id) {
                let off = (v3(v.position) - centre).length();
                assert!(off <= radius, "{off} m from the centre of {radius} m");
            }
        }

        for _ in 0..3 {
            rig.frame(std::slice::from_ref(&under));
        }
        assert_eq!(rig.characters.drawn(MAIN), 0, "not in view");
        let texels = drawn_texels(&rig.capture(MAIN, CASCADE_SHADOWS));
        println!("bounded {bounded}: {texels} texels in the cascade");
        assert_eq!(texels > 20, bounded, "{texels} texels in the cascade");
    }
}

/// Why a frame skins the garment, set up on a rig whose character has a cape or none.
type Fallback<'a> = (&'a str, &'a dyn Fn(&mut Rig, CharacterMeshId));

#[test]
fn lods_and_bad_input_fall_back() {
    let data = figure(COLUMNS, ROWS);
    let lighter = figure(5, 9);
    let distances = |rig: &mut Rig, distances_m: [f32; 3]| {
        rig.characters.set_lod_chain(CharacterLodChain {
            distances_m,
            ..CharacterLodChain::default()
        });
    };
    let nothing = |_: &mut Rig, _: CharacterMeshId| {};
    let near_mesh = |rig: &mut Rig, mesh: CharacterMeshId| {
        let near = rig.mesh(&lighter);
        let lods = CharacterLods {
            near: Some(near.into()),
            crowd: None,
        };
        rig.characters.set_mesh_lods(mesh, lods).unwrap();
        distances(rig, [0.5, 100.0, 200.0]);
    };
    let near_only = |rig: &mut Rig, _: CharacterMeshId| distances(rig, [0.5, 100.0, 200.0]);
    let crowd = |rig: &mut Rig, _: CharacterMeshId| distances(rig, [0.25, 0.5, 200.0]);
    let cases: [Fallback; 6] = [
        ("the hero LOD", &nothing),
        ("the near LOD on the garment's mesh", &near_only),
        ("a lighter near mesh", &near_mesh),
        ("the crowd LOD", &crowd),
        ("another mesh's garment", &nothing),
        ("a position that is not finite", &nothing),
    ];
    for (k, (why, set_up)) in cases.iter().enumerate() {
        let (Some(mut with), Some(mut without)) = (Rig::lit(), Rig::lit()) else {
            return;
        };
        let mut vertices = Vec::new();
        for (rig, cloth) in [(&mut with, true), (&mut without, false)] {
            let mesh = rig.mesh(&data);
            let twin = rig.mesh(&data);
            set_up(rig, mesh);
            let id = rig.spawn(mesh, WorldPos::ORIGIN);
            let rows = turned(0.4, Vec3::ZERO);
            rig.set_pose(id, &rows);
            if cloth {
                let of = if k == 4 { twin } else { mesh };
                let part = rig.cape(of, &data);
                let mut cape = CharacterCloth::new(part, &cape_desc(), &pose(&rows)).unwrap();
                for _ in 0..10 {
                    blow(&mut cape, &rows);
                }
                if k == 5 {
                    // A character this small divides the simulated positions past `f32`.
                    let tiny = ClothPose {
                        scale: Vec3::ONE * 1e-39,
                        ..pose(&rows)
                    };
                    cape.step(&tiny, DT, Vec3::ZERO, &[]).unwrap();
                }
                rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
            }
            for _ in 0..2 {
                rig.frame(&[camera(), shadow_view()]);
            }
            vertices.push(bits(&rig.vertices(id)));
        }
        if k < 2 {
            assert_eq!(with.stats(), (1, 0), "{why}");
            assert_ne!(vertices[0], vertices[1], "{why}");
            continue;
        }
        assert_eq!(with.stats(), (0, 1), "{why}");
        assert_eq!(vertices[0], vertices[1], "{why}");
        assert_same_gbuffer(&with, &without, why);
        let [a, b] = [&with, &without].map(|r| r.r.capture(SHADOW).unwrap().bytes);
        assert_same(&a, &b, why);
    }
}

#[test]
fn garments_that_do_not_fit_are_refused() {
    let Some(mut rig) = Rig::new() else { return };
    let part = |rig: &mut Rig, data: &MeshData, part: u32| {
        let mesh = rig.mesh(data);
        rig.characters.cloth_part(mesh, data, part)
    };
    let says = |r: Result<(), CharacterError>, what: &str| match r {
        Err(CharacterError::InvalidCloth(why)) => {
            assert!(why.contains(what), "{why:?} does not say {what:?}");
        }
        other => panic!("{what}: {other:?}"),
    };
    let data = figure(COLUMNS, ROWS);
    let cape = part(&mut rig, &data, CAPE).unwrap();
    assert_eq!(cape.vertices(), 24..24 + COLUMNS * ROWS);
    assert_eq!(cape.positions().len(), cape_run().len());

    // A vertex another submesh uses.
    let mut shared = data.clone();
    let hat = shared.submeshes[2].start as usize;
    shared.indices[hat] = 30;
    says(part(&mut rig, &shared, CAPE).map(drop), "vertex 30");
    // A vertex in the middle that is in no triangle of the garment.
    let mut gap = data.clone();
    for i in &mut gap.indices[data.submeshes[1].start as usize..data.submeshes[1].end as usize] {
        if *i == 40 {
            *i = 41;
        }
    }
    says(part(&mut rig, &gap, CAPE).map(drop), "vertex 40");
    // Too many vertices.
    let mut large = sheet(129, 129);
    large.joints = vec![[0; 4]; 129 * 129];
    large.weights = vec![[1.0, 0.0, 0.0, 0.0]; 129 * 129];
    says(part(&mut rig, &large, 0).map(drop), "16641 vertices");
    // Data of another mesh, and a submesh there is not.
    let mesh = rig.mesh(&data);
    let other = rig.characters.cloth_part(mesh, &figure(5, 9), CAPE);
    says(other.map(drop), "not character mesh");
    assert!(matches!(
        rig.characters.cloth_part(mesh, &data, 3),
        Err(CharacterError::UnknownPart { part: 3, parts: 3 })
    ));
    assert!(matches!(
        rig.characters.cloth_part(CharacterMeshId(99), &data, CAPE),
        Err(CharacterError::UnknownMesh(CharacterMeshId(99)))
    ));

    let rows = still_pose();
    let scaled = |scale: Vec3| ClothPose {
        scale,
        ..pose(&rows)
    };
    let new = |desc: &CharacterClothDesc, pose: &ClothPose<'_>| {
        CharacterCloth::new(cape.clone(), desc, pose).map(drop)
    };
    for scale in [
        v(1.0, 2.0, 1.0),
        Vec3::ZERO,
        Vec3::ONE * -1.0,
        Vec3::ONE * f32::NAN,
        Vec3::ONE * f32::INFINITY,
    ] {
        says(new(&cape_desc(), &scaled(scale)), "scale");
        let mut cloth = CharacterCloth::new(cape.clone(), &cape_desc(), &pose(&rows)).unwrap();
        says(cloth.step(&scaled(scale), DT, Vec3::ZERO, &[]), "scale");
        says(cloth.teleport(&scaled(scale)), "scale");
        says(cloth.reset(&scaled(scale)), "scale");
    }
    let mut desc = cape_desc();
    desc.anchor = 2;
    says(new(&desc, &pose(&rows)), "anchor joint 2");
    let mut mirrored = rows;
    mirrored[1][0] = -1.0;
    says(new(&cape_desc(), &pose(&mirrored)), "anchor joint 1");
    let mut desc = cape_desc();
    desc.pinned.push(3);
    says(new(&desc, &pose(&rows)), "vertex 3");
    // What the simulation refuses is passed on.
    let mut desc = cape_desc();
    desc.cloth.density = -1.0;
    says(new(&desc, &pose(&rows)), "density");
    let unknown = CharacterId(7);
    assert!(matches!(
        rig.characters.set_cloth(unknown, None),
        Err(CharacterError::UnknownCharacter(CharacterId(7)))
    ));
}

/// The cloth's own frame: a scaled character on a turned joint starts at rest where it is skinned,
/// stays there through a step without gravity, and comes back to it after being carried across the map.
#[test]
fn a_garment_starts_at_rest_under_its_joint() {
    let Some(mut rig) = Rig::new() else { return };
    let data = figure(COLUMNS, ROWS);
    let mesh = rig.mesh(&data);
    let id = rig.spawn(mesh, WorldPos::ORIGIN);
    // The whole cape on joint 1, so its skinned shape is a rigid one.
    let mut rigid = data.clone();
    for i in cape_run() {
        rigid.weights[i] = [0.0, 1.0, 0.0, 0.0];
    }
    let rigid_mesh = rig.mesh(&rigid);
    let part = rig.cape(rigid_mesh, &rigid);
    // Joint 1 grown by 1.25 and turned, on a character of twice the size facing away.
    let mut rows = turned(0.7, v(0.1, 0.2, -0.1));
    for k in [0, 1, 2, 4, 5, 6, 8, 9, 10] {
        rows[1][k] *= 1.25;
    }
    let pose = |x: f64| ClothPose {
        position: at(x, 2.0, -3.0),
        rotation: Quat::from_axis_angle(v(0.2, 1.0, 0.1), 2.0),
        scale: Vec3::ONE * 2.0,
        rows: &rows,
    };
    let mut desc = cape_desc();
    desc.cloth.gravity = Vec3::ZERO;
    desc.cloth.air_drag = 0.0;
    let mut cape = CharacterCloth::new(part, &desc, &pose(0.0)).unwrap();
    let mut check = |cape: &CharacterCloth, why: &str| {
        // Drawn by a character of the garment's mesh, to read it back.
        rig.characters.despawn(rig.r.scene_mut(), id);
        let id = rig.spawn(rigid_mesh, WorldPos::ORIGIN);
        rig.characters.set_cloth(id, Some((cape, 1.0))).unwrap();
        rig.frame(&[camera()]);
        assert_eq!(rig.stats(), (1, 0), "{why}");
        let drawn = rig.vertices(id);
        rig.characters.despawn(rig.r.scene_mut(), id);
        for i in cape_run() {
            let off = (v3(drawn[i].position) - v3(skin(&rigid, i, &rows))).length();
            assert!(off < 1e-4, "{why}: vertex {i} is {off} m off");
        }
    };
    check(&cape, "new");
    cape.step(&pose(0.0), DT, Vec3::ZERO, &[]).unwrap();
    check(&cape, "stepped");
    cape.teleport(&pose(5_000.0)).unwrap();
    check(&cape, "teleported");
    // Farther than a tick may drag it: carried.
    cape.step(&pose(5_100.0), DT, Vec3::ZERO, &[]).unwrap();
    check(&cape, "carried");
    for _ in 0..10 {
        cape.step(&pose(5_100.0), DT, v(3.0, 0.0, 0.0), &[])
            .unwrap();
    }
    cape.reset(&pose(0.0)).unwrap();
    check(&cape, "reset");
}

/// An entity's `CharacterParts` dress its garment too (CHAR-47): the cape keeps its material and
/// its sheen while it is simulated and once it is skinned again.
#[test]
fn a_garment_keeps_its_parts_look() {
    let data = figure(COLUMNS, ROWS);
    let (Some(mut handle), Some(mut ecs)) = (Rig::lit(), Rig::lit()) else {
        return;
    };
    let mesh = handle.mesh(&data);
    let id = handle.spawn(mesh, WorldPos::ORIGIN);
    assert_eq!(ecs.mesh(&data), mesh);
    let coat = ecs.material();
    let blue = [&mut handle, &mut ecs].map(|rig| {
        let scene = rig.r.scene_mut();
        let blue = scene.add_material(MaterialParams {
            base_color: [0.05, 0.1, 0.7, 1.0],
            ..MaterialParams::default()
        });
        scene
            .set_material_flags(blue, MATERIAL_FLAG_TWO_SIDED)
            .unwrap();
        blue
    });
    assert_eq!(blue[0], blue[1]);
    let felt = ClothSheen {
        amount: 0.5,
        roughness: 0.7,
    };
    let (characters, scene) = (&handle.characters, handle.r.scene_mut());
    characters
        .set_part_materials(scene, id, &[coat, blue[0], coat])
        .unwrap();
    characters.set_part_sheen(id, CAPE, Some(felt)).unwrap();

    let rows = still_pose();
    let new =
        |rig: &Rig| CharacterCloth::new(rig.cape(mesh, &data), &cape_desc(), &pose(&rows)).unwrap();
    let mut cape = new(&handle);
    let mut world = World::new(WorldDesc::default());
    let entity = world.spawn();
    world
        .insert(entity, SkinnedCharacter::new(mesh, coat))
        .unwrap();
    world
        .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
        .unwrap();
    world.insert(entity, new(&ecs)).unwrap();
    let looks = vec![
        PartLook::default(),
        PartLook {
            material: Some(blue[1]),
            sheen: Some(felt),
            ..PartLook::default()
        },
    ];
    world.insert(entity, CharacterParts::new(looks)).unwrap();
    world
        .insert(entity, CharacterPose { rows: rows.into() })
        .unwrap();
    handle.set_pose(id, &rows);
    world.insert_resource(TickAlpha(1.0));
    let fabric = |rig: &Rig| {
        let device = rig.r.device();
        let lighting = rig.lighting.as_ref().unwrap();
        let emissive = lighting.read_capture(device, MAIN, GBUFFER_EMISSIVE);
        let words = emissive.unwrap().to_f32().unwrap();
        let cloth = (CLOTH_MODEL_ID, felt.param());
        words
            .iter()
            .filter(|p| decode_model_word(p[3]) == cloth)
            .count()
    };
    for _ in 0..3 {
        blow(&mut cape, &rows);
        blow(world.get_mut::<CharacterCloth>(entity).unwrap(), &rows);
    }
    handle.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
    for simulated in [1, 0] {
        if simulated == 0 {
            handle.characters.set_cloth(id, None).unwrap();
            let _ = world.remove::<CharacterCloth>(entity);
        }
        ecs.r.extract(&world);
        for rig in [&mut handle, &mut ecs] {
            rig.frame(&[camera()]);
            assert_eq!(rig.stats(), (simulated, 0));
            assert!(fabric(rig) > 200, "{} pixels of cape", fabric(rig));
        }
        assert_same_gbuffer(&handle, &ecs, &format!("simulated {simulated}"));
    }
}
