//! CHAR-42: a garment on a character's lighter mesh follows the one simulation, made from the full
//! mesh. CHAR-48: near the end of the near LOD it eases into the skinned mesh, and its pins are
//! skinned as the body is. How a vertex is bound and placed is tested in `src/cloth.rs`; these draw.

use std::sync::Arc;

use euc_char_render::{
    CharacterCloth, CharacterClothDesc, CharacterDesc, CharacterError, CharacterFeature,
    CharacterId, CharacterLodChain, CharacterLods, CharacterMeshId, CharacterPose, Characters,
    ClothLodMesh, ClothPart, ClothPose, ClothStats, SkinnedCharacter, SkinnedVertex,
    SkinningMethod,
};
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{ClothDesc, ClothMesh, WorldTransform};
use euc_renderer::{
    FrameInput, MaterialId, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const DT: f32 = 1.0 / 60.0;
/// The cape's submesh, after a body of one cube.
const CAPE: u32 = 1;
const BODY: u32 = 24;
/// The full cape's grid, and the lighter one's, whose vertices are every other one of it.
const FULL: (u32, u32) = (9, 17);
const LIGHT: (u32, u32) = (5, 9);
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

type Rows = [[f32; 12]; 1];

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn v3(p: [f32; 3]) -> Vec3 {
    v(p[0], p[1], p[2])
}

/// The one joint `x` metres aside.
fn aside(x: f32) -> Rows {
    let mut rows = [IDENTITY];
    rows[0][3] = x;
    rows
}

/// A body, and a cape 0.5 m by 1 m behind it hanging from 1.5 m, `scale` times that size about
/// its middle and `back` metres farther behind. All on one joint.
fn figure((columns, rows): (u32, u32), scale: f32, back: f32) -> MeshData {
    let mut mesh = MeshData::cube(1.0);
    for p in &mut mesh.positions {
        *p = [p[0] * 0.2, 0.75 + p[1] * 0.75, p[2] * 0.1];
    }
    assert_eq!(mesh.positions.len(), BODY as usize);
    let body = mesh.indices.len() as u32;
    let sheet = ClothMesh::sheet(0.5, 1.0, columns, rows);
    for p in &sheet.positions {
        mesh.positions
            .push([p.x * scale, 1.0 + (p.y + 0.5) * scale, 0.25 + back]);
        mesh.normals.push([0.0, 0.0, 1.0]);
        mesh.uvs.push([p.x, -p.y]);
    }
    let n = mesh.positions.len();
    mesh.tangents = vec![[1.0, 0.0, 0.0, -1.0]; n];
    mesh.joints = vec![[0; 4]; n];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; n];
    mesh.indices
        .extend(sheet.triangles.iter().flatten().map(|i| i + BODY));
    mesh.submeshes = vec![0..body, body..mesh.indices.len() as u32];
    mesh
}

struct Rig {
    r: Renderer,
    characters: Characters,
    data: MeshData,
    lighter: MeshData,
    mesh: CharacterMeshId,
    light: CharacterMeshId,
    material: MaterialId,
}

impl Rig {
    /// A character mesh with `lighter` as its near LOD, which starts at the camera.
    fn new(lighter: MeshData) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = CharacterFeature::new();
        let characters = feature.characters();
        r.add_feature(Box::new(feature)).expect("characters");
        let data = figure(FULL, 1.0, 0.0);
        let mut add = |data| characters.add_mesh(&device, r.scene_mut(), data).unwrap();
        let (mesh, light) = (add(&data), add(&lighter));
        let lods = CharacterLods {
            near: Some(light.into()),
            crowd: None,
        };
        characters.set_mesh_lods(mesh, lods).unwrap();
        let material = r.scene_mut().add_material(MaterialParams::default());
        let rig = Self {
            r,
            characters,
            data,
            lighter,
            mesh,
            light,
            material,
        };
        rig.near(true);
        Some(rig)
    }

    /// Whether the character, 3 m from the camera, is at the near LOD or at hero.
    fn near(&self, near: bool) {
        let first = if near { 0.5 } else { 50.0 };
        self.characters.set_lod_chain(CharacterLodChain {
            distances_m: [first, 100.0, 200.0],
            ..CharacterLodChain::default()
        });
    }

    fn lod(&self) -> ClothLodMesh<'_> {
        ClothLodMesh {
            mesh: self.light,
            data: &self.lighter,
            part: CAPE,
        }
    }

    fn part(&self) -> Arc<ClothPart> {
        self.characters
            .cloth_part_with_lods(self.mesh, &self.data, CAPE, &[self.lod()])
            .unwrap()
    }

    fn spawn(&mut self) -> CharacterId {
        let desc = CharacterDesc::new(self.mesh, self.material, WorldPos::ORIGIN);
        self.characters.spawn(self.r.scene_mut(), desc).unwrap()
    }

    fn frame(&mut self, id: CharacterId, cape: &CharacterCloth, rows: &Rows) {
        self.characters.set_cloth(id, Some((cape, 1.0))).unwrap();
        self.characters
            .set_pose_rows(self.r.scene_mut(), id, rows)
            .unwrap();
        self.draw();
    }

    fn draw(&mut self) {
        self.draw_from(3.0);
    }

    /// A frame from `z` metres in front of the cape's side.
    fn draw_from(&mut self, z: f64) {
        let at = |x, y, z| WorldPos(DVec3::new(x, y, z));
        let view = View::perspective(ViewId(0), at(0.5, 1.25, z), 1.0, 32, 32)
            .looking_at(at(0.0, 1.0, 0.0));
        let views = &[view];
        self.r.render(&FrameInput { views, time: 0.0 }).unwrap();
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
    }

    /// The cape's drawn vertices.
    fn cape(&self, id: CharacterId) -> Vec<SkinnedVertex> {
        let all = self.characters.read_skinned(self.r.device(), id).unwrap();
        all[BODY as usize..].to_vec()
    }

    fn stats(&self) -> (u32, u32) {
        let ClothStats { drawn, skinned, .. } = self.characters.cloth_stats();
        (drawn, skinned)
    }
}

fn pose(rows: &[[f32; 12]]) -> ClothPose<'_> {
    ClothPose {
        position: WorldPos::ORIGIN,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
        rows,
    }
}

/// Held by its top row.
fn desc() -> CharacterClothDesc {
    CharacterClothDesc {
        anchor: 0,
        pinned: (BODY..BODY + FULL.0).collect(),
        cloth: ClothDesc::new(ClothMesh::default(), Vec::new()),
    }
}

/// Tick `k` of a character that sways 0.2 m either way in a wind that turns.
fn swing(cape: &mut CharacterCloth, k: u32) -> Rows {
    let t = k as f32 * DT;
    let rows = aside(0.2 * (t * 6.0).sin());
    let wind = v(3.0 * (t * 4.0).cos(), 0.5, 4.0);
    cape.step(&pose(&rows), DT, wind, &[]).unwrap();
    rows
}

/// The full mesh's cape vertex that vertex `i` of the lighter cape is.
fn full_vertex(i: usize) -> usize {
    let (column, row) = (i % LIGHT.0 as usize, i / LIGHT.0 as usize);
    row * 2 * FULL.0 as usize + column * 2
}

#[test]
fn a_simplified_lod_follows_exactly() {
    let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
        return;
    };
    let id = rig.spawn();
    let mut cape = CharacterCloth::new(rig.part(), &desc(), &pose(&aside(0.0))).unwrap();
    let rest = cape.positions().to_vec();
    let mut farthest = 0.0f32;
    for k in 0..90 {
        let rows = swing(&mut cape, k);
        if k % 6 != 0 {
            continue;
        }
        rig.frame(id, &cape, &rows);
        assert_eq!(rig.stats(), (1, 0), "tick {k}");
        let drawn = rig.cape(id);
        assert_eq!(drawn.len(), (LIGHT.0 * LIGHT.1) as usize);
        for (i, vertex) in drawn.iter().enumerate() {
            let at = cape.positions()[full_vertex(i)];
            let off = (v3(vertex.position) - at).length();
            assert!(off <= 5e-6, "tick {k}, vertex {i}: {off} m");
            farthest = farthest.max((at - rest[full_vertex(i)]).length());
        }
    }
    assert!(farthest > 0.3, "the cape swings: {farthest} m");
}

/// The same frames with the lighter mesh named and not, by handle and by entity.
#[test]
fn the_near_mesh_draws_its_garment() {
    for with in [true, false] {
        let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
            return;
        };
        let part = if with {
            rig.part()
        } else {
            rig.characters
                .cloth_part(rig.mesh, &rig.data, CAPE)
                .unwrap()
        };
        assert!(part.draws(rig.mesh));
        assert_eq!(part.draws(rig.light), with);
        assert!(!part.draws(CharacterMeshId(7)));
        let mut world = World::new(WorldDesc::default());
        let entity = world.spawn();
        let mut cape = CharacterCloth::new(part, &desc(), &pose(&aside(0.0))).unwrap();
        for k in 0..20 {
            swing(&mut cape, k);
        }
        world.insert(entity, cape).unwrap();
        let character = SkinnedCharacter::new(rig.mesh, rig.material);
        world.insert(entity, character).unwrap();
        world
            .insert(entity, WorldTransform::at(WorldPos::ORIGIN))
            .unwrap();
        let rows = aside(0.0).into();
        world.insert(entity, CharacterPose { rows }).unwrap();
        let mut uses = Vec::new();
        for (near, drawn) in [(true, with), (false, true), (true, with)] {
            rig.near(near);
            for _ in 0..2 {
                rig.r.extract(&world);
                rig.draw();
            }
            let expected = if drawn { (1, 0) } else { (0, 1) };
            assert_eq!(rig.stats(), expected, "named {with}, near {near}");
            rig.characters.cloth_uses(&mut uses);
            let shown: Vec<bool> = uses.iter().map(|u| u.shown).collect();
            assert_eq!(shown, [drawn], "named {with}, near {near}");
        }
    }
}

#[test]
fn changing_mesh_is_no_motion() {
    let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
        return;
    };
    let id = rig.spawn();
    let mut cape = CharacterCloth::new(rig.part(), &desc(), &pose(&aside(0.0))).unwrap();
    let mut k = 0;
    let mut next = |rig: &mut Rig, near: bool| {
        rig.near(near);
        let rows = swing(&mut cape, k);
        k += 1;
        rig.frame(id, &cape, &rows);
        assert_eq!(rig.stats(), (1, 0));
        let drawn = rig.cape(id);
        let moved = drawn
            .iter()
            .map(|v| (v3(v.position) - v3(v.previous)).length())
            .fold(0.0, f32::max);
        (drawn, moved)
    };
    let mut last: Option<(bool, Vec<SkinnedVertex>)> = None;
    for near in [
        true, true, true, false, false, true, true, false, true, true,
    ] {
        let (drawn, moved) = next(&mut rig, near);
        match &last {
            Some((was, before)) if *was == near => {
                assert!(moved > 1e-3, "the cape moves: {moved}");
                for (a, b) in drawn.iter().zip(before) {
                    assert_eq!(a.previous, b.position);
                }
            }
            _ => assert_eq!(moved, 0.0, "the first frame on a mesh"),
        }
        last = Some((near, drawn));
    }
}

#[test]
fn every_drawn_vertex_is_in_the_bounds() {
    // Its cape is a little larger and farther back, so it lies outside the simulated one.
    let Some(mut rig) = Rig::new(figure(LIGHT, 1.08, 0.02)) else {
        return;
    };
    let id = rig.spawn();
    let mut desc = desc();
    desc.pinned.clear();
    desc.cloth.gravity = Vec3::ZERO;
    let rows = aside(0.0);
    let mut cape = CharacterCloth::new(rig.part(), &desc, &pose(&rows)).unwrap();
    // Off to the side, where the character's own sphere does not reach.
    while cape.positions()[0].x < 6.0 {
        cape.step(&pose(&rows), DT, v(60.0, 0.0, 0.0), &[]).unwrap();
    }
    rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
    rig.frame(id, &cape, &rows);
    assert_eq!(rig.stats(), (1, 0));
    let (centre, radius) = rig.characters.bounds(rig.r.scene(), id).unwrap();
    let out = |points: &mut dyn Iterator<Item = Vec3>| {
        points.map(|p| (p - centre).length()).fold(0.0, f32::max)
    };
    let drawn = out(&mut rig.cape(id).iter().map(|v| v3(v.position)));
    let simulated = out(&mut cape.positions().iter().copied());
    println!("bounds {radius} m, drawn to {drawn}, simulated to {simulated}");
    assert!(drawn <= radius);
    assert!(drawn > simulated, "it is outside the simulated one");
}

/// A cape blown off its place, held in that shape while the camera backs away 1 cm a frame
/// through the end of the near LOD.
#[test]
fn walking_away_moves_no_vertex_far() {
    const EDGE: f32 = 5.0;
    let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
        return;
    };
    let id = rig.spawn();
    let rows = aside(0.0);
    let mut cape = CharacterCloth::new(rig.part(), &desc(), &pose(&rows)).unwrap();
    let skinned: Vec<Vec3> = figure(LIGHT, 1.0, 0.0).positions[BODY as usize..]
        .iter()
        .map(|p| v3(*p))
        .collect();
    let off = |shape: &[Vec3]| {
        shape
            .iter()
            .zip(&skinned)
            .map(|(a, b)| (*a - *b).length())
            .fold(0.0, f32::max)
    };
    let light = |cape: &CharacterCloth| -> Vec<Vec3> {
        (0..skinned.len())
            .map(|i| cape.positions()[full_vertex(i)])
            .collect()
    };
    for _ in 0..240 {
        cape.step(&pose(&rows), DT, v(0.0, 0.0, 6.0), &[]).unwrap();
        if off(&light(&cape)) > 0.4 {
            break;
        }
    }
    cape.hold();
    let blown = off(&light(&cape));
    assert!((0.4..0.5).contains(&blown), "{blown} m off its place");
    rig.characters.set_lod_chain(CharacterLodChain {
        distances_m: [0.5, EDGE, 200.0],
        ..CharacterLodChain::default()
    });
    rig.characters.set_cloth(id, Some((&cape, 1.0))).unwrap();
    rig.characters
        .set_pose_rows(rig.r.scene_mut(), id, &rows)
        .unwrap();
    let most = 1.5 * blown * 0.01 / (0.1 * EDGE) + 1e-4;
    let (mut last, mut counts) = (Vec::<Vec3>::new(), [0u32; 3]);
    let (mut first, mut farthest) = (Vec::new(), 0.0f32);
    for k in 0..140 {
        rig.draw_from(3.6 + f64::from(k) * 0.01);
        let stats = rig.characters.cloth_stats();
        assert_eq!(stats.drawn + stats.skinned, 1);
        counts[if stats.eased == 1 {
            1
        } else {
            2 * stats.skinned as usize
        }] += 1;
        let cape = rig.cape(id);
        let now: Vec<Vec3> = cape.iter().map(|v| v3(v.position)).collect();
        for v in &cape {
            let length = v3(v.normal).length();
            assert!((length - 1.0).abs() < 1e-5, "frame {k}: {length}");
        }
        for (i, (a, b)) in now.iter().zip(&last).enumerate() {
            let step = (*a - *b).length();
            assert!(
                step <= most,
                "frame {k}, vertex {i}: {step} m; the most is {most}"
            );
            farthest = farthest.max(step);
        }
        if k == 0 {
            first = now.clone();
        }
        last = now;
    }
    println!("whole, eased, skinned frames: {counts:?}; {farthest} m a frame, of {most}");
    assert!(counts.iter().all(|n| *n > 10), "{counts:?}");
    // The control: without the easing one frame would make the whole of this change.
    assert!(off(&first) > 0.3 && off(&last) < 1e-5);
}

#[test]
fn up_close_nothing_changes() {
    let mut frames = Vec::new();
    // The same frame well inside a table that ends soon and one that does not.
    for edge in [5.0, 1000.0] {
        let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
            return;
        };
        let id = rig.spawn();
        let mut cape = CharacterCloth::new(rig.part(), &desc(), &pose(&aside(0.0))).unwrap();
        rig.characters.set_lod_chain(CharacterLodChain {
            distances_m: [0.5, edge, 2000.0],
            ..CharacterLodChain::default()
        });
        let mut words = Vec::new();
        for k in 0..12 {
            let rows = swing(&mut cape, k);
            rig.frame(id, &cape, &rows);
            let stats = rig.characters.cloth_stats();
            assert_eq!((stats.drawn, stats.eased), (1, 0));
            for v in rig.cape(id) {
                let floats = [v.position, v.normal, v.previous].concat();
                words.extend(floats.iter().chain(&v.tangent).map(|f| f.to_bits()));
            }
        }
        frames.push(words);
    }
    assert_eq!(frames[0], frames[1]);
}

/// Pins with half their weight on a joint turned 90 degrees, 0.25 m from its axis.
#[test]
fn pins_stay_on_a_dual_quaternion_body() {
    let mut data = figure(FULL, 1.0, 0.0);
    for i in BODY..BODY + FULL.0 {
        data.joints[i as usize] = [0, 1, 0, 0];
        data.weights[i as usize] = [0.5, 0.5, 0.0, 0.0];
    }
    let Some(mut rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
        return;
    };
    let device = rig.r.device().clone();
    let mesh = rig
        .characters
        .add_mesh(&device, rig.r.scene_mut(), &data)
        .unwrap();
    rig.characters
        .set_mesh_skinning(mesh, Some(SkinningMethod::DualQuat))
        .unwrap();
    let character = CharacterDesc::new(mesh, rig.material, WorldPos::ORIGIN);
    let id = rig.characters.spawn(rig.r.scene_mut(), character).unwrap();
    // About the x axis through (0, 1.5, 0): y goes to z and z to -y.
    let bent = [
        IDENTITY,
        [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 1.5, 0.0, 1.0, 0.0, -1.5],
    ];
    rig.characters
        .set_pose_rows(rig.r.scene_mut(), id, &bent)
        .unwrap();
    rig.draw();
    let body = rig.characters.read_skinned(&device, id).unwrap();
    let part = rig.characters.cloth_part(mesh, &data, CAPE).unwrap();
    let mut cape = CharacterCloth::new(part, &desc(), &pose(&bent)).unwrap();
    for (method, on) in [
        (SkinningMethod::DualQuat, true),
        (SkinningMethod::Linear, false),
    ] {
        cape.set_skinning(method);
        cape.step(&pose(&bent), DT, Vec3::ZERO, &[]).unwrap();
        for i in 0..FULL.0 as usize {
            let off = cape.positions()[i] - v3(body[BODY as usize + i].position);
            let off = off.length();
            assert_eq!(off <= 1e-4, on, "{method:?}, pin {i}: {off} m");
            assert!(on || off > 0.05, "pin {i}: {off} m");
        }
    }
}

#[test]
fn each_refusal_is_named() {
    let Some(rig) = Rig::new(figure(LIGHT, 1.0, 0.0)) else {
        return;
    };
    let refused = |lods: &[ClothLodMesh<'_>]| {
        let got = rig
            .characters
            .cloth_part_with_lods(rig.mesh, &rig.data, CAPE, lods);
        match got {
            Err(CharacterError::InvalidCloth(why)) => why,
            other => panic!("{other:?}"),
        }
    };
    let light = rig.light.0;
    let own = ClothLodMesh {
        mesh: rig.mesh,
        data: &rig.data,
        part: CAPE,
    };
    for lods in [[rig.lod(), rig.lod()].as_slice(), &[own]] {
        assert!(refused(lods).contains("given twice"));
    }
    let other = ClothLodMesh {
        data: &rig.data,
        ..rig.lod()
    };
    let why = refused(&[other]);
    assert!(
        why.contains(&format!("not character mesh {light}'s")),
        "{why}"
    );
    let lost = ClothLodMesh {
        part: 5,
        ..rig.lod()
    };
    let got = rig
        .characters
        .cloth_part_with_lods(rig.mesh, &rig.data, CAPE, &[lost]);
    let unknown = matches!(got, Err(CharacterError::UnknownPart { part: 5, parts: 2 }));
    assert!(unknown, "{got:?}");
    // A sphere round the cape is 0.56 m: one vertex 6 cm off is too far, 5 cm is not.
    for (off, fits) in [(0.05, true), (0.06, false)] {
        let mut lighter = figure(LIGHT, 1.0, 0.0);
        let vertex = BODY as usize + 7;
        lighter.positions[vertex][2] += off;
        let Some(rig) = Rig::new(lighter) else { return };
        let got = rig
            .characters
            .cloth_part_with_lods(rig.mesh, &rig.data, CAPE, &[rig.lod()]);
        match got {
            Ok(_) => assert!(fits, "{off} m"),
            Err(e) => {
                let why = e.to_string();
                assert!(!fits, "{why}");
                assert!(why.contains(&format!("vertex {vertex} of")), "{why}");
                assert!(why.contains(&format!("mesh {light}")), "{why}");
            }
        }
    }
}
